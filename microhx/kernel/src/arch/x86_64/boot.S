.set MB2_MAGIC, 0xe85250d6

.pushsection .multiboot2, "a"
.balign 8
mb2_header:
    .long MB2_MAGIC
    .long 0
    .long mb2_header_end - mb2_header
    .long 0x100000000 - (MB2_MAGIC + (mb2_header_end - mb2_header))
    .short 0
    .short 0
    .long 8
mb2_header_end:

.section .note.Xen, "a"
.balign 4
    .long 4
    .long 4
    .long 18
    .asciz "Xen"
    .balign 4
    .long _start32_pa
    .balign 4

.macro BOOT_TABLES
    mov $(__bss_start_pa), %edi
    mov $(__bss_end_pa), %ecx
    sub %edi, %ecx
    xor %eax, %eax
    rep stosb

    mov $(boot_pd_pa), %edi
    xor %ecx, %ecx
1:
    mov %ecx, %eax
    shl $21, %eax
    or $0x83, %eax
    mov %eax, (%edi,%ecx,8)
    movl $0, 4(%edi,%ecx,8)
    inc %ecx
    cmp $2048, %ecx
    jb 1b

    mov $(boot_pdpt_low_pa), %edi
    mov $(boot_pd_pa + 3), %eax
    mov %eax, 0(%edi)
    add $4096, %eax
    mov %eax, 8(%edi)
    add $4096, %eax
    mov %eax, 16(%edi)
    add $4096, %eax
    mov %eax, 24(%edi)

    mov $(boot_pd_kern_pa), %edi
    xor %ecx, %ecx
1:
    mov %ecx, %eax
    shl $21, %eax
    or $0x83, %eax
    mov %eax, (%edi,%ecx,8)
    movl $0, 4(%edi,%ecx,8)
    inc %ecx
    cmp $512, %ecx
    jb 1b

    mov $(boot_pdpt_high_pa), %edi
    mov $(boot_pd_kern_pa + 3), %eax
    mov %eax, 510*8(%edi)

    mov $(boot_pml4_pa), %edi
    mov $(boot_pdpt_low_pa + 3), %eax
    mov %eax, 0(%edi)
    mov %eax, 256*8(%edi)
    mov $(boot_pdpt_high_pa + 3), %eax
    mov %eax, 511*8(%edi)

.endm

.section .note.MicroHX, "a"
.balign 4
    .long 8
    .long 16
    .long 1
    .ascii "MicroHX\0"
    .long 1
    .long 0
    .quad _start64_pa

.section .text.boot, "ax"
.code32
.global _start32
_start32:
    cli
    cld
    mov %eax, %ebp
    mov %ebx, %esi

start32_common:
    BOOT_TABLES

    mov $0xa0, %edi
    xor %eax, %eax
    cpuid
    cmp $7, %eax
    jb 1f
    mov $7, %eax
    xor %ecx, %ecx
    cpuid
    bt $16, %ecx
    jnc 1f
    or $0x1000, %edi
1:
    mov %cr4, %eax
    and $~0x1000, %eax
    or %edi, %eax
    mov %eax, %cr4

    mov $(boot_pml4_pa), %eax
    test $0x1000, %edi
    jz 2f
    mov $(boot_pml4_pa + 3), %ecx
    mov %ecx, (boot_pml5_pa)
    mov %ecx, (boot_pml5_pa + 511 * 8)
    mov $(boot_pml5_pa), %eax
2:
    mov %eax, %cr3

    mov $0xc0000080, %ecx
    rdmsr
    or $0x901, %eax
    wrmsr

    mov %cr0, %eax
    or $0x80010001, %eax
    mov %eax, %cr0

    lgdt (boot_gdtr_pa)
    ljmp $0x08, $(start64_low_pa)

.global start64_compat
start64_compat:
    mov $0x10, %eax
    mov %eax, %ds
    mov %eax, %es
    mov %eax, %ss
    mov %cr0, %eax
    and $0x7fffffff, %eax
    mov %eax, %cr0
    jmp start32_common

.code64
.global _start64
_start64:
    cli
    cld
    mov %rdi, %rsi
    shr $32, %rdi
    jnz 9f
    mov $0x4d485831, %ebp

    lgdt (boot_gdtr64_pa)
    pushq $0x18
    mov $(start64_compat_pa), %eax
    push %rax
    lretq
9:
    hlt
    jmp 9b

.global start64_low
start64_low:
    mov $0x10, %eax
    mov %eax, %ds
    mov %eax, %es
    mov %eax, %ss
    xor %eax, %eax
    mov %eax, %fs
    mov %eax, %gs
    movabs $start64_high, %rax
    jmp *%rax

.global x86_64_restart
x86_64_restart:
    mov %edi, %ebp
    jmp *start64_high_addr(%rip)

start64_high:
    movabs $boot_stack_top, %rsp
    mov %ebp, %edi
    mov %esi, %esi
    xor %ebp, %ebp
    call x86_64_boot
2:
    hlt
    jmp 2b

.section .rodata
.balign 8
start64_high_addr:
    .quad start64_high
.balign 16
.global boot_gdt
boot_gdt:
    .quad 0
    .quad 0x00af9a000000ffff
    .quad 0x00cf92000000ffff
    .quad 0x00cf9a000000ffff
boot_gdt_end:
.global boot_gdtr
boot_gdtr:
    .short boot_gdt_end - boot_gdt - 1
    .long boot_gdt_pa
.balign 16
.global boot_gdtr64
boot_gdtr64:
    .short boot_gdt_end - boot_gdt - 1
    .quad boot_gdt_pa

.section .bss.boot, "aw", @nobits
.balign 4096
.global boot_pml5
boot_pml5:
    .skip 4096
.global boot_pml4
boot_pml4:
    .skip 4096
.global boot_pdpt_low
boot_pdpt_low:
    .skip 4096
.global boot_pdpt_high
boot_pdpt_high:
    .skip 4096
.global boot_pd
boot_pd:
    .skip 4096 * 4
.global boot_pd_kern
boot_pd_kern:
    .skip 4096
.balign 16
.global boot_stack_bottom
boot_stack_bottom:
    .skip 65536
.global boot_stack_top
boot_stack_top:
.popsection
