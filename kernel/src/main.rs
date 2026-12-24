#![no_std]
#![no_main]

extern crate alloc;

mod arch;
mod drivers;
mod memory;
mod platform;
mod process;
mod sched;
mod sync;
mod syscall;

use core::panic::PanicInfo;
use drivers::uart;

use crate::arch::exception::ExceptionFrame;
use alloc::alloc::{alloc, dealloc};
use core::alloc::Layout;
use core::sync::atomic::{AtomicU64, Ordering};

static SECONDARY_ONLINE: AtomicU64 = AtomicU64::new(0);
static CPU0_WORK_DONE: AtomicU64 = AtomicU64::new(0);
static CPU1_WORK_DONE: AtomicU64 = AtomicU64::new(0);

const SMP_WORK_ITERATIONS: u64 = 1_000_000;

static CPU0_READY: AtomicU64 = AtomicU64::new(0);
static CPU1_READY: AtomicU64 = AtomicU64::new(0);
static SMP_START: AtomicU64 = AtomicU64::new(0);

const HEAP_TEST_ALLOCS: usize = 16;
const HEAP_TEST_SIZE: usize = 64;

static CPU0_HEAP_PTRS: [AtomicU64; HEAP_TEST_ALLOCS] =
    [const { AtomicU64::new(0) }; HEAP_TEST_ALLOCS];

static CPU1_HEAP_PTRS: [AtomicU64; HEAP_TEST_ALLOCS] =
    [const { AtomicU64::new(0) }; HEAP_TEST_ALLOCS];

static CPU0_HEAP_READY: AtomicU64 = AtomicU64::new(0);
static CPU1_HEAP_READY: AtomicU64 = AtomicU64::new(0);
static CPU1_HEAP_OK: AtomicU64 = AtomicU64::new(0);

fn run_smp_workload(seed: u64) -> u64 {
    let mut value = seed;

    for i in 0..SMP_WORK_ITERATIONS {
        value = value.wrapping_mul(6364136223846793005).wrapping_add(i | 1);
        core::hint::spin_loop();
    }

    value
}

fn run_concurrent_heap_workload(cpu_id: u64) -> bool {
    let layout = Layout::from_size_align(HEAP_TEST_SIZE, 16).unwrap();

    let pointers = if cpu_id == 0 {
        &CPU0_HEAP_PTRS
    } else {
        &CPU1_HEAP_PTRS
    };

    let other_pointers = if cpu_id == 0 {
        &CPU1_HEAP_PTRS
    } else {
        &CPU0_HEAP_PTRS
    };

    let ready = if cpu_id == 0 {
        &CPU0_HEAP_READY
    } else {
        &CPU1_HEAP_READY
    };

    let other_ready = if cpu_id == 0 {
        &CPU1_HEAP_READY
    } else {
        &CPU0_HEAP_READY
    };

    let mut allocations = [core::ptr::null_mut::<u8>(); HEAP_TEST_ALLOCS];
    let mut success = true;

    // Allocate and retain all blocks while the other CPU does the same.
    for index in 0..HEAP_TEST_ALLOCS {
        let ptr = unsafe { alloc(layout) };

        if ptr.is_null() {
            success = false;
            break;
        }

        allocations[index] = ptr;
        pointers[index].store(ptr as u64, Ordering::Release);

        let pattern = (cpu_id as u8).wrapping_add(index as u8);

        unsafe {
            core::ptr::write_bytes(ptr, pattern, HEAP_TEST_SIZE);
        }
    }

    // Publish allocations so the other CPU can inspect their addresses.
    ready.store(1, Ordering::Release);

    let start = arch::timer::counter();
    let timeout = arch::timer::frequency().saturating_mul(5);

    while other_ready.load(Ordering::Acquire) == 0 {
        if arch::timer::counter().wrapping_sub(start) >= timeout {
            success = false;
            break;
        }

        core::hint::spin_loop();
    }

    if success {
        // Check that our allocations do not overlap the other CPU's.
        for ptr in allocations.iter().copied() {
            if ptr.is_null() {
                success = false;
                break;
            }

            let start = ptr as usize;
            let end = start + HEAP_TEST_SIZE;

            for other in other_pointers {
                let other_start = other.load(Ordering::Acquire) as usize;

                if other_start == 0 {
                    success = false;
                    break;
                }

                let other_end = other_start + HEAP_TEST_SIZE;

                if start < other_end && other_start < end {
                    success = false;
                    break;
                }
            }

            if !success {
                break;
            }
        }
    }

    // Verify that our memory contents were not corrupted.
    for (index, ptr) in allocations.iter().copied().enumerate() {
        if ptr.is_null() {
            continue;
        }

        let expected = (cpu_id as u8).wrapping_add(index as u8);

        for offset in 0..HEAP_TEST_SIZE {
            let actual = unsafe { ptr.add(offset).read_volatile() };

            if actual != expected {
                success = false;
                break;
            }
        }
    }

    // Release every successful allocation.
    for ptr in allocations.iter().copied() {
        if !ptr.is_null() {
            unsafe {
                dealloc(ptr, layout);
            }
        }
    }

    success
}

