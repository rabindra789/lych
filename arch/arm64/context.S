/*
 * AArch64 cooperative context switch.
 *
 * x0 = outgoing CpuContext
 * x1 = incoming CpuContext
 *
 * CpuContext offsets:
 *   0  - x19
 *   8  - x20
 *   16 - x21
 *   24 - x22
 *   32 - x23
 *   40 - x24
 *   48 - x25
 *   56 - x26
 *   64 - x27
 *   72 - x28
 *   80 - x29
 *   88 - x30
 *   96 - SP
 *   104 - d8 through d15
 *   168 - FPCR and FPSR (32 bits each)
*/

.section ".text"
.balign 4

.global context_switch_asm
.type context_switch_asm, %function

context_switch_asm:
    // Save outgoing callee-saved registers.
    stp x19, x20, [x0, #0]
    stp x21, x22, [x0, #16]
    stp x23, x24, [x0, #32]
    stp x25, x26, [x0, #48]
    stp x27, x28, [x0, #64]
    stp x29, x30, [x0, #80]

    mov x9, sp
    str x9, [x0, #96]

    // Save outgoing callee-saved FP/SIMD registers.
    stp d8, d9, [x0, #104]
    stp d10, d11, [x0, #120]
    stp d12, d13, [x0, #136]
    stp d14, d15, [x0, #152]
    mrs x9, fpcr
    mrs x10, fpsr
    stp w9, w10, [x0, #168]

    // Restore incoming callee-saved registers.
    ldp x19, x20, [x1, #0]
    ldp x21, x22, [x1, #16]
    ldp x23, x24, [x1, #32]
    ldp x25, x26, [x1, #48]
    ldp x27, x28, [x1, #64]
    ldp x29, x30, [x1, #80]

    // Restore incoming callee-saved FP/SIMD registers.
    ldp d8, d9, [x1, #104]
    ldp d10, d11, [x1, #120]
    ldp d12, d13, [x1, #136]
    ldp d14, d15, [x1, #152]
    ldp w9, w10, [x1, #168]
    msr fpcr, x9
    msr fpsr, x10

    ldr x9, [x1, #96]
    mov sp, x9

    // Resume the incoming context.
    ret

.size context_switch_asm, . - context_switch_asm
