//! Two-CPU QEMU regression workload for preemption and wake ordering.
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{WakeHandle, block, spawn};
use crate::arch::{cpu, timer};
use crate::drivers::uart;
use crate::sync::spinlock::SpinLock;

const ROUNDS: u64 = 64;

struct CheckState {
    worker: SpinLock<Option<WakeHandle>>,
    started: AtomicBool,
    timer_verified: AtomicBool,
    sent_early_wake: AtomicBool,
    waiting: AtomicU64,
    finished_sending: AtomicBool,
}

static CPUS: [CheckState; 2] = [const {
    CheckState {
        worker: SpinLock::new(None),
        started: AtomicBool::new(false),
        timer_verified: AtomicBool::new(false),
        sent_early_wake: AtomicBool::new(false),
        waiting: AtomicU64::new(0),
        finished_sending: AtomicBool::new(false),
    }
}; 2];
static ENTERING_IDLE: AtomicBool = AtomicBool::new(false);

pub(crate) fn run(arg: u64) {
    let local = &CPUS[arg as usize];
    let peer = &CPUS[1 - arg as usize];
    let handle = spawn(worker, arg);
    *local.worker.lock_irqsave() = Some(handle);

    // This thread never yields here. Its local child needs timer preemption.
    while !local.started.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    local.timer_verified.store(true, Ordering::Release);
    while !peer.timer_verified.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    let remote = peer.worker.lock_irqsave().take().unwrap();
    remote.wake();
    peer.sent_early_wake.store(true, Ordering::Release);

    for round in 1..=ROUNDS {
        while peer.waiting.load(Ordering::Acquire) < round {
            core::hint::spin_loop();
        }
        remote.wake();
    }
    local.finished_sending.store(true, Ordering::Release);
    if arg == 1 {
        while !ENTERING_IDLE.load(Ordering::Acquire) {
            core::hint::spin_loop();
        }
        let start = timer::counter();
        while timer::counter().wrapping_sub(start) < timer::frequency() / 4 {
            core::hint::spin_loop();
        }
        remote.wake();
    }
}

fn worker(arg: u64) {
    let local = &CPUS[arg as usize];
    local.started.store(true, Ordering::Release);
    while !local.sent_early_wake.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    // The first wake has already completed. Blocking must consume its permit.
    block();
    for round in 1..=ROUNDS {
        local.waiting.store(round, Ordering::Release);
        block();
        assert_eq!(cpu::cpu_affinity(), arg);
    }
    if arg == 0 {
        while !local.finished_sending.load(Ordering::Acquire) {
            core::hint::spin_loop();
        }
        // With no local tick, only a remote interrupt can wake the idle CPU.
        timer::disable_physical_timer();
        ENTERING_IDLE.store(true, Ordering::Release);
        block();
        crate::arch::timer_tick::init();
    }
    uart::write(|out| {
        out.puts("Scheduler check passed on CPU ");
        out.put_hex(arg);
        out.putc(b'\n');
    });
}
