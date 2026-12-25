use core::arch::global_asm;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Regs {
    pub eax: u32,
    pub ebx: u32,
    pub ecx: u32,
    pub edx: u32,
    pub esi: u32,
    pub edi: u32,
    pub ebp: u32,
    pub ds: u16,
    pub es: u16,
    pub eflags: u32,
}

pub const CARRY: u32 = 1;
pub const ZERO: u32 = 1 << 6;

#[unsafe(export_name = "hxboot_rm_regs")]
#[unsafe(link_section = ".lowdata")]
static mut RM_REGS: Regs = Regs {
    eax: 0,
    ebx: 0,
    ecx: 0,
    edx: 0,
    esi: 0,
    edi: 0,
    ebp: 0,
    ds: 0,
    es: 0,
    eflags: 0,
};

unsafe extern "C" {
    fn hxboot_bios_int(vector: u32);
}

pub fn int(vector: u8, regs: &mut Regs) {
    unsafe {
        (&raw mut RM_REGS).write_volatile(*regs);
        hxboot_bios_int(vector as u32);
        *regs = (&raw const RM_REGS).read_volatile();
    }
}

pub fn segment(addr: usize) -> (u16, u16) {
    assert!(addr < 0x10_0000, "real mode buffer above 1 MiB");
    ((addr >> 4) as u16, (addr & 0xf) as u16)
}

