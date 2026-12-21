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

static SLEEP_CHECK_ARMED: AtomicBool = AtomicBool::new(false);
static SLEEP_QUEUED: AtomicBool = AtomicBool::new(false);
static SLEEP_START: AtomicU64 = AtomicU64::new(0);
static SLEEP_DURATION: AtomicU64 = AtomicU64::new(0);
static POST_SLEEP_BLOCK_RETURNED: AtomicBool = AtomicBool::new(false);

/// Called on the scheduler stack after a sleeping thread has been queued.
pub(super) fn on_sleep_queued(start: u64, duration: u64) {
    if cpu::cpu_affinity() != 0 || !SLEEP_CHECK_ARMED.swap(false, Ordering::Relaxed) {
        return;
    }

    SLEEP_START.store(start, Ordering::Relaxed);
    SLEEP_DURATION.store(duration, Ordering::Relaxed);
    SLEEP_QUEUED.store(true, Ordering::Release);
}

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
        wait_for_flag(
            &ENTERING_IDLE,
            "FAIL: CPU0 never entered the idle-wake check\n",
        );

        let start = timer::counter();

        while timer::counter().wrapping_sub(start) < timer::frequency() / 4 {
            core::hint::spin_loop();
        }

        remote.wake();
        wait_for_flag(&SLEEP_QUEUED, "FAIL: CPU0 never queued its timed sleep\n");

        let sleep_start = SLEEP_START.load(Ordering::Relaxed);
        let sleep_duration = SLEEP_DURATION.load(Ordering::Relaxed);

        remote.wake();

        let elapsed = timer::counter().wrapping_sub(sleep_start);
        if elapsed >= sleep_duration {
            uart::puts("FAIL: CPU1 missed the wake-during-sleep window\n");
            panic!("wake timing unverified");
        }

        wait_for_flag(
            &POST_SLEEP_BLOCK_RETURNED,
            "FAIL: CPU0 did not return from block after its timed sleep\n",
        );

        uart::puts("PASS: cross-CPU wake permit survived timed sleep\n");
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
        wait_for_flag(
            &local.finished_sending,
            "FAIL: CPU0 sender did not finish its wake rounds\n",
        );

        // Exercise the original idle wake with CPU0's local timer disabled.
        timer::disable_physical_timer();
        ENTERING_IDLE.store(true, Ordering::Release);
        block();
        crate::arch::timer_tick::init();

        // The next wake from CPU1 belongs to the timed-sleep test.
        SLEEP_CHECK_ARMED.store(true, Ordering::Relaxed);
    }

    let start = timer::counter();
    super::sleep_ms(250);

    let elapsed = timer::counter().wrapping_sub(start);
    assert!(elapsed >= timer::frequency().div_ceil(4));
    assert_eq!(cpu::cpu_affinity(), arg);

    if arg == 0 {
        // CPU1 supplied one permit while this thread was sleeping.
        block();
        POST_SLEEP_BLOCK_RETURNED.store(true, Ordering::Release);
    }

    uart::write(|out| {
        out.puts("Scheduler check passed on CPU ");
        out.put_hex(arg);
        out.putc(b'\n');
    });

    if arg == 0 {
        crate::arch::user::run();
    }
}

fn wait_for_flag(flag: &AtomicBool, failure: &str) {
    let start = timer::counter();
    let timeout = timer::frequency().saturating_mul(5);

    while !flag.load(Ordering::Acquire) {
        if timer::counter().wrapping_sub(start) >= timeout {
            uart::puts(failure);
            panic!("scheduler check timed out");
        }

        // The thread that can advance this check may be ready on this CPU.
        super::yield_now();
    }
}
