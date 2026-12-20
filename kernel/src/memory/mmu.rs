// Wired in once AArch64 MMU translation is enabled.
#![allow(dead_code)]

pub const PAGE_SIZE: u64 = 4096;
pub const ENTRY_COUNT: usize = 512;
pub const L0_SHIFT: u64 = 39;
pub const L1_SHIFT: u64 = 30;
pub const L2_SHIFT: u64 = 21;
pub const L3_SHIFT: u64 = 12;

pub const TABLE_INDEX_MASK: u64 = 0x1ff;

pub const DESC_VALID: u64 = 1 << 0;
pub const DESC_TABLE: u64 = 1 << 1;
pub const DESC_PAGE: u64 = 1 << 1;

pub const ATTR_DEVICE: u64 = 0;
pub const ATTR_NORMAL: u64 = 1 << 2;

pub const AP_RW_EL1: u64 = 0 << 6;
pub const AP_RO_EL1: u64 = 2 << 6;

pub const AP_RW_EL0: u64 = 1 << 6;
pub const AP_RO_EL0: u64 = 3 << 6;

pub const PXN: u64 = 1 << 53;
pub const UXN: u64 = 1 << 54;

pub const SH_INNER: u64 = 3 << 8;
pub const ACCESS_FLAG: u64 = 1 << 10;

unsafe extern "C" {
    static __kernel_start: u8;
    static __text_end: u8;
    static __user_text_start: u8;
    static __user_stack_bottom: u8;
    static __user_stack_top: u8;
}

#[repr(C, align(4096))]
pub struct PageTable {
    pub entries: [u64; ENTRY_COUNT],
}

pub struct PageTableHierarchy {
    pub l0: crate::memory::Frame,
    pub l1: crate::memory::Frame,
    pub l2: crate::memory::Frame,
    pub l3: crate::memory::Frame,
    pub uart_l2: crate::memory::Frame,
}

static mut PAGE_TABLE_HIERARCHY: Option<PageTableHierarchy> = None;

impl PageTable {
    pub const fn new() -> Self {
        Self {
            entries: [0; ENTRY_COUNT],
        }
    }
}

impl PageTableHierarchy {
    pub fn new() -> Option<Self> {
        let l0 = crate::memory::with_physical_memory(|memory| memory.allocate_frame())?;

        let l1 = match crate::memory::with_physical_memory(|memory| memory.allocate_frame()) {
            Some(frame) => frame,
            None => {
                crate::memory::with_physical_memory(|memory| {
                    memory.deallocate_frame(l0);
                });
                return None;
            }
        };

        let l2 = match crate::memory::with_physical_memory(|memory| memory.allocate_frame()) {
            Some(frame) => frame,
            None => {
                crate::memory::with_physical_memory(|memory| {
                    memory.deallocate_frame(l1);
                    memory.deallocate_frame(l0);
                });
                return None;
            }
        };

        let l3 = match crate::memory::with_physical_memory(|memory| memory.allocate_frame()) {
            Some(frame) => frame,
            None => {
                crate::memory::with_physical_memory(|memory| {
                    memory.deallocate_frame(l2);
                    memory.deallocate_frame(l1);
                    memory.deallocate_frame(l0);
                });
                return None;
            }
        };

        fn allocate_frame() -> Option<crate::memory::Frame> {
            crate::memory::with_physical_memory(|memory| memory.allocate_frame())
        }

        let uart_l2 = match allocate_frame() {
            Some(frame) => frame,
            None => {
                crate::memory::with_physical_memory(|memory| {
                    memory.deallocate_frame(l3);
                    memory.deallocate_frame(l2);
                    memory.deallocate_frame(l1);
                    memory.deallocate_frame(l0);
                });
                return None;
            }
        };

        Some(Self {
            l0,
            l1,
            l2,
            l3,
            uart_l2,
        })
    }

    pub fn link_tables(&self) {
        with_page_table(self.l0, |table| {
            table.entries[0] = table_descriptor(self.l1.start.as_u64());
        });

        with_page_table(self.l1, |table| {
            table.entries[1] = table_descriptor(self.l2.start.as_u64());
            table.entries[0] = table_descriptor(self.uart_l2.start.as_u64());
        });

        self.map_first_ram_block();
        with_page_table(self.l2, |table| {
            // The first 2 MiB requires individual page permissions.
            table.entries[0] = table_descriptor(self.l3.start.as_u64());

            for index in 1..64 {
                let physical = crate::platform::RAM_BASE + index as u64 * 0x20_0000;

                table.entries[index] = block_descriptor(
                    physical,
                    ATTR_NORMAL | AP_RW_EL1 | SH_INNER | ACCESS_FLAG | PXN | UXN,
                );
            }
        });

        with_page_table(self.uart_l2, |table| {
            // Map the GIC Distributor and Redistributor region.
            // Each L2 block covers 2 MiB.
            for index in 64..69 {
                let physical = 0x0800_0000 + ((index as u64 - 64) * 0x20_0000);

                table.entries[index] =
                    block_descriptor(physical, ATTR_DEVICE | AP_RW_EL1 | ACCESS_FLAG | PXN | UXN);
            }

            // PL011 UART at 0x0900_0000.
            // Required for UART output after enabling the MMU.
            table.entries[72] = block_descriptor(
                0x0900_0000,
                ATTR_DEVICE | AP_RW_EL1 | ACCESS_FLAG | PXN | UXN,
            );
        });
    }

