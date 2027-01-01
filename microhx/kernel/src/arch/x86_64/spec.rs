use core::arch::asm;

use super::cpu::{self, cpuid, rdmsr, wrmsr};
use crate::sync::Global;

const MSR_SPEC_CTRL: u32 = 0x48;
const MSR_PRED_CMD: u32 = 0x49;
const MSR_ARCH_CAPABILITIES: u32 = 0x10a;
const SPEC_IBRS: u64 = 1;
const SPEC_STIBP: u64 = 1 << 1;
const SPEC_SSBD: u64 = 1 << 2;
const CAP_IBRS_ALL: u64 = 1 << 1;
const CAP_MDS_NO: u64 = 1 << 5;
pub const MITIGATE_SPEC_CTRL: usize = 1;
pub const MITIGATE_VERW: usize = 2;
pub const MITIGATE_CLAC: usize = 4;
const CPUID_SMAP: u32 = 1 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy)]
struct Features {
    spec_ctrl: bool,
    ibpb: bool,
    stibp: bool,
    ssbd: bool,
    md_clear: bool,
    eibrs: bool,
    mds_no: bool,
}

struct Policy {
    mode: Mode,
    features: Features,
    flags: usize,
    kernel: u64,
    user: u64,
    ibpb: bool,
    rsb: bool,
}

static POLICY: Global<Policy> = Global::new(Policy {
    mode: Mode::Auto,
    features: Features {
        spec_ctrl: false,
        ibpb: false,
        stibp: false,
        ssbd: false,
        md_clear: false,
        eibrs: false,
        mds_no: false,
    },
    flags: 0,
    kernel: 0,
    user: 0,
    ibpb: false,
    rsb: false,
});

#[unsafe(export_name = "x86_64_verw_sel")]
#[unsafe(link_section = ".entry.data")]
static VERW_SEL: u16 = cpu::KERNEL_DS;

fn detect() -> Features {
    let f7 = cpuid(7, 0).edx;
    let amd = if cpuid(0x8000_0000, 0).eax >= 0x8000_0008 {
        cpuid(0x8000_0008, 0).ebx
    } else {
        0
    };
    let caps = if f7 & (1 << 29) != 0 {
        rdmsr(MSR_ARCH_CAPABILITIES)
    } else {
        0
    };
    Features {
        spec_ctrl: f7 & (1 << 26) != 0 || amd & (1 << 14) != 0,
        ibpb: f7 & (1 << 26) != 0 || amd & (1 << 12) != 0,
        stibp: f7 & (1 << 27) != 0 || amd & (1 << 15) != 0,
        ssbd: f7 & (1 << 31) != 0 || amd & (1 << 24) != 0,
        md_clear: f7 & (1 << 10) != 0,
        eibrs: caps & CAP_IBRS_ALL != 0,
        mds_no: caps & CAP_MDS_NO != 0,
    }
}

pub fn select(cmdline: &str) {
    let mode = match cmdline.split_whitespace().find_map(|a| a.strip_prefix("spectre=")) {
        Some("on") => Mode::On,
        Some("off") => Mode::Off,
        Some("auto") | None => Mode::Auto,
        Some(v) => {
            crate::kwarn!("cmdline: unknown spectre mode '{v}'");
            Mode::Auto
        }
    };
    let f = detect();
    let p = POLICY.get();
    p.mode = mode;
    p.features = f;
    if mode == Mode::Off {
        return;
    }
    let strict = mode == Mode::On;
    if f.spec_ctrl {
        let mut both = 0;
        if f.stibp && strict {
            both |= SPEC_STIBP;
        }
        if f.ssbd && strict {
            both |= SPEC_SSBD;
        }
        p.kernel = both | SPEC_IBRS;
        p.user = if f.eibrs { p.kernel } else { both };
        if p.kernel != p.user {
            p.flags |= MITIGATE_SPEC_CTRL;
        }
    }
    if f.md_clear && (strict || !f.mds_no) {
        p.flags |= MITIGATE_VERW;
    }
    p.ibpb = f.ibpb && strict;
    p.rsb = !f.eibrs || strict;
}

pub fn init_local() {
    let p = POLICY.get();
    let percpu = cpu::this();
    percpu.mitigate = p.flags;
    if cpuid(7, 0).ebx & CPUID_SMAP != 0 {
        percpu.mitigate |= MITIGATE_CLAC;
    }
    percpu.spec_kernel = p.kernel as usize;
    percpu.spec_user = p.user as usize;
    if p.features.spec_ctrl && p.mode != Mode::Off {
        wrmsr(MSR_SPEC_CTRL, p.kernel);
    }
}

pub fn address_space_switch() {
    let p = POLICY.get();
    if p.ibpb {
        wrmsr(MSR_PRED_CMD, 1);
    }
    if p.rsb {
        fill_rsb();
    }
}

fn fill_rsb() {
    unsafe {
        asm!(
            "mov {n:e}, 16",
            "2:",
            "call 4f",
            "3:",
            "pause",
            "lfence",
            "jmp 3b",
            "4:",
            "call 6f",
            "5:",
            "pause",
            "lfence",
            "jmp 5b",
            "6:",
            "dec {n:e}",
            "jnz 2b",
            "add rsp, 256",
            "lfence",
            n = out(reg) _,
        )
    }
}

pub fn report() {
    let p = POLICY.get();
    if p.mode == Mode::Off {
        crate::kprintln!("spectre: mitigations off");
        return;
    }
    let ibrs = if p.features.eibrs && p.features.spec_ctrl {
        "eibrs"
    } else if p.flags & MITIGATE_SPEC_CTRL != 0 {
        "ibrs on entry"
    } else {
        "no ibrs"
    };
    let on = |cond: bool, s: &'static str| if cond { s } else { "" };
    crate::kprintln!(
        "spectre: {}, {ibrs}{}{}{}{}{}",
        if p.mode == Mode::On { "on" } else { "auto" },
        on(p.kernel & SPEC_STIBP != 0, ", stibp"),
        on(p.kernel & SPEC_SSBD != 0, ", ssbd"),
        on(p.flags & MITIGATE_VERW != 0, ", verw on exit"),
        on(p.ibpb, ", ibpb on switch"),
        on(p.rsb, ", rsb fill on switch")
    );
}
