use crate::drivers::uart;
use crate::memory::mmu;

const SYS_WRITE: u64 = 64;
const SYS_EXIT: u64 = 93;

const EBADF: i64 = -9;
const EFAULT: i64 = -14;
const EINVAL: i64 = -22;
const ENOSYS: i64 = -38;

fn contains_range(start: u64, end: u64, address: u64, length: u64) -> bool {
    match address.checked_add(length) {
        Some(buffer_end) => address >= start && buffer_end <= end,
        None => false,
    }
}

fn write(fd: u64, address: u64, length: u64) -> i64 {
    if fd != 1 && fd != 2 {
        return EBADF;
    }

    if length == 0 {
        return 0;
    }

    if length > mmu::PAGE_SIZE {
        return EINVAL;
    }

    let code = mmu::user_code_address();
    let stack = mmu::user_stack_bottom();

    if !contains_range(code, code + mmu::PAGE_SIZE, address, length)
        && !contains_range(stack, mmu::user_stack_top(), address, length)
    {
        return EFAULT;
    }

    uart::write(|out| {
        for offset in 0..length {
            // The entire range was checked against the fixed user mappings.
            let byte = unsafe { ((address + offset) as *const u8).read_volatile() };

            out.putc(byte);
        }
    });

    length as i64
}

pub fn dispatch(number: u64, arg0: u64, arg1: u64, arg2: u64) -> i64 {
    match number {
        SYS_WRITE => write(arg0, arg1, arg2),

        SYS_EXIT => {
            uart::write(|out| {
                out.puts("User exited with status: ");
                out.put_hex(arg0);
                out.putc(b'\n');
            });

            crate::sched::exit();
        }

        _ => ENOSYS,
    }
}
