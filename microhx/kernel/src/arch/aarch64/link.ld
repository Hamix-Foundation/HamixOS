OUTPUT_FORMAT(elf64-littleaarch64)
OUTPUT_ARCH(aarch64)

KERNEL_VBASE = 0xffffffff80000000;

ENTRY(_head)

PHDRS
{
    text   PT_LOAD FLAGS(5);
    rodata PT_LOAD FLAGS(4);
    data   PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = KERNEL_VBASE;
    __kernel_start = .;

    .text :
    {
        KEEP(*(.text.head))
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
    .rodata :
    {
        *(.rodata .rodata.*)
    } :rodata

    .rel.dyn :
    {
        __rel_start = .;
        *(.rel.dyn)
        __rel_end = .;
    } :rodata

    .dynsym : { *(.dynsym) } :rodata
    .gnu.hash : { *(.gnu.hash) } :rodata
    .hash : { *(.hash) } :rodata
    .dynstr : { *(.dynstr) } :rodata

    . = ALIGN(4096);
    __data_start = .;
    .data :
    {
        *(.data .data.*)
        . = ALIGN(8);
        __start___sancov_bools = .;
        KEEP(*(__sancov_bools))
        __stop___sancov_bools = .;
        *(.got .got.*)
    } :data

    .dynamic : { *(.dynamic) } :data

    .bss (NOLOAD) :
    {
        . = ALIGN(16);
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    } :data

    . = ALIGN(4096);
    __kernel_end = .;
    __image_size = __kernel_end - __kernel_start;

    /DISCARD/ :
    {
        *(.eh_frame .eh_frame_hdr .comment .note.GNU-stack .note.gnu.*)
        *(.init_array .init_array.* __sancov_pcs)
    }
}
