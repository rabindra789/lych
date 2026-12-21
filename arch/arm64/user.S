.section ".user.text", "ax"
.balign 4

.global user_entry
.global user_probe

user_entry:
    mov x0, #0x1234
    str x0, [sp, #-16]!
    svc #0

1:
    svc #1
    cbz x0, 1b

    ldr x0, [sp], #16
    adrp x1, __kernel_start

user_probe:
    ldr x2, [x1]
    svc #2
    b .

.section ".text", "ax"
.balign 4

.global enter_user
.global user_sync
.global user_irq

// x0 = user PC, x1 = user stack top.
enter_user:
    msr daifset,#2

    sub sp, sp, #816

    mov x2, sp
    mov x3, #51

1:
    stp xzr, xzr, [x2], #16
    subs x3, x3, #1
    b.ne 1b

    str x1, [sp, #248]

    mov x2, #0x340
    stp x0, x2, [sp, #256]

    b restore_user

.macro SAVE_USER
    sub sp, sp, #816

    .irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
        str x\n, [sp, #(8 * \n)]
    .endr

    .irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
        str q\n, [sp, #(304 + 16 * \n)]
    .endr

    mrs x0, sp_el0
    str x0, [sp, #248]

    mrs x0, elr_el1
    mrs x1, spsr_el1
    stp x0, x1, [sp, #256]

    mrs x0, fpcr
    mrs x1, fpsr
    stp x0, x1, [sp, #272]

    mrs x0, esr_el1
    mrs x1, far_el1
    stp x0, x1, [sp, #288]
.endm

user_sync:
    SAVE_USER

    mov x0, sp
    bl user_sync_handler

    b restore_user

user_irq:
    SAVE_USER

    bl user_irq_handler

restore_user:
    ldr x0, [sp, #248]
    msr sp_el0, x0

    ldp x0, x1, [sp, #256]
    msr elr_el1, x0
    msr spsr_el1, x1

    ldp x0, x1, [sp, #272]
    msr fpcr, x0
    msr fpsr, x1

    .irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
        ldr q\n, [sp, #(304 + 16 * \n)]
    .endr

    .irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
        ldr x\n, [sp, #(8 * \n)]
    .endr

    add sp, sp, #816

    eret