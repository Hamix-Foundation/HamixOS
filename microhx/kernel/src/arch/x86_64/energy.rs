use super::cpu::{cpuid, rdmsr};
use crate::arch::Energy;

const VENDOR_INTEL: [u32; 3] = [0x756e_6547, 0x4965_6e69, 0x6c65_746e];
const INTEL_UNITS: u32 = 0x606;
const INTEL_PACKAGE: u32 = 0x611;
const AMD_UNITS: u32 = 0xc001_0299;
const AMD_PACKAGE: u32 = 0xc001_029b;
const AMD_POWER_LEAF: u32 = 0x8000_0007;
const AMD_HAS_ENERGY: u32 = 1 << 14;
const HIGHEST_EXTENDED_LEAF: u32 = 0x8000_0000;
const FAMILY_WITH_ENERGY: u32 = 6;
const HAS_AVX: u32 = 1 << 28;
const IS_VIRTUAL: u32 = 1 << 31;

struct Registers {
    units: u32,
    package: u32,
}

fn registers() -> Option<Registers> {
    let (vendor, features) = (cpuid(0, 0), cpuid(1, 0));
    if features.ecx & IS_VIRTUAL != 0 {
        return None;
    }
    if [vendor.ebx, vendor.edx, vendor.ecx] == VENDOR_INTEL {
        let is_known = features.eax >> 8 & 0xf == FAMILY_WITH_ENERGY && features.ecx & HAS_AVX != 0;
        return is_known.then_some(Registers {
            units: INTEL_UNITS,
            package: INTEL_PACKAGE,
        });
    }
    let has_leaf = cpuid(HIGHEST_EXTENDED_LEAF, 0).eax >= AMD_POWER_LEAF;
    (has_leaf && cpuid(AMD_POWER_LEAF, 0).edx & AMD_HAS_ENERGY != 0).then_some(Registers {
        units: AMD_UNITS,
        package: AMD_PACKAGE,
    })
}

pub fn energy() -> Option<Energy> {
    let registers = registers()?;
    let units_per_joule_bits = (rdmsr(registers.units) >> 8 & 0x1f) as u32;
    Some(Energy {
        counter: rdmsr(registers.package) as u32,
        units_per_joule_bits,
    })
}