fn kernel_thread(arg: u64) {
    if arg % 2 == 1 {
        sched::spawn(kernel_thread, arg + 1);
    }

    for iteration in 0..5 {
        uart::write(|out| {
            out.puts("CPU: ");
            out.put_hex(arch::cpu::cpu_affinity());

            out.puts(" Thread: ");
            out.put_hex(arg);

            out.puts(" Iteration: ");
            out.put_hex(iteration);

            out.putc(b'\n');
        });

        sched::yield_now();
    }

    if arg == 1 && !cfg!(feature = "scheduler-check") {
        sched::spawn_init();
    }
}

fn start_scheduler(cpu_id: u64) -> ! {
    sched::run(&[
        (kernel_thread, cpu_id * 2 + 1),
        #[cfg(feature = "scheduler-check")]
        (sched::check::run, cpu_id),
    ]);
}

/// First Rust func to executed by the kernel
#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> ! {
    uart::puts("Lych kernel\n");
    uart::puts("Booting...\n");
    let el = arch::cpu::current_el();

    uart::write(|out| {
        out.puts("Current EL: ");
        out.put_hex(el);
        out.putc(b'\n');
    });

    arch::cpu::init();

    let mpidr = arch::cpu::read_mpidr_el1();
    let affinity = arch::cpu::cpu_affinity();

    uart::write(|out| {
        out.puts("MPIDR_EL1: ");
        out.put_hex(mpidr);
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("CPU affinity: ");
        out.put_hex(affinity);
        out.putc(b'\n');
    });

    let timer_frequency = arch::timer::frequency();
    let start = arch::timer::counter();

    for _ in 0..100_000 {
        core::hint::spin_loop();
    }

    let end = arch::timer::counter();

    uart::write(|out| {
        out.puts("Timer frequency: ");
        out.put_hex(timer_frequency);
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("Timer start: ");
        out.put_hex(start);
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("Timer end: ");
        out.put_hex(end);
        out.putc(b'\n');
    });

    assert!(timer_frequency > 0);
    assert!(end > start);

    uart::puts("Initializing physical memory...\n");
    memory::init();
    uart::puts("Physical memory initialized\n");

    uart::puts("Initializing heap...\n");
    memory::init_heap();
    uart::puts("Heap initialized\n");

    uart::puts("Initializing page tables...\n");
    memory::mmu::init_page_tables();
    memory::test_page_table_mappings();
    memory::address_space::check();
    uart::puts("Page tables initialized\n");

    uart::puts("Installing page table root...\n");
    memory::mmu::install_page_table_root();
    uart::puts("Page table root installed\n");

    uart::puts("Enabling MMU...\n");
    arch::cpu::enable_mmu();
    uart::puts("MMU enabled\n");

    arch::gic::init_distributor();

    let redistributor = arch::gic::init_redistributor().expect("CPU0 GIC Redistributor not found");

    uart::write(|out| {
        out.puts("CPU0 GIC Redistributor: ");
        out.put_hex(redistributor as u64);
        out.putc(b'\n');
    });

    uart::puts("GICv3 initialized\n");

    arch::timer_tick::init();

    uart::puts("Timer tick subsystem started\n");

    while arch::timer_tick::ticks() < 5 {
        core::hint::spin_loop();
    }

    arch::timer_tick::shutdown();

    uart::write(|out| {
        out.puts("Timer ticks: ");
        out.put_hex(arch::timer_tick::ticks());
        out.putc(b'\n');
    });

    uart::puts("Starting CPU1 through PSCI...\n");

    let entry_point = secondary_entry as *const () as u64;
    let status = arch::psci::cpu_on(1, entry_point, 1);

    if status != 0 {
        uart::write(|out| {
            out.puts("PSCI CPU_ON failed: ");
            out.put_hex(status as u64);
            out.putc(b'\n');
        });
    } else {
        // Wait for CPU1 to finish its CPU-local initialization.
        // Use the architectural counter for a bounded timeout.
        let start = arch::timer::counter();
        let timeout = arch::timer::frequency().saturating_mul(5);

        while SECONDARY_ONLINE.load(Ordering::Acquire) != 1 {
            if arch::timer::counter().wrapping_sub(start) >= timeout {
                break;
            }

            core::hint::spin_loop();
        }

        if SECONDARY_ONLINE.load(Ordering::Acquire) == 1 {
            uart::puts("CPU1 online: secondary entry confirmed\n");

            // Send SGI 1 to CPU1.
            uart::puts("CPU0: Sending SGI to CPU1\n");

            let cpu1_mpidr = 1;
            arch::ipi::send(cpu1_mpidr, arch::ipi::IpiKind::Test);

            let start = arch::timer::counter();
            let timeout = arch::timer::frequency().saturating_mul(5);

            while arch::ipi::CPU1_TEST_RECEIVED.load(Ordering::Acquire) == 0 {
                if arch::timer::counter().wrapping_sub(start) >= timeout {
                    break;
                }

                core::hint::spin_loop();
            }

            if arch::ipi::CPU1_TEST_RECEIVED.load(Ordering::Acquire) != 0 {
                uart::puts("SGI TEST PASSED: CPU1 received SGI\n");
            } else {
                uart::puts("SGI TEST FAILED: timeout waiting for CPU1\n");
            }

            uart::puts("CPU0: Sending Work IPI\n");
            arch::ipi::send(1, arch::ipi::IpiKind::Work);

            uart::puts("CPU0: Waiting for Work IPI acknowledgment\n");

            let start = arch::timer::counter();
            let timeout = arch::timer::frequency().saturating_mul(5);

            while arch::ipi::CPU1_WORK_IPI_RECEIVED.load(Ordering::Acquire) == 0 {
                if arch::timer::counter().wrapping_sub(start) >= timeout {
                    break;
                }

                core::hint::spin_loop();
            }

            if arch::ipi::CPU1_WORK_IPI_RECEIVED.load(Ordering::Acquire) != 0 {
                uart::puts("WORK IPI TEST PASSED: CPU1 received Work IPI\n");
            } else {
                uart::puts("WORK IPI TEST FAILED: timeout waiting for CPU1\n");
            }

            uart::puts("CPU0: Ready for SMP barrier\n");
            CPU0_READY.store(1, Ordering::Release);

            let start = arch::timer::counter();
            let timeout = arch::timer::frequency().saturating_mul(5);

            while CPU1_READY.load(Ordering::Acquire) == 0 {
                if arch::timer::counter().wrapping_sub(start) >= timeout {
                    uart::puts("SMP TEST FAILED: CPU1 barrier timeout\n");
                    break;
                }

                core::hint::spin_loop();
            }

            if CPU1_READY.load(Ordering::Acquire) != 0 {
                SMP_START.store(1, Ordering::Release);
                uart::puts("CPU0: Released SMP barrier\n");

                uart::puts("CPU0: Starting concurrent heap workload\n");

                let cpu0_heap_ok = run_concurrent_heap_workload(0);

                uart::puts(if cpu0_heap_ok {
                    "CPU0: Heap workload passed\n"
                } else {
                    "CPU0: Heap workload failed\n"
                });

                let cpu0_result = run_smp_workload(0x1234);
                CPU0_WORK_DONE.store(cpu0_result, Ordering::Release);

                let start = arch::timer::counter();
                let timeout = arch::timer::frequency().saturating_mul(5);

                while CPU1_WORK_DONE.load(Ordering::Acquire) == 0 {
                    if arch::timer::counter().wrapping_sub(start) >= timeout {
                        break;
                    }

                    core::hint::spin_loop();
                }

                let cpu1_result = CPU1_WORK_DONE.load(Ordering::Acquire);

                if cpu1_result != 0 && cpu0_result != cpu1_result {
                    uart::puts("SMP BARRIER TEST PASSED\n");
                } else {
                    uart::puts("SMP BARRIER TEST FAILED\n");
                }

                let cpu1_heap_ok = CPU1_HEAP_OK.load(Ordering::Acquire) == 1;

                if cpu0_heap_ok && cpu1_heap_ok {
                    uart::puts("SMP HEAP TEST PASSED\n");
                } else {
                    uart::puts("SMP HEAP TEST FAILED\n");
                }
            }
        } else {
            uart::puts("CPU1 startup timed out\n");
        }
    }

    start_scheduler(0)
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    halt()
}

