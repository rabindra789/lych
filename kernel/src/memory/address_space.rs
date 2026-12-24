use crate::memory;

use super::mmu::{self, PageTableHierarchy};
use super::{Frame, phys_to_virt, with_physical_memory};

struct AddressSpace {
    tables: PageTableHierarchy,
    stack: Frame,
}

impl AddressSpace {
    fn new() -> Option<Self> {
        let stack = with_physical_memory(|memory| memory.allocate_frame())?;

        let Some(tables) = PageTableHierarchy::new() else {
            with_physical_memory(|memory| memory.deallocate_frame(stack));
            return None;
        };

        // Clear the entire frame before making it readable from EL0.
        let base = phys_to_virt(stack.start).as_u64() as *mut u8;

        unsafe {
            base.write_bytes(0, mmu::PAGE_SIZE as usize);
        }

        tables.zero();
        tables.link_tables();

        let index = mmu::l3_index(mmu::user_stack_bottom());

        let flags = mmu::ATTR_NORMAL
            | mmu::SH_INNER
            | mmu::ACCESS_FLAG
            | mmu::AP_RW_EL0
            | mmu::PXN
            | mmu::UXN;

        mmu::with_page_table(tables.l3, |table| {
            table.entries[index] = mmu::page_descriptor(stack.start.as_u64(), flags);
        });

        Some(Self { tables, stack })
    }

    fn frames(&self) -> [Frame; 6] {
        let tables = &self.tables;

        [
            tables.l0,
            tables.l1,
            tables.l2,
            tables.l3,
            tables.uart_l2,
            self.stack,
        ]
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // These tables have never been installed on a CPU.
        with_physical_memory(|memory| {
            for frame in self.frames() {
                memory.deallocate_frame(frame);
            }
        });
    }
}

pub fn check() {
    let first = AddressSpace::new().expect("first address space");
    let second = AddressSpace::new().expect("second address space");

    let stack = mmu::user_stack_bottom();
    let code = mmu::user_code_address();

    assert_ne!(
        first.tables.l0.start.as_u64(),
        second.tables.l0.start.as_u64()
    );

    assert_ne!(first.stack.start.as_u64(), second.stack.start.as_u64());

    for space in [&first, &second] {
        let tables = &space.tables;

        for (parent, index, child) in [
            (tables.l0, mmu::l0_index(stack), tables.l1),
            (tables.l1, mmu::l1_index(stack), tables.l2),
            (tables.l2, mmu::l2_index(stack), tables.l3),
        ] {
            mmu::with_page_table(parent, |table| {
                assert_eq!(
                    table.entries[index],
                    mmu::table_descriptor(child.start.as_u64())
                );
            });
        }

        mmu::with_page_table(space.tables.l3, |table| {
            let entry = table.entries[mmu::l3_index(stack)];

            assert_eq!(entry & 0x0000_FFFF_FFFF_F000, space.stack.start.as_u64());

            assert_eq!(entry & 0b11, 0b11);
            assert_eq!(entry & 0xc0, mmu::AP_RW_EL0);
            assert_ne!(entry & mmu::PXN, 0);
            assert_ne!(entry & mmu::UXN, 0);

            let text = table.entries[mmu::l3_index(code)];

            assert_eq!(text & 0x0000_FFFF_FFFF_F000, code);
            assert_eq!(text & 0xc0, mmu::AP_RO_EL0);
        });
    }

    let frames = [first.frames(), second.frames()];

    drop(first);
    drop(second);

    with_physical_memory(|memory| {
        for frame in frames.into_iter().flatten() {
            assert!(!memory.is_allocated(frame));
        }
    });

    crate::drivers::uart::puts("PASS: private stack mappings and frame release\n");
}
