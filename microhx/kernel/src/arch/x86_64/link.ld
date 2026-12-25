OUTPUT_FORMAT(elf64-x86-64)
OUTPUT_ARCH(i386:x86-64)

KERNEL_VBASE = 0xffffffff80000000;
KERNEL_PBASE = 0x200000;

ENTRY(_start32_phys)

PHDRS
{
    text   PT_LOAD FLAGS(5);
    rodata PT_LOAD FLAGS(4);
    data   PT_LOAD FLAGS(6);
    note   PT_NOTE FLAGS(4);
}

SECTIONS
{
    . = KERNEL_VBASE + KERNEL_PBASE;
    __kernel_start = .;

    .text : AT(ADDR(.text) - KERNEL_VBASE)
    {
        KEEP(*(.multiboot2))
        *(.text.boot)
        *(.text .text.*)
        . = ALIGN(4096);
        __entry_text_start = .;
        *(.entry.text)
        . = ALIGN(4096);
        __entry_text_end = .;
    } :text

    . = ALIGN(4096);
    __rodata_start = .;
    .rodata : AT(ADDR(.rodata) - KERNEL_VBASE)
    {
        *(.rodata .rodata.*)
    } :rodata

    .rel.dyn : AT(ADDR(.rel.dyn) - KERNEL_VBASE)
    {
        __rel_start = .;
        *(.rel.dyn)
        __rel_end = .;
    } :rodata

    .dynsym : AT(ADDR(.dynsym) - KERNEL_VBASE) { *(.dynsym) } :rodata
    .gnu.hash : AT(ADDR(.gnu.hash) - KERNEL_VBASE) { *(.gnu.hash) } :rodata
    .hash : AT(ADDR(.hash) - KERNEL_VBASE) { *(.hash) } :rodata
    .dynstr : AT(ADDR(.dynstr) - KERNEL_VBASE) { *(.dynstr) } :rodata

    .note.Xen : AT(ADDR(.note.Xen) - KERNEL_VBASE)
    {
        KEEP(*(.note.Xen))
    } :rodata :note

    .note.MicroHX : AT(ADDR(.note.MicroHX) - KERNEL_VBASE)
    {
        KEEP(*(.note.MicroHX))
    } :rodata :note

    . = ALIGN(4096);
    __data_start = .;
    .data : AT(ADDR(.data) - KERNEL_VBASE)
    {
        __entry_data_start = .;
        *(.entry.data)
        . = ALIGN(4096);
        __entry_data_end = .;
        *(.data .data.*)
        . = ALIGN(8);
        __start___sancov_bools = .;
        KEEP(*(__sancov_bools))
        __stop___sancov_bools = .;
        *(.got .got.*)
    } :data

    .dynamic : AT(ADDR(.dynamic) - KERNEL_VBASE) { *(.dynamic) } :data

    .bss (NOLOAD) : AT(ADDR(.bss) - KERNEL_VBASE)
    {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    } :data

    . = ALIGN(4096);
    __kernel_end = .;

    __bss_end_pa = ABSOLUTE(__bss_end - KERNEL_VBASE);
    __bss_start_pa = ABSOLUTE(__bss_start - KERNEL_VBASE);
    _start32_pa = ABSOLUTE(_start32 - KERNEL_VBASE);
    _start64_pa = ABSOLUTE(_start64 - KERNEL_VBASE);
    boot_gdt_pa = ABSOLUTE(boot_gdt - KERNEL_VBASE);
    boot_gdtr_pa = ABSOLUTE(boot_gdtr - KERNEL_VBASE);
    boot_gdtr64_pa = ABSOLUTE(boot_gdtr64 - KERNEL_VBASE);
    boot_pd_pa = ABSOLUTE(boot_pd - KERNEL_VBASE);
    boot_pd_kern_pa = ABSOLUTE(boot_pd_kern - KERNEL_VBASE);
    boot_pdpt_high_pa = ABSOLUTE(boot_pdpt_high - KERNEL_VBASE);
    boot_pdpt_low_pa = ABSOLUTE(boot_pdpt_low - KERNEL_VBASE);
    boot_pml4_pa = ABSOLUTE(boot_pml4 - KERNEL_VBASE);
    boot_pml5_pa = ABSOLUTE(boot_pml5 - KERNEL_VBASE);
    start64_compat_pa = ABSOLUTE(start64_compat - KERNEL_VBASE);
    start64_low_pa = ABSOLUTE(start64_low - KERNEL_VBASE);
    _start32_phys = _start32_pa;

    /DISCARD/ :
    {
        *(.eh_frame .eh_frame_hdr .comment .note.GNU-stack .note.gnu.*)
        *(.init_array .init_array.* __sancov_pcs)
    }
}
