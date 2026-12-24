pub mod address_space;
pub mod allocator;
pub mod heap;
pub mod mmu;

use crate::sync::spinlock::SpinLock;
use allocator::PhysicalMemoryManager;

pub const HEAP_START: u64 = 0x4100_0000;
pub const HEAP_SIZE: u64 = 0x0010_0000;
pub const HEAP_MAX: u64 = 0x4200_0000;

#[repr(C)]
pub struct MemoryRegion {
    pub start: u64,
    pub end: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)] // Used by frame-management and page-table interfaces.
pub struct Frame {
    pub start: PhysAddr,
}

#[allow(dead_code)] // Used by memory scanning once frame enumeration is wired in.
pub struct FrameRange {
    current: u64,
    end: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PhysAddr(pub u64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VirtAddr(pub u64);

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;

    static __rodata_start: u8;
    static __rodata_end: u8;

    static __data_start: u8;
    static __data_end: u8;

    static __bss_start: u8;
    static __bss_end: u8;

    static __stack_top: u8;
}

fn addr(symbol: &u8) -> u64 {
    symbol as *const u8 as u64
}

impl PhysAddr {
    pub const fn new(addr: u64) -> Self {
        Self(addr)
    }

    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl VirtAddr {
    pub const fn new(addr: u64) -> Self {
        Self(addr)
    }

    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

pub const PAGE_SIZE: u64 = 4096;

fn align_up(addr: u64, alignment: u64) -> u64 {
    (addr + alignment - 1) & !(alignment - 1)
}

pub fn usable_memory_start() -> u64 {
    unsafe { align_up(addr(&__stack_top), PAGE_SIZE) }
}

pub fn usable_memory_region() -> MemoryRegion {
    let start = allocator::bitmap_end(bitmap_start(), frame_count());

    MemoryRegion {
        start,
        end: crate::platform::RAM_END,
    }
}

pub fn raw_memory_region() -> MemoryRegion {
    MemoryRegion {
        start: usable_memory_start(),
        end: crate::platform::RAM_END,
    }
}

pub fn is_page_aligned(addr: u64) -> bool {
    addr % PAGE_SIZE == 0
}

#[allow(dead_code)] // Used by physical-frame lookup helpers.
pub fn frame_from_address(addr: u64) -> Option<Frame> {
    if !is_page_aligned(addr) {
        return None;
    }

    let region = usable_memory_region();

    if addr < region.start || addr >= region.end {
        return None;
    }

    Some(Frame {
        start: PhysAddr::new(addr),
    })
}

pub fn frame_count() -> u64 {
    let region = raw_memory_region();
    (region.end - region.start) / PAGE_SIZE
}

#[allow(dead_code)] // Used by memory scanning once frame enumeration is wired in.
impl FrameRange {
    pub fn new(region: MemoryRegion) -> Self {
        debug_assert!(region.start % PAGE_SIZE == 0);
        debug_assert!(region.end % PAGE_SIZE == 0);
        debug_assert!(region.start < region.end);

        Self {
            current: region.start,
            end: region.end,
        }
    }
}

impl Iterator for FrameRange {
    type Item = Frame;

    fn next(&mut self) -> Option<Self::Item> {
        if self.current >= self.end {
            return None;
        }

        let frame = Frame {
            start: PhysAddr::new(self.current),
        };

        self.current += PAGE_SIZE;

        Some(frame)
    }
}

#[allow(dead_code)] // Used when boot code needs to iterate all usable frames.
pub fn usable_frames() -> FrameRange {
    FrameRange::new(usable_memory_region())
}

pub fn bitmap_start() -> u64 {
    usable_memory_start()
}

pub fn bitmap_size() -> u64 {
    allocator::bitmap_size(frame_count())
}

static PHYSICAL_MEMORY: SpinLock<Option<PhysicalMemoryManager>> = SpinLock::new(None);

/// Initialize the physical frame allocator over the usable memory region.
///
/// The bitmap itself lives just below the allocatable region and is excluded
/// from the allocator's range, so it can never be handed out as a frame.
pub fn init() {
    let region = usable_memory_region();

    let mut manager =
        PhysicalMemoryManager::new(region.start, region.end, bitmap_start(), bitmap_size());

    manager.reserve_range(HEAP_START, HEAP_MAX);

    let mut memory = PHYSICAL_MEMORY.lock_irqsave();

    assert!(memory.is_none());
    *memory = Some(manager);
}

#[allow(dead_code)] // Used by page-table and allocation callers.
pub fn with_physical_memory<R>(f: impl FnOnce(&mut PhysicalMemoryManager) -> R) -> R {
    let mut memory = PHYSICAL_MEMORY.lock_irqsave();

    match memory.as_mut() {
        Some(manager) => f(manager),
        None => panic!("physical memory manager not Initialized"),
    }
}

pub fn print_layout() {
    use crate::drivers::uart;

    unsafe {
        uart::puts("\nKernel Memory Layout\n");

        uart::puts(".text   : ");
        uart::put_hex(addr(&__text_start));
        uart::puts(" - ");
        uart::put_hex(addr(&__text_end));
        uart::putc(b'\n');

        uart::puts(".rodata : ");
        uart::put_hex(addr(&__rodata_start));
        uart::puts(" - ");
        uart::put_hex(addr(&__rodata_end));
        uart::putc(b'\n');

        uart::puts(".data   : ");
        uart::put_hex(addr(&__data_start));
        uart::puts(" - ");
        uart::put_hex(addr(&__data_end));
        uart::putc(b'\n');

        uart::puts(".bss    : ");
        uart::put_hex(addr(&__bss_start));
        uart::puts(" - ");
        uart::put_hex(addr(&__bss_end));
        uart::putc(b'\n');

        uart::puts("stack   : ");
        uart::put_hex(addr(&__stack_top));
        uart::putc(b'\n');

        uart::puts("RAM     : ");
        uart::put_hex(crate::platform::RAM_BASE);
        uart::puts(" - ");
        uart::put_hex(crate::platform::RAM_END);
        uart::putc(b'\n');

        let usable = usable_memory_region();

        uart::puts("usable  : ");
        uart::put_hex(usable.start);
        uart::puts(" - ");
        uart::put_hex(usable.end);
        uart::putc(b'\n');

        uart::puts("aligned : ");
        uart::put_hex(is_page_aligned(usable.start) as u64);
        uart::putc(b'\n');
    }
}

pub fn init_heap() {
    heap::KERNEL_ALLOCATOR.init(
        HEAP_START as usize,
        HEAP_SIZE as usize,
        (HEAP_MAX - HEAP_START) as usize,
    );
}

pub fn phys_to_virt(addr: PhysAddr) -> VirtAddr {
    VirtAddr::new(addr.as_u64())
}

#[allow(dead_code)] // Used once descriptors need phys addresses from virt addresses.
pub fn virt_to_phys(addr: VirtAddr) -> PhysAddr {
    PhysAddr::new(addr.as_u64())
}

pub fn test_page_table_mappings() {
    mmu::with_page_table_hierarchy(|hierarchy| {
        mmu::with_page_table(hierarchy.l2, |table| {
            assert_eq!(
                table.entries[0],
                mmu::table_descriptor(hierarchy.l3.start.as_u64())
            );

            for index in 1..64 {
                let physical = crate::platform::RAM_BASE + index as u64 * 0x20_0000;

                let entry = table.entries[index];

                assert_eq!(entry & 0b11, 0b01);
                assert_eq!(entry & 0xC0, mmu::AP_RW_EL1);
                assert_eq!(entry & 0x0000_FFFF_FFE0_0000, physical);
                assert_ne!(entry & mmu::UXN, 0);
                assert_ne!(entry & mmu::PXN, 0);
            }

            for index in 64..mmu::ENTRY_COUNT {
                assert_eq!(table.entries[index], 0);
            }
        });

        mmu::with_page_table(hierarchy.l3, |table| {
            let code = mmu::user_code_address();
            let stack = mmu::user_stack_bottom();

            assert_ne!(code, stack);
            assert_eq!(mmu::user_stack_top() - stack, PAGE_SIZE);

            for index in 0..mmu::ENTRY_COUNT {
                let physical = crate::platform::RAM_BASE + index as u64 * PAGE_SIZE;

                let entry = table.entries[index];

                assert_eq!(entry & 0b11, 0b11);
                assert_eq!(entry & 0x0000_FFFF_FFFF_F000, physical);

                if physical == code {
                    assert_eq!(entry & 0xC0, mmu::AP_RO_EL0);
                    assert_eq!(entry & mmu::UXN, 0);
                    assert_ne!(entry & mmu::PXN, 0);
                } else if physical == stack {
                    assert_eq!(entry & 0xC0, mmu::AP_RW_EL0);
                    assert_ne!(entry & mmu::UXN, 0);
                    assert_ne!(entry & mmu::PXN, 0);
                } else {
                    assert_eq!(entry & (1 << 6), 0);
                    assert_ne!(entry & mmu::UXN, 0);
                }
            }
        });

        mmu::with_page_table(hierarchy.uart_l2, |table| {
            for index in 0..mmu::ENTRY_COUNT {
                let entry = table.entries[index];

                if (64..69).contains(&index) || index == 72 {
                    let physical = index as u64 * 0x20_0000;

                    assert_eq!(entry & 0b11, 0b01);
                    assert_eq!(entry & 0xC0, mmu::AP_RW_EL1);
                    assert_eq!(entry & 0x0000_FFFF_FFE0_0000, physical);
                    assert_ne!(entry & mmu::PXN, 0);
                    assert_ne!(entry & mmu::UXN, 0);
                } else {
                    assert_eq!(entry, 0);
                }
            }
        });
    });

    crate::drivers::uart::puts("User page mappings verified\n");
}

pub fn test_heap_reservation() {
    with_physical_memory(|manager| {
        let first = Frame {
            start: PhysAddr::new(HEAP_START),
        };

        let last = Frame {
            start: PhysAddr::new(HEAP_MAX - PAGE_SIZE),
        };

        assert!(manager.is_allocated(first));
        assert!(manager.is_allocated(last));
    });

    crate::drivers::uart::puts("Heap reservation validated successfully\n");
}

pub fn test_heap() {
    use core::alloc::{GlobalAlloc, Layout};

    use crate::memory::heap::KERNEL_ALLOCATOR;

    let first_layout = Layout::from_size_align(16, 8).unwrap();
    let second_layout = Layout::from_size_align(32, 16).unwrap();

    let first = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, first_layout) };
    let second = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, second_layout) };

    assert!(!first.is_null());
    assert!(!second.is_null());

    assert_eq!(first as usize % 8, 0);
    assert_eq!(second as usize % 16, 0);
    assert!(second as usize >= first as usize);

    unsafe {
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, first, first_layout);

        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, second, second_layout);
    }

    crate::drivers::uart::puts("Global heap test passed\n");
}