fn halt() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn exception_handler(frame: &mut ExceptionFrame) {
    let ec = arch::exception::exception_class(frame.esr);

    uart::write(|out| {
        out.puts("\nLych Kernel Exception\n");
        out.puts("-------------------------------\n");
    });

    uart::write(|out| {
        out.puts("Exception : ");
        out.puts(arch::exception::exception_name(ec));
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("ESR_EL1   : ");
        out.put_hex(frame.esr);
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("ELR_EL1   : ");
        out.put_hex(frame.elr);
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("SPSR_EL1  : ");
        out.put_hex(frame.spsr);
        out.putc(b'\n');
    });

    let previous_el = arch::exception::previous_exception_level(frame.spsr);

    uart::write(|out| {
        out.puts("Previous EL: ");
        out.puts(arch::exception::exception_level_name(previous_el));
        out.putc(b'\n');
    });

    match ec {
        arch::exception::EC_INSTRUCTION_ABORT_LOWER_EL
        | arch::exception::EC_INSTRUCTION_ABORT_SAME_EL => {
            uart::write(|out| {
                out.puts("FAR_EL1   : ");
                out.put_hex(arch::cpu::read_far_el1());
                out.putc(b'\n');
            });

            uart::write(|out| {
                out.puts("IFSC      : ");
                out.put_hex(frame.esr & 0x3f);
                out.putc(b'\n');
            });

            uart::write(|out| {
                out.puts("Fault     : ");
                out.puts(arch::exception::fault_status_name(frame.esr));
                out.putc(b'\n');
            });
        }

        arch::exception::EC_DATA_ABORT_LOWER_EL | arch::exception::EC_DATA_ABORT_SAME_EL => {
            uart::write(|out| {
                out.puts("FAR_EL1   : ");
                out.put_hex(arch::cpu::read_far_el1());
                out.putc(b'\n');
            });

            uart::write(|out| {
                out.puts("DFSC      : ");
                out.put_hex(frame.esr & 0x3f);
                out.putc(b'\n');
            });

            uart::write(|out| {
                out.puts("Fault     : ");
                out.puts(arch::exception::fault_status_name(frame.esr));
                out.putc(b'\n');
            });
        }

        _ => {}
    }

    if ec == arch::exception::EC_BREAKPOINT {
        // BRK is the only synchronous exception with a safe resume path:
        // the instruction has completed, so skip it and return.
        // ARM64 instructions are fixed-width (4 bytes).
        frame.elr += 4;
        return;
    }

    // Instruction/data aborts, unhandled traps, and unknown ECs have no
    // recovery path here. Returning would re-execute the faulting
    // instruction indefinitely, so stop after printing diagnostics.
    uart::puts("Unhandled synchronous exception; halting\n");
    halt();
}

