.section ".user.text", "ax"
.balign 4

.global user_entry
.type user_entry, %function

user_entry:
    mov x0, #0x1234

    svc #0

1:
    b 1b

.size user_entry, . - user_entry