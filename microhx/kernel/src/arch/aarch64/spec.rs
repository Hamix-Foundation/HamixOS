use core::arch::asm;

use crate::sync::Global;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Auto,
    On,
    Off,
}

struct Policy {
    mode: Mode,
    csv2: bool,
    bp_call: usize,
}

static POLICY: Global<Policy> = Global::new(Policy {
    mode: Mode::Auto,
    csv2: true,
    bp_call: 0,
});

const BHB_LOOPS: &[(usize, usize)] = &[
    (0xd07, 8),
    (0xd08, 8),
    (0xd0b, 24),
    (0xd0c, 24),
    (0xd0d, 24),
    (0xd0e, 24),
    (0xd40, 32),
    (0xd41, 32),
    (0xd42, 32),
    (0xd44, 32),
    (0xd47, 32),
    (0xd48, 32),
    (0xd49, 32),
    (0xd4b, 32),
];

fn pfr0() -> usize {
    let v: usize;
    unsafe { asm!("mrs {}, id_aa64pfr0_el1", out(reg) v, options(nostack, nomem)) };
    v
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
    let p = POLICY.get();
    p.mode = mode;
    p.csv2 = (pfr0() >> 56) & 0xf != 0;
    if mode != Mode::Off && !p.csv2 {
        p.bp_call = super::smp::smccc_workaround_1().unwrap_or(0);
    }
}

fn bhb_loops() -> usize {
    let (midr, mmfr1): (usize, usize);
    unsafe {
        asm!("mrs {}, midr_el1", out(reg) midr, options(nostack, nomem));
        asm!("mrs {}, id_aa64mmfr1_el1", out(reg) mmfr1, options(nostack, nomem));
    }
    if POLICY.get().mode == Mode::Off || (mmfr1 >> 60) & 0xf != 0 || (midr >> 24) & 0xff != 0x41 {
        return 0;
    }
    let part = (midr >> 4) & 0xfff;
    BHB_LOOPS.iter().find(|e| e.0 == part).map_or(0, |e| e.1)
}

pub fn init_local() -> (usize, usize) {
    (bhb_loops(), POLICY.get().bp_call)
}

pub fn report(bhb: usize) {
    let p = POLICY.get();
    if p.mode == Mode::Off {
        crate::kprintln!("spectre: mitigations off");
        return;
    }
    let bp = match (p.csv2, p.bp_call) {
        (true, _) => "csv2",
        (false, 1) => "branch predictor flush via hvc",
        (false, 2) => "branch predictor flush via smc",
        _ => "branch predictor vulnerable, no firmware workaround",
    };
    crate::kprintln!(
        "spectre: {}, {bp}, bhb loop {bhb} on boot cpu",
        if p.mode == Mode::On { "on" } else { "auto" }
    );
}
