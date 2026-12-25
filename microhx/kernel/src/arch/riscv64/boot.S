.set PTE_KERNEL, 0xef

.pushsection .text.head, "ax"
.global _head
_head:
    j _start
    .balign 8
    .dword 0
    .dword __image_size
    .dword 0
    .word 2
    .word 0
    .ascii "MHXPROT1"
    .ascii "RISCV\0\0\0"
    .ascii "RSC\x05"
    .word 0

_start:
    csrw sie, zero
    csrw satp, zero
    mv s0, a0
    mv s1, a1
    lla t0, early_trap
    csrw stvec, t0

    lla t0, __bss_start
    lla t1, __bss_end
1:
    bgeu t0, t1, 2f
    sd zero, 0(t0)
    addi t0, t0, 8
    j 1b
2:
    lla s2, _head
    lla t0, kernel_phys_base
    sd s2, 0(t0)

    lla t0, boot_l1_kern
    li t1, 0
    li t3, 512
3:
    slli t2, t1, 21
    add t2, t2, s2
    srli t2, t2, 12
    slli t2, t2, 10
    ori t2, t2, PTE_KERNEL
    slli t4, t1, 3
    add t4, t4, t0
    sd t2, 0(t4)
    addi t1, t1, 1
    blt t1, t3, 3b

    lla t0, boot_root
    lla t1, boot_l1_kern
    srli t1, t1, 12
    slli t1, t1, 10
    ori t1, t1, 1
    li t2, 510 * 8
    add t2, t2, t0
    sd t1, 0(t2)

    mv a0, s2
    call map_gigapage
    beqz s1, 4f
    mv a0, s1
    call map_gigapage
4:
    lla t0, boot_root
    srli t0, t0, 12
    li t1, 8
    slli t1, t1, 60
    or t0, t0, t1
    sfence.vma
    csrw satp, t0
    sfence.vma

    ld t0, high_entry_addr
    jr t0

map_gigapage:
    lla t0, boot_root
    srli t1, a0, 30
    slli t2, t1, 28
    ori t2, t2, PTE_KERNEL
    slli t3, t1, 3
    add t3, t3, t0
    sd t2, 0(t3)
    addi t3, t1, 256
    slli t3, t3, 3
    add t3, t3, t0
    sd t2, 0(t3)
    ret

.global riscv_restart
riscv_restart:
    mv s0, a0
    mv s1, a1
    ld t0, high_entry_addr
    jr t0

high_entry:
    lla sp, boot_stack_top
    lla t0, early_trap
    csrw stvec, t0
    mv a0, s0
    mv a1, s1
    call riscv64_boot
5:
    wfi
    j 5b

.global riscv_secondary_entry
riscv_secondary_entry:
    csrw sie, zero
    mv s0, a0
    mv s1, a1
    lla t0, early_trap
    csrw stvec, t0
    lla t0, boot_root
    srli t0, t0, 12
    li t1, 8
    slli t1, t1, 60
    or t0, t0, t1
    sfence.vma
    csrw satp, t0
    sfence.vma
    ld t0, secondary_high_addr
    jr t0

secondary_high:
    lla t0, riscv_ap_stack
    ld sp, 0(t0)
    lla t0, early_trap
    csrw stvec, t0
    mv fp, zero
    mv a0, s0
    mv a1, s1
    call riscv64_secondary
6:
    wfi
    j 6b

.balign 4
early_trap:
    wfi
    j early_trap

.section .rodata
.balign 8
high_entry_addr:
    .dword high_entry
secondary_high_addr:
    .dword secondary_high

.section .data
.balign 8
.global kernel_phys_base
kernel_phys_base:
    .dword 0
.global riscv_ap_stack
riscv_ap_stack:
    .dword 0

.section .bss.boot, "aw", @nobits
.balign 4096
.global boot_root
boot_root:
    .skip 4096
.global boot_l1_kern
boot_l1_kern:
    .skip 4096
.balign 16
.global boot_stack_bottom
boot_stack_bottom:
    .skip 65536
.global boot_stack_top
boot_stack_top:
.popsection
