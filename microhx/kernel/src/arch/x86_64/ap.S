.set TRAMP, 0x8000

.pushsection .rodata
.balign 16
.global x86_64_ap_start
x86_64_ap_start:
.code16
    cli
    cld
    xor %ax, %ax
    mov %ax, %ds
    lgdtl (ap_gdtr - x86_64_ap_start + TRAMP)
    mov %cr0, %eax
    or $1, %eax
    mov %eax, %cr0
    ljmpl $0x18, $(ap_protected - x86_64_ap_start + TRAMP)

.code32
ap_protected:
    mov $0x10, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %ss
    mov %cr4, %eax
    or (x86_64_ap_cr4 - x86_64_ap_start + TRAMP), %eax
    mov %eax, %cr4
    mov (x86_64_ap_cr3 - x86_64_ap_start + TRAMP), %eax
    mov %eax, %cr3
    mov $0xc0000080, %ecx
    rdmsr
    or $0x901, %eax
    wrmsr
    mov %cr0, %eax
    or $0x80010001, %eax
    mov %eax, %cr0
    ljmp $0x08, $(ap_long - x86_64_ap_start + TRAMP)

.code64
ap_long:
    mov $0x10, %eax
    mov %eax, %ds
    mov %eax, %es
    mov %eax, %ss
    xor %eax, %eax
    mov %eax, %fs
    mov %eax, %gs
    mov (x86_64_ap_stack - x86_64_ap_start + TRAMP), %rsp
    mov (x86_64_ap_index - x86_64_ap_start + TRAMP), %rdi
    mov (x86_64_ap_entry - x86_64_ap_start + TRAMP), %rax
    xor %ebp, %ebp
    jmp *%rax

.balign 8
ap_gdt:
    .quad 0
    .quad 0x00af9a000000ffff
    .quad 0x00cf92000000ffff
    .quad 0x00cf9a000000ffff
ap_gdt_end:
ap_gdtr:
    .short ap_gdt_end - ap_gdt - 1
    .long ap_gdt - x86_64_ap_start + TRAMP
.balign 8
.global x86_64_ap_cr3
x86_64_ap_cr3:
    .quad 0
.global x86_64_ap_cr4
x86_64_ap_cr4:
    .quad 0
.global x86_64_ap_stack
x86_64_ap_stack:
    .quad 0
.global x86_64_ap_index
x86_64_ap_index:
    .quad 0
.global x86_64_ap_entry
x86_64_ap_entry:
    .quad 0
.global x86_64_ap_end
x86_64_ap_end:
.popsection