#[unsafe(no_mangle)]
pub extern "C" fn irq_handler() -> u32 {
    let intid = arch::gic::acknowledge_interrupt();

    // IDs 1020-1023 are special interrupt IDs.
    if (1020..=1023).contains(&intid) {
        return intid;
    }

    if intid == arch::gic::TIMER_IRQ {
        arch::timer_tick::on_timer_interrupt();
        sched::request_reschedule();
    } else if let Some(kind) = arch::ipi::IpiKind::from_interrupt_id(intid) {
        arch::ipi::handle(kind);
    }

    arch::gic::end_interrupt(intid);
    sched::on_irq_return();
    intid
}

unsafe extern "C" {
    fn secondary_entry();
}

/// Rust entry point for a CPU started through PSCI.
#[unsafe(no_mangle)]
pub extern "C" fn secondary_rust_entry(cpu_id: u64) -> ! {
    // This first milestone intentionally supports CPU1 only.
    if cpu_id != 1 {
        loop {
            core::hint::spin_loop();
        }
    }

    // Initialize CPU-local architectural state only.
    // Do not initialize global memory, heap, or the GIC Distributor.
    arch::cpu::init();
    memory::mmu::install_page_table_root();
    arch::cpu::enable_mmu();

    uart::puts("CPU1: Initializing GIC Redistributor...\n");

    let redistributor = match arch::gic::init_redistributor() {
        Some(base) => base,
        None => {
            uart::puts("CPU1: GIC Redistributor not found!\n");
            loop {
                arch::cpu::wait_for_interrupt();
            }
        }
    };

    uart::write(|out| {
        out.puts("CPU1 GIC Redistributor: ");
        out.put_hex(redistributor as u64);
        out.putc(b'\n');
    });

    let start_ticks = arch::timer_tick::ticks();
    let start_counter = arch::timer::counter();
    let timeout_ticks = arch::timer::frequency() * 2;

    arch::timer_tick::init();

    while arch::timer_tick::ticks().wrapping_sub(start_ticks) < 5
        && arch::timer::counter().wrapping_sub(start_counter) < timeout_ticks
    {
        core::hint::spin_loop();
    }

    arch::timer_tick::shutdown();
    arch::cpu::enable_irq();

    let elapsed_ticks = arch::timer_tick::ticks().wrapping_sub(start_ticks);

    let elapsed_counter = arch::timer::counter().wrapping_sub(start_counter);

    uart::write(|out| {
        out.puts("CPU1 timer tick delta: ");
        out.put_hex(elapsed_ticks);
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("CPU1 timer elapsed counter: ");
        out.put_hex(elapsed_counter);
        out.putc(b'\n');
    });

    uart::write(|out| {
        out.puts("CPU1 timer timeout counter: ");
        out.put_hex(timeout_ticks);
        out.putc(b'\n');
    });

    SECONDARY_ONLINE.store(cpu_id, Ordering::Release);

    while CPU0_READY.load(Ordering::Acquire) == 0 {
        core::hint::spin_loop();
    }

    uart::puts("CPU1: Ready for SMP barrier\n");
    CPU1_READY.store(1, Ordering::Release);

    while SMP_START.load(Ordering::Acquire) == 0 {
        core::hint::spin_loop();
    }

    uart::puts("CPU1: Starting concurrent heap workload\n");

    let cpu1_heap_ok = run_concurrent_heap_workload(1);

    uart::puts(if cpu1_heap_ok {
        "CPU1: Heap workload passed\n"
    } else {
        "CPU1: Heap workload failed\n"
    });

    CPU1_HEAP_OK.store(cpu1_heap_ok as u64, Ordering::Release);

    uart::puts("CPU1: Starting workload\n");

    let cpu1_result = run_smp_workload(0x5678);
    CPU1_WORK_DONE.store(cpu1_result, Ordering::Release);

    uart::puts("CPU1: Workload complete\n");

    start_scheduler(1)
}
