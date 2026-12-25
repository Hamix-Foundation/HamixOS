ENTRY(hxboot_stage1)

SECTIONS
{
    . = 0x7c00;
    .stage1 : { KEEP(*(.stage1)) }
    . = 0x7e00;
    .entry16 : {
        KEEP(*(.entry16))
        *(.lowdata .lowdata.*)
    }
    __entry16_end = .;
    .text : { *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    .data : {
        *(.data .data.*)
        *(.got .got.*)
    }
    . = 0x7e00 + ALIGN(. - 0x7e00, 2048);
    __image_end = .;
    .bss (NOLOAD) : ALIGN(4096) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    }
    /DISCARD/ : {
        *(.eh_frame*)
        *(.note*)
        *(.comment*)
    }
}

__stage2_sectors = (__image_end - 0x7e00) / 512;

ASSERT(SIZEOF(.stage1) <= 440, "hxboot stage 1 is larger than the MBR boot code area")
ASSERT(__entry16_end <= 0x10000, "hxboot real mode code and data must stay in the first 64 KiB")
ASSERT(__image_end - 0x7e00 <= 2047 * 512, "hxboot stage 2 does not fit before the first partition")
ASSERT(__bss_end <= 0x70000, "hxboot does not fit below its stack")
