use alloc::string::String;

use microhx_boot::fdt::Fdt;

#[cfg(target_arch = "aarch64")]
const ARM_CORES: [(&str, &str); 12] = [
    ("arm,cortex-a53", "ARM Cortex-A53"),
    ("arm,cortex-a55", "ARM Cortex-A55"),
    ("arm,cortex-a57", "ARM Cortex-A57"),
    ("arm,cortex-a72", "ARM Cortex-A72"),
    ("arm,cortex-a73", "ARM Cortex-A73"),
    ("arm,cortex-a76", "ARM Cortex-A76"),
    ("arm,cortex-a78", "ARM Cortex-A78"),
    ("arm,cortex-a710", "ARM Cortex-A710"),
    ("arm,neoverse-n1", "ARM Neoverse N1"),
    ("arm,neoverse-n2", "ARM Neoverse N2"),
    ("arm,neoverse-v1", "ARM Neoverse V1"),
    ("arm,max", "ARMv8 (QEMU max)"),
];
#[cfg(target_arch = "aarch64")]
const ARM_CHIPS: [(&str, &str); 2] = [
    ("allwinner,sun50i-h616", "Allwinner H616"),
    ("allwinner,sun50i-h618", "Allwinner H618"),
];
#[cfg(target_arch = "riscv64")]
const RISCV_BASE: &str = "rv64";
#[cfg(target_arch = "riscv64")]
const ISA_LETTERS: usize = 12;

#[cfg(target_arch = "x86_64")]
fn brand_string() -> Option<String> {
    use core::arch::x86_64::__cpuid;
    const BRAND_FIRST: u32 = 0x8000_0002;
    const BRAND_LAST: u32 = 0x8000_0004;
    if __cpuid(0x8000_0000).eax < BRAND_LAST {
        return None;
    }
    let mut bytes = alloc::vec::Vec::with_capacity(48);
    for leaf in BRAND_FIRST..=BRAND_LAST {
        let r = __cpuid(leaf);
        for word in [r.eax, r.ebx, r.ecx, r.edx] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    let text: String = bytes
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                ' '
            }
        })
        .collect();
    let words: alloc::vec::Vec<&str> = text.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

#[cfg(target_arch = "x86_64")]
fn vendor_string() -> String {
    let r = core::arch::x86_64::__cpuid(0);
    let mut bytes = [0u8; 12];
    bytes[..4].copy_from_slice(&r.ebx.to_le_bytes());
    bytes[4..8].copy_from_slice(&r.edx.to_le_bytes());
    bytes[8..].copy_from_slice(&r.ecx.to_le_bytes());
    bytes
        .iter()
        .filter(|b| b.is_ascii_graphic())
        .map(|&b| b as char)
        .collect()
}

#[cfg(not(target_arch = "x86_64"))]
fn first_cpu<'a>(tree: &Fdt<'a>) -> Option<microhx_boot::fdt::Node<'a>> {
    tree.find(|node, path| node.name.starts_with("cpu@") && path.contains(&"cpus"))
}

#[cfg(target_arch = "aarch64")]
fn arm_chip(tree: &Fdt) -> Option<&'static str> {
    let compatible = tree.find_path("/")?.prop("compatible")?;
    let known = ARM_CHIPS.iter().find(|(c, _)| compatible.strings().any(|s| s == *c));
    known.map(|(_, name)| *name)
}

#[cfg(target_arch = "aarch64")]
fn arm_core(tree: &Fdt) -> Option<String> {
    let cpu = first_cpu(tree)?;
    let compatible = cpu.prop("compatible")?;
    let first = compatible.strings().next()?;
    Some(
        match ARM_CORES.iter().find(|(c, _)| compatible.strings().any(|s| s == *c)) {
            Some((_, name)) => String::from(*name),
            None => alloc::format!("ARMv8 ({first})"),
        },
    )
}

#[cfg(target_arch = "aarch64")]
fn arm_model(tree: &Fdt) -> Option<String> {
    let core = arm_core(tree)?;
    Some(match arm_chip(tree) {
        Some(chip) => alloc::format!("{chip} ({core})"),
        None => core,
    })
}

#[cfg(target_arch = "riscv64")]
fn riscv_model(tree: &Fdt) -> Option<String> {
    let cpu = first_cpu(tree)?;
    let isa = cpu.prop("riscv,isa").map(|p| p.str())?;
    let letters: String = isa
        .strip_prefix(RISCV_BASE)?
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() && *c != '_')
        .take(ISA_LETTERS)
        .collect();
    let vendor = cpu
        .prop("compatible")
        .and_then(|c| c.strings().find(|s| *s != "riscv"))
        .map(|s| alloc::format!(" ({s})"))
        .unwrap_or_default();
    Some(alloc::format!("RISC-V RV64{}{vendor}", letters.to_ascii_uppercase()))
}

pub fn model(tree: Option<&Fdt>) -> String {
    #[cfg(target_arch = "x86_64")]
    {
        let _ = tree;
        brand_string().unwrap_or_else(|| alloc::format!("{} x86-64", vendor_string()))
    }
    #[cfg(target_arch = "aarch64")]
    {
        tree.and_then(arm_model).unwrap_or_else(|| String::from("ARMv8"))
    }
    #[cfg(target_arch = "riscv64")]
    {
        tree.and_then(riscv_model)
            .unwrap_or_else(|| String::from("RISC-V RV64"))
    }
}