pub fn test_box() {
    use alloc::boxed::Box;

    let value = Box::new(1234u64);

    assert_eq!(*value, 1234);

    crate::drivers::uart::puts("Box allocation test passed\n");
}

pub fn test_vec() {
    use alloc::vec::Vec;

    let mut values = Vec::new();

    for value in 0..16 {
        values.push(value);
    }

    assert_eq!(values.len(), 16);

    for index in 0..16 {
        assert_eq!(values[index], index);
    }

    crate::drivers::uart::puts("Vec allocation test passed\n");
}

pub fn test_heap_reuse() {
    use core::alloc::{GlobalAlloc, Layout};

    use crate::memory::heap::KERNEL_ALLOCATOR;

    let layout = Layout::from_size_align(32, 8).unwrap();

    let first = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, layout) };
    assert!(!first.is_null());

    unsafe {
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, first, layout);
    }

    let reused = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, layout) };
    assert!(!reused.is_null());

    assert_eq!(reused as usize, first as usize);

    unsafe {
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, reused, layout);
    }

    crate::drivers::uart::puts("Heap deallocation and reuse test passed\n");
}

pub fn test_heap_coalescing() {
    use core::alloc::{GlobalAlloc, Layout};

    use crate::memory::heap::KERNEL_ALLOCATOR;

    let layout = Layout::from_size_align(32, 8).unwrap();

    let first = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, layout) };
    let second = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, layout) };

    assert!(!first.is_null());
    assert!(!second.is_null());

    unsafe {
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, first, layout);
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, second, layout);
    }

    let larger_layout = Layout::from_size_align(64, 8).unwrap();

    let merged = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, larger_layout) };

    assert!(!merged.is_null());

    assert_eq!(merged as usize, first as usize);

    unsafe {
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, merged, larger_layout);
    }

    crate::drivers::uart::puts("Heap coalescing test passed\n");
}

