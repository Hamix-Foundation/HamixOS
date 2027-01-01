use core::fmt::{Result, Write};
use core::mem::{offset_of, size_of};

use crate::bootinfo::*;
use crate::message::*;
use crate::object::*;
use crate::syscall::*;
use crate::trace::*;
use crate::{Error, Label, ObjectType, Rights, Syscall};

macro_rules! consts {
    ($out:expr, $kind:literal, $($name:ident),+ $(,)?) => {
        $(writeln!($out, "{} {} {}", $kind, stringify!($name), $name as usize)?;)+
    };
}

macro_rules! layout {
    ($out:expr, $ty:ty, $($field:ident),+ $(,)?) => {
        writeln!($out, "layout {} size {} align {}", stringify!($ty), size_of::<$ty>(), core::mem::align_of::<$ty>())?;
        fields!($out, $ty, $($field),+);
    };
}

macro_rules! extensible {
    ($out:expr, $ty:ty, $($field:ident),+ $(,)?) => {
        writeln!($out, "layout {} extensible align {}", stringify!($ty), core::mem::align_of::<$ty>())?;
        fields!($out, $ty, $($field),+);
    };
}

macro_rules! fields {
    ($out:expr, $ty:ty, $($field:ident),+) => {
        $(writeln!($out, "field {}.{} {} size {}", stringify!($ty), stringify!($field), offset_of!($ty, $field), size_of_field(|v: &$ty| &v.$field))?;)+
    };
}

const fn size_of_field<T, F>(_: fn(&T) -> &F) -> usize {
    size_of::<F>()
}