global_asm!(
    r#"
.set CODE64, 0x08
.set DATA, 0x10
.set CODE32, 0x18
.set CODE16, 0x20
.set DATA16, 0x28
.set STACK_TOP, 0x80000
.set REAL_STACK, 0x7c00
.set EFER, 0xc0000080
.set R_EAX, 0
.set R_EBX, 4
.set R_ECX, 8
.set R_EDX, 12
.set R_ESI, 16
.set R_EDI, 20
.set R_EBP, 24
.set R_DS, 28
.set R_ES, 30
.set R_FLAGS, 32

.section .stage1, "awx"
.code16
.global hxboot_stage1
hxboot_stage1:
    jmp stage1_start
    nop
    .fill 0x5a - 3, 1, 0
stage1_start:
    cli
    xor %ax, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %ss
    mov $0x7c00, %sp
    ljmp $0, $1f
1:
    sti
    mov %dl, hxboot_boot_drive
    cmpb $0, hxboot_boot_shift
    jne 7f
    mov $0x41, %ah
    mov $0x55aa, %bx
    int $0x13
    jc 8f
    cmp $0xaa55, %bx
    jne 8f
7:
    mov $__stage2_sectors, %cx
    movw $0x07e0, stage1_dap + 6
    mov stage1_lba, %eax
    mov %eax, stage1_dap + 8
2:
    mov %cx, %ax
    cmp $64, %ax
    jbe 3f
    mov $64, %ax
3:
    push %cx
    push %ax
    mov hxboot_boot_shift, %cl
    shr %cl, %ax
    mov %ax, stage1_dap + 2
    mov $stage1_dap, %si
    mov $0x42, %ah
    mov hxboot_boot_drive, %dl
    int $0x13
    pop %ax
    pop %cx
    jc 8f
    sub %ax, %cx
    movzwl %ax, %edx
    push %cx
    mov hxboot_boot_shift, %cl
    shr %cl, %edx
    pop %cx
    addl %edx, stage1_dap + 8
    shl $5, %ax
    add %ax, stage1_dap + 6
    test %cx, %cx
    jnz 2b
    ljmp $0, $hxboot_stage2
8:
    mov $stage1_message, %si
    jmp hxboot_rm_fail

.global hxboot_rm_fail
hxboot_rm_fail:
    lodsb
    test %al, %al
    jz 9f
    mov $0x0e, %ah
    mov $7, %bx
    int $0x10
    jmp hxboot_rm_fail
9:
    cli
    hlt
    jmp 9b

.balign 4
stage1_dap:
    .byte 16, 0
    .word 0
    .word 0, 0
    .quad 0
.global hxboot_boot_drive
hxboot_boot_drive:
    .byte 0
stage1_message:
    .asciz "hxboot: cannot read the boot disk"
.org 432
stage1_lba:
    .long 1
.global hxboot_boot_shift
hxboot_boot_shift:
    .byte 0

.section .entry16, "awx"
.code16
.global hxboot_stage2
hxboot_stage2:
    cli
    in $0x92, %al
    test $2, %al
    jnz 1f
    or $2, %al
    and $0xfe, %al
    out %al, $0x92
1:
    mov $0x2401, %ax
    int $0x15
    cli
    mov $0x80000000, %eax
    cpuid
    cmp $0x80000001, %eax
    jb 8f
    mov $0x80000001, %eax
    cpuid
    bt $29, %edx
    jnc 8f
    movl $hxboot_enter, rm_target
    jmp rm_to_long
8:
    mov $no_long_mode, %si
    jmp hxboot_rm_fail

rm_to_long:
    cli
    lgdtl hxboot_gdtr
    mov %cr0, %eax
    or $1, %eax
    mov %eax, %cr0
    ljmpl $CODE32, $1f
.code32
1:
    mov $DATA, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %fs
    mov %ax, %gs
    mov %ax, %ss
    mov %cr4, %eax
    or $0x20, %eax
    mov %eax, %cr4
    mov $hxboot_pml4, %eax
    mov %eax, %cr3
    mov $EFER, %ecx
    rdmsr
    or $0x100, %eax
    wrmsr
    mov %cr0, %eax
    or $0x80000001, %eax
    mov %eax, %cr0
    ljmp $CODE64, $2f
.code64
2:
    mov rm_target, %eax
    jmp *%rax

hxboot_enter:
    mov $STACK_TOP, %esp
    mov $__bss_start, %edi
    mov $__bss_end, %ecx
    sub %edi, %ecx
    xor %eax, %eax
    cld
    rep stosb
    movzbl hxboot_boot_drive, %edi
    call hxboot_bios_main
3:
    hlt
    jmp 3b

.global hxboot_bios_int
hxboot_bios_int:
    push %rbx
    push %rbp
    push %r12
    push %r13
    push %r14
    push %r15
    mov %rsp, hxboot_saved_rsp
    mov %dil, rm_int + 1
    movl $4f, rm_target
    pushq $CODE32
    pushq $1f
    lretq
.code32
1:
    mov %cr0, %eax
    and $0x7fffffff, %eax
    mov %eax, %cr0
    mov $EFER, %ecx
    rdmsr
    and $0xfffffeff, %eax
    wrmsr
    ljmp $CODE16, $2f
.code16
2:
    mov $DATA16, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %fs
    mov %ax, %gs
    mov %ax, %ss
    mov %cr0, %eax
    and $0xfffffffe, %eax
    mov %eax, %cr0
    ljmp $0, $3f
3:
    xor %ax, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %fs
    mov %ax, %gs
    mov %ax, %ss
    mov $REAL_STACK, %sp
    lidt rm_idtr
    mov hxboot_rm_regs + R_ES, %es
    mov hxboot_rm_regs + R_EAX, %eax
    mov hxboot_rm_regs + R_EBX, %ebx
    mov hxboot_rm_regs + R_ECX, %ecx
    mov hxboot_rm_regs + R_EDX, %edx
    mov hxboot_rm_regs + R_ESI, %esi
    mov hxboot_rm_regs + R_EDI, %edi
    mov hxboot_rm_regs + R_EBP, %ebp
    mov hxboot_rm_regs + R_DS, %ds
    sti
rm_int:
    int $0
    cli
    mov %eax, %cs:hxboot_rm_regs + R_EAX
    mov %ebx, %cs:hxboot_rm_regs + R_EBX
    mov %ecx, %cs:hxboot_rm_regs + R_ECX
    mov %edx, %cs:hxboot_rm_regs + R_EDX
    mov %esi, %cs:hxboot_rm_regs + R_ESI
    mov %edi, %cs:hxboot_rm_regs + R_EDI
    mov %ebp, %cs:hxboot_rm_regs + R_EBP
    mov %ds, %cs:hxboot_rm_regs + R_DS
    mov %es, %cs:hxboot_rm_regs + R_ES
    pushfl
    popl %cs:hxboot_rm_regs + R_FLAGS
    xor %ax, %ax
    mov %ax, %ds
    jmp rm_to_long
.code64
4:
    mov hxboot_saved_rsp, %rsp
    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %rbp
    pop %rbx
    ret

.global hxboot_bios_chain
hxboot_bios_chain:
    cli
    mov %edi, chain_drive
    mov %esi, chain_si
    pushq $CODE32
    pushq $1f
    lretq
.code32
1:
    mov %cr0, %eax
    and $0x7fffffff, %eax
    mov %eax, %cr0
    mov $EFER, %ecx
    rdmsr
    and $0xfffffeff, %eax
    wrmsr
    ljmp $CODE16, $2f
.code16
2:
    mov $DATA16, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %fs
    mov %ax, %gs
    mov %ax, %ss
    mov %cr0, %eax
    and $0xfffffffe, %eax
    mov %eax, %cr0
    ljmp $0, $3f
3:
    xor %ax, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %fs
    mov %ax, %gs
    mov %ax, %ss
    mov $REAL_STACK, %sp
    lidt rm_idtr
    mov chain_drive, %dl
    mov chain_si, %si
    xor %eax, %eax
    xor %ebx, %ebx
    xor %ecx, %ecx
    xor %edi, %edi
    xor %ebp, %ebp
    and $0xff, %edx
    and $0xffff, %esi
    sti
    ljmp $0, $0x7c00
.code64

.balign 8
chain_drive:
    .long 0
chain_si:
    .long 0
hxboot_saved_rsp:
    .quad 0
rm_target:
    .long 0
hxboot_gdt:
    .quad 0
    .quad 0x00af9a000000ffff
    .quad 0x00cf92000000ffff
    .quad 0x00cf9a000000ffff
    .quad 0x00009a000000ffff
    .quad 0x000092000000ffff
hxboot_gdtr:
    .word 6 * 8 - 1
    .long hxboot_gdt
rm_idtr:
    .word 0x3ff
    .long 0
no_long_mode:
    .asciz "hxboot: this CPU has no 64-bit long mode"

.section .data.hxboot_paging, "aw"
.balign 4096
hxboot_pml4:
    .quad hxboot_pdpt + 3
    .fill 511, 8, 0
hxboot_pdpt:
    .quad hxboot_pd + 0x0003
    .quad hxboot_pd + 0x1003
    .quad hxboot_pd + 0x2003
    .quad hxboot_pd + 0x3003
    .fill 508, 8, 0
hxboot_pd:
.set page, 0
.rept 2048
    .quad (page << 21) | 0x83
.set page, page + 1
.endr
"#,
    options(att_syntax)
);