pub fn test_heap_alignment() {
    use core::alloc::{GlobalAlloc, Layout};

    use crate::memory::heap::KERNEL_ALLOCATOR;

    let alignments = [1, 2, 4, 8, 16];

    let mut pointers = [core::ptr::null_mut::<u8>(); 5];
    let mut layouts = [None; 5];

    for (index, align) in alignments.iter().copied().enumerate() {
        let layout = Layout::from_size_align(3, align).unwrap();
        let ptr = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, layout) };

        assert!(!ptr.is_null());
        assert_eq!(ptr as usize % align, 0);

        pointers[index] = ptr;
        layouts[index] = Some(layout);
    }

    for i in 0..pointers.len() {
        for j in (i + 1)..pointers.len() {
            let a_start = pointers[i] as usize;
            let b_start = pointers[j] as usize;

            assert!(
                a_start + 3 <= b_start || b_start + 3 <= a_start,
                "heap allocations overlap"
            );
        }
    }

    for index in 0..pointers.len() {
        unsafe {
            GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, pointers[index], layouts[index].unwrap());
        }
    }

    crate::drivers::uart::puts("Heap alignment test passed\n");
}

pub fn test_heap_allocation_sizes() {
    use crate::memory::heap::KERNEL_ALLOCATOR;
    use core::alloc::{GlobalAlloc, Layout};

    let sizes = [1, 16, 64, 256, 1024, 4096];

    let mut pointers = [core::ptr::null_mut::<u8>(); 6];
    let mut layouts = [None; 6];

    for (index, size) in sizes.iter().copied().enumerate() {
        let layout = Layout::from_size_align(size, 8).unwrap();
        let ptr = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, layout) };

        assert!(!ptr.is_null(), "allocation failed");
        assert_eq!(ptr as usize % 8, 0, "incorrect alignment");

        pointers[index] = ptr;
        layouts[index] = Some(layout);
    }

    for index in 0..pointers.len() {
        unsafe {
            core::ptr::write_bytes(pointers[index], 0xA5, sizes[index]);
        }
    }

    for index in 0..pointers.len() {
        for j in (index + 1)..pointers.len() {
            let a = pointers[index] as usize;
            let b = pointers[j] as usize;

            assert!(
                a + sizes[index] <= b || b + sizes[j] <= a,
                "heap allocations overlap"
            );
        }
    }

    for index in 0..pointers.len() {
        unsafe {
            GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, pointers[index], layouts[index].unwrap());
        }
    }

    crate::drivers::uart::puts("Heap allocation sizes test passed\n");
}

pub fn test_heap_growth_coalescing() {
    use core::alloc::{GlobalAlloc, Layout};

    use crate::memory::heap::KERNEL_ALLOCATOR;

    // Larger than the initial 1 MiB heap, so growth is required.
    let growth_layout = Layout::from_size_align(0x10_0000, 8).unwrap();

    let first = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, growth_layout) };
    assert!(!first.is_null(), "heap growth allocation failed");

    unsafe {
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, first, growth_layout);
    }

    // This allocation needs the initial heap and grown region
    // to be available as one sufficiently large free block.
    let combined_layout = Layout::from_size_align(0x18_0000, 8).unwrap();

    let combined = unsafe { GlobalAlloc::alloc(&KERNEL_ALLOCATOR, combined_layout) };
    assert!(
        !combined.is_null(),
        "allocation failed after heap growth and coalescing"
    );

    unsafe {
        GlobalAlloc::dealloc(&KERNEL_ALLOCATOR, combined, combined_layout);
    }

    crate::drivers::uart::puts("Heap growth coalescing test passed\n");
}
