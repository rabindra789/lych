#[cfg(feature = "scheduler-check")]
pub(crate) mod check;
mod thread;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use core::arch::asm;

use crate::arch::{context, cpu, timer, timer_tick};
use crate::drivers::uart;
use crate::process::Process;

use context::CpuContext;
use thread::{Thread, ThreadKind, ThreadState};
pub use thread::{ThreadEntry, WakeHandle};

struct Scheduler {
    context: CpuContext,
    ready: VecDeque<Box<Thread>>,
    blocked: VecDeque<Box<Thread>>,
    current: *mut Thread,
    need_resched: bool,
}

impl Scheduler {
    fn new() -> Self {
        Self {
            context: CpuContext::empty(),
            ready: VecDeque::new(),
            blocked: VecDeque::new(),
            current: core::ptr::null_mut(),
            need_resched: false,
        }
    }

    fn spawn(&mut self, kind: ThreadKind) -> WakeHandle {
        let thread = Box::new(Thread::new(kind));
        let wake = thread.wake.clone();
        self.ready.push_back(thread);
        wake
    }

    fn collect_woken_threads(&mut self) {
        let now = timer::counter();

        for _ in 0..self.blocked.len() {
            let mut thread = self.blocked.pop_front().unwrap();

            let ready = match thread.state {
                ThreadState::Blocked => thread.wake.take_notification(),
                ThreadState::Sleeping { start, duration } => now.wrapping_sub(start) >= duration,
                _ => panic!("unexpected thread state in blocked queue"),
            };

            if ready {
                thread.state = ThreadState::Ready;
                self.ready.push_back(thread);
            } else {
                self.blocked.push_back(thread);
            }
        }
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

/// A new thread starts on its own kernel stack with IRQs masked.
extern "C" fn thread_start() -> ! {
    // The local scheduler owns this thread. Copy its entry before enabling IRQs.
    let kind = unsafe { &(*current_thread()).kind };
    let ThreadKind::Kernel(entry, arg) = *kind else {
        // Process::init claimed the user stack. ERET restores the user IRQ mask.
        unsafe { crate::arch::user::run() }
    };

    cpu::enable_irq();

    entry(arg);

    exit();
}

/// Enter a scheduler operation from an IRQ-enabled kernel thread.
fn mask_thread_irqs() {
    let flags: u64;
    unsafe {
        asm!("mrs {flags}, daif", flags = out(reg) flags);
    }
    assert_eq!(flags & (1 << 7), 0, "thread operation with IRQs masked");
    cpu::disable_irq();
}

/// Start a new thread on the caller's CPU.
pub fn spawn(entry: ThreadEntry, arg: u64) -> WakeHandle {
    spawn_thread(ThreadKind::Kernel(entry, arg))
}

pub(crate) fn spawn_init() {
    spawn_thread(ThreadKind::User(Process::init()));
}

fn spawn_thread(kind: ThreadKind) -> WakeHandle {
    mask_thread_irqs();
    current_thread();
    // Only this CPU accesses the scheduler, with IRQs masked.
    let wake = unsafe { (*current_scheduler()).spawn(kind) };
    cpu::enable_irq();
    wake
}

/// Block until a wake permit is available. Callers waiting on a shared
/// condition must recheck that condition after each return.
pub fn block() {
    mask_thread_irqs();
    let thread = current_thread();
    // A racing wake stays pending until this check or the scheduler's
    // blocked-queue scan consumes it. Only the owner moves the thread.
    if !unsafe { (*thread).wake.take_notification() } {
        switch_to_scheduler(ThreadState::Blocked);
    }
    cpu::enable_irq();
}

/// Sleep for at leaast the requested number of milliseconds.
/// Call from an IRQ-enabled kernel thread without holding any kernel locks.
pub fn sleep_ms(milliseconds: u32) {
    {
        if milliseconds == 0 {
            return;
        }

        let duration = (timer::frequency() * u64::from(milliseconds)).div_ceil(1000);

        mask_thread_irqs();
        let start = timer::counter();
        switch_to_scheduler(ThreadState::Sleeping { start, duration });
        cpu::enable_irq();
    }
}

/// Called with IRQs masked by the local interrupt handler.
pub(super) fn request_reschedule() {
    let scheduler = current_scheduler();
    if !scheduler.is_null() {
        unsafe { (*scheduler).need_resched = true };
    }
}

/// The vector has saved the interrupted state and the GIC has received EOI.
/// Resuming this continuation returns through the same IRQ frame and ERET.
pub(super) fn on_irq_return() {
    let scheduler = current_scheduler();
    if scheduler.is_null() {
        return;
    }
    // IRQs stay masked through the switch. Scheduler/idle IRQs have no
    // current thread and must finish on the boot stack.
    unsafe {
        if (*scheduler).need_resched && !(*scheduler).current.is_null() {
            (*scheduler).need_resched = false;
            if !(*scheduler).ready.is_empty() || !(*scheduler).blocked.is_empty() {
                switch_to_scheduler(ThreadState::Ready);
            }
        }
    }
}

/// Yield execution to the current CPU's scheduler.
///
/// Must be called from thread context with IRQs enabled
/// and without holding any kernel locks.
pub fn yield_now() {
    mask_thread_irqs();
    switch_to_scheduler(ThreadState::Ready);
    cpu::enable_irq();
}

/// IRQs must be masked, with no live queue borrows across the switch.
fn switch_to_scheduler(state: ThreadState) {
    let scheduler = current_scheduler();
    let thread = current_thread();

    unsafe {
        (*thread).state = state;

        context::switch(&raw mut (*thread).context, &raw const (*scheduler).context);
    }
}

pub(crate) fn current_pid() -> u64 {
    // SVC entry masks IRQs only the PID leaves this function.
    let kind = unsafe { &(*current_thread()).kind };
    match kind {
        ThreadKind::User(process) => process.pid(),
        ThreadKind::Kernel(..) => panic!("kernel thread has no PID"),
    }
}

pub(crate) fn exit_process(status: u64) -> ! {
    // The current thread owns the process until it switches back to the scheduler.
    let kind = unsafe { &mut (*current_thread()).kind };
    let ThreadKind::User(process) = kind else {
        panic!("kernel thread tried to exit a process");
    };

    process.exit_status = Some(status);
    exit();
}

/// Finish the current kernel thread.
pub(crate) fn exit() -> ! {
    cpu::disable_irq();

    switch_to_scheduler(ThreadState::Exited);

    panic!("exited thread resumed");
}

/// Start the CPU-local round-robin scheduler and its preemption timer.
pub fn run(entries: &[(ThreadEntry, u64)]) -> ! {
    let mut scheduler = Scheduler::new();

    for &(entry, arg) in entries {
        scheduler.spawn(ThreadKind::Kernel(entry, arg));
    }

    let scheduler = &raw mut scheduler;

    set_current_scheduler(scheduler);
    timer_tick::init();

    uart::write(|out| {
        out.puts("Scheduler initialized on CPU: ");
        out.put_hex(cpu::cpu_affinity());
        out.putc(b'\n');
    });

    let mut yielded_thread = None;
    loop {
        cpu::disable_irq();

        // Every queue is owned by this CPU. Keep IRQs masked through the
        // empty check and WFI so a pending wake interrupt cannot be lost.
        let next = unsafe {
            (*scheduler).need_resched = false;
            (*scheduler).collect_woken_threads();
            // Give an awakened peer a turn before the interrupted thread.
            if let Some(thread) = yielded_thread.take() {
                (*scheduler).ready.push_back(thread);
            }
            (*scheduler).ready.pop_front()
        };

        let Some(thread) = next else {
            cpu::wait_for_interrupt();
            cpu::enable_irq();
            continue;
        };

        let thread = Box::into_raw(thread);

        unsafe {
            (*thread).state = ThreadState::Running;
            (*scheduler).current = thread;

            context::switch(&raw mut (*scheduler).context, &raw const (*thread).context);

            (*scheduler).current = core::ptr::null_mut();
        }

        // We are back on the scheduler stack.
        let thread = unsafe { Box::from_raw(thread) };

        match thread.state {
            ThreadState::Ready => yielded_thread = Some(thread),
            ThreadState::Blocked => unsafe {
                (*scheduler).blocked.push_back(thread);
            },

            ThreadState::Sleeping { start, duration } => {
                unsafe {
                    (*scheduler).blocked.push_back(thread);
                }

                #[cfg(feature = "scheduler-check")]
                check::on_sleep_queued(start, duration);

                #[cfg(not(feature = "scheduler-check"))]
                let _ = (start, duration);
            }
            ThreadState::Exited => {
                uart::write(|out| {
                    if let ThreadKind::User(process) = &thread.kind {
                        out.puts("Process ");
                        out.put_hex(process.pid());
                        if let Some(status) = process.exit_status {
                            out.puts(" exited with status: ");
                            out.put_hex(status);
                        } else {
                            out.puts(" FAIL: terminated without exit()");
                        }
                        out.putc(b'\n');
                    }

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