pub fn body(out: &mut impl Write) -> Result {
    for w in 0..4096 {
        if let Some(s) = Syscall::from_word(w) {
            writeln!(out, "syscall {w} {s:?}{}", if s.is_debug() { " debug" } else { "" })?;
        }
    }
    for w in 0..4096 {
        if let Some(l) = Label::from_word(w) {
            writeln!(out, "label {w} {l:?}")?;
        }
    }
    for w in 0..64 {
        let e = Error::from_word(w);
        if e as usize == w {
            writeln!(out, "error {w} {e:?}")?;
        }
    }
    for w in 0..64 {
        if let Some(t) = ObjectType::from_word(w) {
            match t.fixed_size_bits() {
                Some(b) => writeln!(out, "object {w} {t:?} bits {b}")?,
                None => writeln!(out, "object {w} {t:?} variable")?,
            }
        }
    }
    for w in 0..=CapKind::Other as usize {
        writeln!(out, "capability {w} {:?}", CapKind::from_word(w))?;
    }
    for v in 0..=255u8 {
        if let Some(k) = Kind::from_u8(v) {
            writeln!(out, "trace {v} {k:?}")?;
        }
    }
    consts!(
        out,
        "slot",
        SLOT_NULL,
        SLOT_TCB,
        SLOT_CNODE,
        SLOT_VSPACE,
        SLOT_IRQ_CONTROL,
        SLOT_ASID_CONTROL,
        SLOT_ASID_POOL,
        SLOT_IPC_BUFFER,
        SLOT_BOOTINFO_FRAME,
        SLOT_SCHED_CONTEXT,
        SLOT_IO_PORT_CONTROL,
        SLOT_DOMAIN_SET,
        SLOT_IO_SPACE_CONTROL,
        SLOT_FIRST_FREE_FIXED,
    );
    consts!(
        out,
        "const",
        MAX_UNTYPEDS,
        MAX_CPUS,
        BOOTINFO_MAGIC,
        MSG_MAX_LENGTH,
        MSG_MAX_EXTRA_CAPS,
        MSG_MAX_RECEIVE_SLOTS,
        DEBUG_STRING_BYTES,
        DEBUG_STRING_UNLOGGED,
        RECEIVE_DEPTH_BITS,
        IPC_BUFFER_BITS,
        PAGE_BITS,
        LARGE_PAGE_BITS,
        HUGE_PAGE_BITS,
        MIN_BUDGET_US,
        MAX_REFILLS,
        CLUSTER_CPUS,
        MAX_DOMAINS,
        MAX_DOMAIN_ENTRIES,
        SLOT_BITS,
        MIN_UNTYPED_BITS,
        MAX_UNTYPED_BITS,
        REG_CPTR,
        REG_INFO,
        REG_MR0,
        REG_REPLY,
        REG_DEBUG_CONTROL,
        REG_SYSNO,
        MSG_REGS_IN_CPU,
        LOG_BYTES_OFFSET,
        EVENTS_OFFSET,
        EVENTS_PER_READ,
        ALL,
        ALL_CPUS,
        COUNTERS,
        COUNTER_SYSCALLS,
        COUNTER_FASTPATH,
        COUNTER_SWITCHES,
        COUNTER_INTERRUPTS,
        COUNTER_FAULTS,
        COUNTER_IDLE,
        COUNTER_IDLE_TIME,
        COUNTER_PREEMPTIONS,
        COUNTER_FPU_TRAPS,
        COUNTER_FPU_EAGER,
        IO_PAGE_BITS,
        IO_SPACE_BITS,
        IO_LEVELS,
        IOVA_BITS,
        MAX_IO_DEVICES,
        VCPU_BITS,
        GUEST_SPACE_BITS,
        GUEST_ADDRESS_BITS,
        TIMER_BITS,
        MIN_TIMER_PERIOD_US,
    );
    {
        use crate::object::fault::*;
        consts!(
            out,
            "fault",
            VM_FAULT,
            UNKNOWN_SYSCALL,
            USER_EXCEPTION,
            CAP_FAULT,
            TIMEOUT
        );
    }
    {
        use crate::object::vcpu::*;
        consts!(
            out,
            "vcpu",
            REG_PC,
            REG_FLAGS,
            REGS,
            EXIT_HYPERCALL,
            EXIT_GUEST_FAULT,
            EXIT_INTERRUPT,
            EXIT_UNHANDLED,
            FAULT_READ,
            FAULT_WRITE,
            FAULT_EXEC,
            MAP_EXEC,
            MAP_DEVICE
        );
    }
    {
        use crate::object::redirect::*;
        consts!(out, "redirect", RESUME, SP_BELOW, STACK_ALIGN, INTERRUPTED, FAULT);
    }
    {
        use crate::object::io::*;
        consts!(
            out,
            "io",
            FAULT_READ,
            FAULT_WRITE,
            FAULT_TRANSLATION,
            FAULT_PERMISSION,
            FAULT_BLOCKED
        );
    }
    {
        use crate::object::vm::*;
        consts!(out, "vm", ATTR_EXECUTE, ATTR_UNCACHED, ATTR_WRITE_COMBINE);
    }
    for (name, r) in [
        ("READ", Rights::READ),
        ("WRITE", Rights::WRITE),
        ("GRANT", Rights::GRANT),
        ("GRANT_REPLY", Rights::GRANT_REPLY),
    ] {
        writeln!(out, "rights {name} {}", r.0)?;
    }
    writeln!(
        out,
        "messageinfo length {} extra_caps {} unwrapped {} label_shift {}",
        MessageInfo::LENGTH_BITS,
        MessageInfo::EXTRA_CAPS_BITS,
        MessageInfo::UNWRAPPED_BITS,
        MessageInfo::LABEL_SHIFT
    )?;
    extensible!(
        out,
        BootInfo,
        magic,
        abi_version,
        node_id,
        num_nodes,
        ipc_buffer,
        cnode_bits,
        max_priority,
        acpi_rsdp,
        fdt,
        fdt_size,
        user_top,
        domains,
        empty,
        user_image_frames,
        user_image_paging,
        untyped,
        sched_control,
        untyped_list,
        vector_bytes,
        clusters,
        cpu_cluster,
        counter_frequency,
        extra,
        extra_size,
        platform_control,
        debug_control,
    );
    {
        use crate::bootinfo::extra::*;
        consts!(
            out,
            "extra",
            CMDLINE,
            ENTROPY,
            FRAMEBUFFER,
            INITRD,
            INITRD_MEMORY,
            WALL_CLOCK,
            CPU_FEATURES,
            ENTROPY_BYTES,
            INITRD_BYTES,
            INITRD_MEMORY_BYTES,
            WALL_CLOCK_BYTES,
            CPU_FEATURES_BYTES,
            RECORD_ALIGN,
            HEADER_SIZE
        );
        {
            use crate::bootinfo::extra::cpu::*;
            consts!(
                out,
                "cpu",
                ARM_CRC32,
                ARM_RANDOM,
                ARM_AES,
                ARM_PMULL,
                ARM_SHA1,
                ARM_SHA2,
                ARM_SHA512,
                ARM_SHA3,
                ARM_ATOMICS
            );
        }
        {
            use crate::bootinfo::extra::pixel::*;
            consts!(out, "pixel", RGBX8888, BGRX8888);
        }
        layout!(out, Header, kind, len);
        layout!(out, Framebuffer, base, size, width, height, stride, format);
        layout!(out, Initrd, vaddr, size, frames_start, frames_end, frame_bits);
        layout!(out, InitrdMemory, paddr, size, untyped_start, untyped_end, cluster);
        layout!(out, WallClock, unix_ns, counter);
    }
    layout!(out, SlotRegion, start, end);
    layout!(out, UntypedDesc, paddr, size_bits, is_device, cluster);
    layout!(
        out,
        IpcBuffer,
        tag,
        msg,
        user_data,
        caps_or_badges,
        receive_cnode,
        receive_index,
        receive_depth,
    );
    layout!(out, Event, time, kind, cpu, thread, arg);
    Ok(())
}
