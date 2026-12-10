mod thread;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use core::arch::asm;

use crate::arch::{context, cpu};
use crate::drivers::uart;

use context::CpuContext;
use thread::{Thread, ThreadEntry, ThreadState};

struct Scheduler {
    context: CpuContext,
    ready: VecDeque<Box<Thread>>,
    current: *mut Thread,
}

impl Scheduler {
    fn new() -> Self {
        Self {
            context: CpuContext::empty(),
            ready: VecDeque::new(),
            current: core::ptr::null_mut(),
        }
    }

    fn spawn(&mut self, entry: ThreadEntry, arg: u64) {
        self.ready.push_back(Box::new(Thread::new(entry, arg)));
    }
}

/// Install the scheduler pointer for the current CPU.
fn set_current_scheduler(scheduler: *mut Scheduler) {
    unsafe {
        asm!(
            "msr TPIDR_EL1, {scheduler}",
            scheduler = in(reg) scheduler,
            options(nostack, preserves_flags)
        );
    }
}

/// Return the scheduler belonging to the current CPU.
fn current_scheduler() -> *mut Scheduler {
    let scheduler: *mut Scheduler;

    unsafe {
        asm!(
            "mrs {scheduler}, TPIDR_EL1",
            scheduler = out(reg) scheduler,
            options(nostack, preserves_flags)
        );
    }

    scheduler
}

fn current_thread() -> *mut Thread {
    let scheduler = current_scheduler();

    assert!(!scheduler.is_null());

    let thread = unsafe { (*scheduler).current };

    assert!(!thread.is_null());

    thread
}

/// First execution point of a newly created kernel thread.
extern "C" fn thread_start() -> ! {
    let thread = current_thread();

    let entry = unsafe { (*thread).entry };
    let arg = unsafe { (*thread).arg };

    cpu::enable_irq();

    entry(arg);

    exit();
}

/// Yield execution to the current CPU's scheduler.
///
/// Must be called from thread context with IRQs enabled
/// and without holding any kernel locks.
pub fn yield_now() {
    cpu::disable_irq();

    let scheduler = current_scheduler();
    let thread = current_thread();

    unsafe {
        (*thread).state = ThreadState::Ready;

        context::switch(&raw mut (*thread).context, &raw const (*scheduler).context);
    }

    cpu::enable_irq();
}

/// Finish the current kernel thread.
fn exit() -> ! {
    cpu::disable_irq();

    let scheduler = current_scheduler();
    let thread = current_thread();

    unsafe {
        (*thread).state = ThreadState::Exited;

        context::switch(&raw mut (*thread).context, &raw const (*scheduler).context);
    }

    panic!("exited thread resumed");
}

/// Start cooperative scheduling on the current CPU.
pub fn run(entries: &[(ThreadEntry, u64)]) -> ! {
    let mut scheduler = Scheduler::new();

    for &(entry, arg) in entries {
        scheduler.spawn(entry, arg);
    }

    let scheduler = &raw mut scheduler;

    set_current_scheduler(scheduler);

    uart::write(|out| {
        out.puts("Scheduler initialized on CPU: ");
        out.put_hex(cpu::cpu_affinity());
        out.putc(b'\n');
    });

    loop {
        cpu::disable_irq();

        let next = unsafe { (*scheduler).ready.pop_front() };

        let Some(thread) = next else {
            cpu::enable_irq();
            cpu::wait_for_interrupt();
            continue;
        };

        let thread = Box::into_raw(thread);

        unsafe {
            (*thread).state = ThreadState::Running;
            (*scheduler).current = thread;

            context::switch(&raw mut (*scheduler).context, &raw const (*thread).context);

            (*scheduler).current = core::ptr::null_mut();
        }

        cpu::enable_irq();

        // We are back on the scheduler stack.
        let thread = unsafe { Box::from_raw(thread) };

        match thread.state {
            ThreadState::Ready => unsafe {
                (*scheduler).ready.push_back(thread);
            },

            ThreadState::Exited => {
                uart::write(|out| {
                    out.puts("Thread exited: ");
                    out.put_hex(thread.id);
                    out.putc(b'\n');
                });

                drop(thread);
            }

            ThreadState::Running => {
                panic!("invalid thread state");
            }
        }
    }
}
