use alloc::alloc::{alloc, dealloc};
use core::alloc::Layout;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::arch::context::CpuContext;

const KERNEL_STACK_SIZE: usize = 16 * 1024;

static NEXT_THREAD_ID: AtomicU64 = AtomicU64::new(1);

pub type ThreadEntry = fn(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreadState {
    Ready,
    Running,
    Exited,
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

pub struct Thread {
    pub id: u64,
    pub context: CpuContext,
    pub state: ThreadState,
    pub entry: ThreadEntry,
    pub arg: u64,

    _stack: KernelStack,
}

impl Thread {
    pub fn new(entry: ThreadEntry, arg: u64) -> Self {
        let stack = KernelStack::new();
        let mut context = CpuContext::empty();

        context.sp = stack.top();

        // Start execution at the kernel thread trampoline.
        context.x19_x30[11] = super::thread_start as *const () as u64;

        Self {
            id: NEXT_THREAD_ID.fetch_add(1, Ordering::Relaxed),
            context,
            state: ThreadState::Ready,
            entry,
            arg,
            _stack: stack,
        }
    }
}
