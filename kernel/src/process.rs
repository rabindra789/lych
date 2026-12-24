use core::sync::atomic::{AtomicBool, Ordering};

pub struct Process {
    pid: u64,
    pub exit_status: Option<u64>,
}

impl Process {
    pub fn init() -> Self {
        // both CPUs map the same user stack. Only one thread can claim it.
        static INIT_STARTED: AtomicBool = AtomicBool::new(false);
        assert!(
            !INIT_STARTED.swap(true, Ordering::Relaxed),
            "init already started"
        );

        Self {
            pid: 1,
            exit_status: None,
        }
    }

    pub fn pid(&self) -> u64 {
        self.pid
    }
}
