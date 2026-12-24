use alloc::alloc::{alloc, dealloc};
use alloc::sync::Arc;
use core::alloc::Layout;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::arch::context::CpuContext;
use crate::arch::{cpu, ipi};
use crate::process::Process;

const KERNEL_STACK_SIZE: usize = 16 * 1024;

static NEXT_THREAD_ID: AtomicU64 = AtomicU64::new(1);

pub type ThreadEntry = fn(u64);

struct WakeState {
    owner: u64,
    pending: AtomicBool,
}

/// A wake handle may outlive the thread. It only owns the notification.
#[derive(Clone)]
pub struct WakeHandle(Arc<WakeState>);

impl WakeHandle {
    /// Supply one permit to block(). Repeated notifications coalesce.
    pub fn wake(&self) {
        if !self.0.pending.swap(true, Ordering::Release) {
            ipi::send(self.0.owner, ipi::IpiKind::Reschedule);
        }
    }

    pub(super) fn take_notification(&self) -> bool {
        self.0.pending.swap(false, Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreadState {
    Ready,
    Running,
    Blocked,
    Exited,
    Sleeping { start: u64, duration: u64 },
}

struct KernelStack {
    base: *mut u8,
}

impl KernelStack {
    fn new() -> Self {
        let layout = Self::layout();
        let base = unsafe { alloc(layout) };

        assert!(!base.is_null(), "kernel stack allocation failed");

        Self { base }
    }

    fn layout() -> Layout {
        Layout::from_size_align(KERNEL_STACK_SIZE, 16).unwrap()
    }

    fn top(&self) -> u64 {
        self.base as u64 + KERNEL_STACK_SIZE as u64
    }
}

impl Drop for KernelStack {
    fn drop(&mut self) {
        unsafe {
            dealloc(self.base, Self::layout());
        }
    }
}

pub(super) enum ThreadKind {
    Kernel(ThreadEntry, u64),
    User(Process),
}

pub struct Thread {
    pub id: u64,
    pub context: CpuContext,
    pub state: ThreadState,
    pub wake: WakeHandle,
    pub(super) kind: ThreadKind,

    _stack: KernelStack,
}

impl Thread {
    pub(super) fn new(kind: ThreadKind) -> Self {
        let stack = KernelStack::new();
        let mut context = CpuContext::empty();

        context.sp = stack.top();

        // Start execution at the kernel thread trampoline.
        context.x19_x30[11] = super::thread_start as *const () as u64;

        Self {
            id: NEXT_THREAD_ID.fetch_add(1, Ordering::Relaxed),
            context,
            state: ThreadState::Ready,
            wake: WakeHandle(Arc::new(WakeState {
                owner: cpu::read_mpidr_el1(),
                pending: AtomicBool::new(false),
            })),
            kind,
            _stack: stack,
        }
    }
}