    fn map_first_ram_block(&self) {
        let ram_base = crate::platform::RAM_BASE;

        let kernel_start = &raw const __kernel_start as u64;
        let text_end = &raw const __text_end as u64;

        let user_code = user_code_address();
        let user_stack = user_stack_bottom();

        let normal = ATTR_NORMAL | SH_INNER | ACCESS_FLAG;

        with_page_table(self.l3, |table| {
            for index in 0..ENTRY_COUNT {
                let physical = ram_base + index as u64 * PAGE_SIZE;

                let permissions = if physical == user_code {
                    // Read only executable user code.
                    AP_RO_EL0 | PXN
                } else if physical == user_stack {
                    // Writable user stack with execution disabled.
                    AP_RW_EL0 | PXN | UXN
                } else if physical >= kernel_start && physical < text_end {
                    // Privileged, read only kernel instructions.
                    AP_RO_EL1 | UXN
                } else {
                    // Privileged kernel data and remaining RAM.
                    AP_RW_EL1 | PXN | UXN
                };

                table.entries[index] = page_descriptor(physical, normal | permissions);
            }
        });
    }
}

impl PageTableHierarchy {
    pub fn zero(&self) {
        with_page_table(self.l0, zero_table);
        with_page_table(self.l1, zero_table);
        with_page_table(self.l2, zero_table);
        with_page_table(self.l3, zero_table);
        with_page_table(self.uart_l2, zero_table);
    }
}

pub fn init_page_tables() {
    let hierarchy = PageTableHierarchy::new().expect("failed to allocate page-table hierarchy");

    hierarchy.zero();
    hierarchy.link_tables();

    unsafe {
        PAGE_TABLE_HIERARCHY = Some(hierarchy);
    }
}

pub fn with_page_table_hierarchy<R>(f: impl FnOnce(&PageTableHierarchy) -> R) -> R {
    unsafe {
        let slot = core::ptr::addr_of_mut!(PAGE_TABLE_HIERARCHY);

        match (*slot).as_ref() {
            Some(hierarchy) => f(hierarchy),
            None => panic!("page-table hierarchy not initialized"),
        }
    }
}

pub fn root_table_address() -> u64 {
    with_page_table_hierarchy(|hierarchy| hierarchy.l0.start.as_u64())
}

pub fn with_page_table<R>(frame: crate::memory::Frame, f: impl FnOnce(&mut PageTable) -> R) -> R {
    let virtual_address = crate::memory::phys_to_virt(frame.start);

    let table = unsafe { &mut *(virtual_address.as_u64() as *mut PageTable) };

    f(table)
}

pub fn l0_index(va: u64) -> usize {
    ((va >> L0_SHIFT) & TABLE_INDEX_MASK) as usize
}

pub fn l1_index(va: u64) -> usize {
    ((va >> L1_SHIFT) & TABLE_INDEX_MASK) as usize
}

pub fn l2_index(va: u64) -> usize {
    ((va >> L2_SHIFT) & TABLE_INDEX_MASK) as usize
}

pub fn l3_index(va: u64) -> usize {
    ((va >> L3_SHIFT) & TABLE_INDEX_MASK) as usize
}

pub fn page_offset(va: u64) -> u64 {
    va & 0xfff
}

pub fn page_descriptor(physical: u64, attributes: u64) -> u64 {
    assert!(crate::memory::is_page_aligned(physical));

    (physical & 0x0000_FFFF_FFFF_F000) | DESC_VALID | DESC_PAGE | attributes
}

pub fn table_descriptor(physical: u64) -> u64 {
    (physical & 0x0000_FFFF_FFFF_F000) | DESC_VALID | DESC_TABLE
}

pub fn table_entry(table: u64) -> u64 {
    table_descriptor(table)
}

pub fn zero_table(table: &mut PageTable) {
    for entry in table.entries.iter_mut() {
        *entry = 0;
    }
}

pub fn allocate_page_table_frame() -> Option<crate::memory::Frame> {
    crate::memory::with_physical_memory(|memory| memory.allocate_frame())
}

pub fn block_descriptor(physical: u64, attributes: u64) -> u64 {
    (physical & 0x0000_FFFF_FFE0_0000) | DESC_VALID | attributes
}

pub fn install_page_table_root() {
    let root = root_table_address();

    crate::arch::cpu::set_ttbr0_el1(root);
}

pub fn user_code_address() -> u64 {
    &raw const __user_text_start as u64
}

pub fn user_stack_bottom() -> u64 {
    &raw const __user_stack_bottom as u64
}

pub fn user_stack_top() -> u64 {
    &raw const __user_stack_top as u64
}
