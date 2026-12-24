use core::mem::{offset_of, size_of};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::arch::{exception, gic, timer};
use crate::drivers::uart;
use crate::memory::mmu;

const EC_SVC64: u8 = 0x15;

static POLL_START: AtomicU64 = AtomicU64::new(0);
static TIMER_SEEN: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn enter_user(pc: u64, stack: u64) -> !;

    static user_probe: u8;
    static __kernel_start: u8;
    static user_after_probe: u8;
}

#[repr(C, align(16))]
pub struct UserFrame {
    x: [u64; 31],
    sp: u64,
    elr: u64,
    spsr: u64,
    fpcr: u64,
    fpsr: u64,
    esr: u64,
    far: u64,
    q: [u128; 32],
}

const _: () = {
    assert!(offset_of!(UserFrame, sp) == 248);
    assert!(offset_of!(UserFrame, elr) == 256);
    assert!(offset_of!(UserFrame, fpcr) == 272);
    assert!(offset_of!(UserFrame, esr) == 288);
    assert!(offset_of!(UserFrame, q) == 304);
    assert!(size_of::<UserFrame>() == 816);
};

pub unsafe fn run() -> ! {
    // The current thread owns SP_EL1.
    // Only CPU) uses this user stack.
    unsafe { enter_user(mmu::user_code_address(), mmu::user_stack_top()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn user_irq_handler() {
    if crate::irq_handler() == gic::TIMER_IRQ {
        TIMER_SEEN.store(true, Ordering::Relaxed);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn user_sync_handler(frame: &mut UserFrame) {
    let ec = exception::exception_class(frame.esr);
    let from_el0 = frame.spsr & 0x1f == 0;

    if from_el0 && ec == EC_SVC64 {
        match frame.esr & 0xffff {
            0 => {
                frame.x[0] =
                    crate::syscall::dispatch(frame.x[8], frame.x[0], frame.x[1], frame.x[2]) as u64;

                return;
            }

            1 if frame.x[0] == 0x1234 && frame.sp == mmu::user_stack_top() - 16 => {
                POLL_START.store(timer::counter(), Ordering::Relaxed);
                TIMER_SEEN.store(false, Ordering::Relaxed);

                uart::puts("PASS: EL0 SVC x0=0x1234\n");
                return;
            }

            2 => {
                let seen = TIMER_SEEN.load(Ordering::Relaxed);
                let start = POLL_START.load(Ordering::Relaxed);

                if !seen && timer::counter().wrapping_sub(start) >= timer::frequency() * 5 {
                    uart::puts("FAIL: no EL0 timer IRQ within five seconds\n");
                    crate::sched::exit();
                }

                frame.x[0] = seen as u64;
                return;
            }

            _ => {}
        }
    }

    // Check the exact faulting instruction, fault address, access direction and L3 permission fault.
    let kernel_page = &raw const __kernel_start as u64;

    if from_el0
        && ec == exception::EC_DATA_ABORT_LOWER_EL
        && frame.elr == &raw const user_probe as u64
        && frame.far == kernel_page
        && frame.esr & 0x47f == 0x0f
        && frame.x[0] == 0x1234
        && frame.sp == mmu::user_stack_top()
        && TIMER_SEEN.load(Ordering::Relaxed)
    {
        uart::puts("PASS: timer returned to EL0 and stack survived\n");
        uart::puts("PASS: EL0 kernel read denied\n");

        frame.elr = &raw const user_after_probe as u64;
        return;
    }

    uart::write(|out| {
        out.puts("FAIL: EL0 ESR=");
        out.put_hex(frame.esr);

        out.puts(" ELR=");
        out.put_hex(frame.elr);

        out.puts(" FAR=");
        out.put_hex(frame.far);

        out.putc(b'\n');
    });

    crate::sched::exit();
}
