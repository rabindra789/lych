use core::mem::{offset_of, size_of};

/// Saved AArch64 kernel execution context.
///
/// The field order must match the offsets in context.S.
#[repr(C)]
pub struct CpuContext {
    /// Callee-saved registers x19 through x30.
    pub x19_x30: [u64; 12],

    /// Saved stack pointer.
    pub sp: u64,

    /// Callee-saved FP/SIMD registers d8 through d15.
    pub d8_d15: [u64; 8],

    /// A suspended IRQ and a voluntary yield share this switch path.
    pub fpcr: u32,
    pub fpsr: u32,
}

impl CpuContext {
    pub const fn empty() -> Self {
        Self {
            x19_x30: [0; 12],
            sp: 0,
            d8_d15: [0; 8],
            fpcr: 0,
            fpsr: 0,
        }
    }
}

const _: () = {
    assert!(offset_of!(CpuContext, x19_x30) == 0);
    assert!(offset_of!(CpuContext, sp) == 96);
    assert!(offset_of!(CpuContext, d8_d15) == 104);
    assert!(offset_of!(CpuContext, fpcr) == 168);
    assert!(offset_of!(CpuContext, fpsr) == 172);
    assert!(size_of::<CpuContext>() == 176);
};

unsafe extern "C" {
    fn context_switch_asm(old: *mut CpuContext, new: *const CpuContext);
}

/// Cooperatively switch from one kernel context to another.
///
/// Both contexts must remain valid until their execution resumes.
/// The incoming context must have a valid stack and return address.
/// The caller must prevent concurrent access to both contexts.
pub unsafe fn switch(old: *mut CpuContext, new: *const CpuContext) {
    unsafe {
        context_switch_asm(old, new);
    }
}
