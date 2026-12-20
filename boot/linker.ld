/* Define the memory layout of the kernel */

ENTRY(_start)

SECTIONS
{
    /* Load the kernel at 0x40080000. */
    . = 0x40080000;

    __kernel_start = .;

    .text.boot : ALIGN(4K)
    {
        KEEP(*(.text.boot))
    }

    .text : ALIGN(4K)
    {
        __text_start = .;
        *(.text*)
        __text_end = .;
    }

    .user.text : ALIGN(4K)
    {
        __user_text_start = .;

        KEEP(*(.user.text))

        . = ALIGN(4K);
        __user_text_end = .;
    }

    ASSERT(SIZEOF(.user.text) == 4096,
        "Embedded user program must occupy one page")

    .rodata : ALIGN(4K)
    {
        __rodata_start = .;
        *(.rodata*)
        __rodata_end = .;
    }

    .data : ALIGN(4K)
    {
        __data_start = .;
        *(.data*)
        __data_end = .;
    }

    . = ALIGN(4K);

    __user_text_bottom = .;
    . += 4K;
    __user_text_top = .;

    .bss (NOLOAD) : ALIGN(4K)
    {
        __bss_start = .;

        *(.bss*)
        *(COMMON)

        . = ALIGN(4K);

        __user_stack_bottom = .;
        . += 4K;
        __user_stack_top = .;

        __bss_end = .;
    }

    __kernel_end = .;

    /* Reverse a 16 KiB boot stack. */
    . = ALIGN(16);

    __boot_stack_bottom = .;
    BOOT_STACK_SIZE = 16K;
    . += BOOT_STACK_SIZE;
    __boot_stack_top = .;

    . = ALIGN(16);
    __secondary_stacks_bottom = .;
    SECONDARY_STACK_SIZE = 16K;
    SECONDARY_STACK_COUNT = 4;
    . += SECONDARY_STACK_SIZE * SECONDARY_STACK_COUNT;
    __secondary_stacks_top = .;

    /* Keep the memory allocator beyond all reserved boot stacks. */
    __stack_top = .;

    ASSERT(__stack_top <= 0x40200000,
        "Kernel and user image exceed the first 2 MiB block")
}