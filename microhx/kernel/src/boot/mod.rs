pub mod acpi;
pub mod fdt;
pub mod handoff;
pub mod regions;

pub use regions::{Region, RegionSet};

pub struct BootParams {
    pub ram: RegionSet,
    pub reserved: RegionSet,
    pub initrd: Option<Region>,
    pub cmdline: &'static str,
    pub fdt: Option<usize>,
    pub acpi_rsdp: Option<usize>,
    pub boot_cpu: usize,
    pub cpu_ids: [usize; crate::smp::MAX_CPUS * 4],
    pub cpu_count: usize,
    pub protocol: &'static str,
    pub loader: &'static str,
    pub framebuffer: Option<microhx_boot::Framebuffer>,
    pub seed: Option<[u64; 4]>,
    pub wall_clock: Option<microhx_boot::WallClock>,
}

impl BootParams {
    pub const fn empty(protocol: &'static str) -> Self {
        Self {
            ram: RegionSet::new(),
            reserved: RegionSet::new(),
            initrd: None,
            cmdline: "",
            fdt: None,
            acpi_rsdp: None,
            boot_cpu: 0,
            cpu_ids: [0; crate::smp::MAX_CPUS * 4],
            cpu_count: 0,
            protocol,
            loader: "",
            framebuffer: None,
            seed: None,
            wall_clock: None,
        }
    }
}

impl BootParams {
    pub fn add_cpu(&mut self, hw: usize) {
        if self.cpu_count < self.cpu_ids.len() && !self.cpus().contains(&hw) {
            self.cpu_ids[self.cpu_count] = hw;
            self.cpu_count += 1;
        }
    }

    pub fn cpus(&self) -> &[usize] {
        &self.cpu_ids[..self.cpu_count]
    }

    pub fn rebase(&mut self, old: usize, new: usize, span: usize) {
        let moved = |s: &'static str| -> &'static str {
            let p = s.as_ptr() as usize;
            if s.is_empty() || p < old || p - old >= span {
                return s;
            }
            let bytes = unsafe { core::slice::from_raw_parts((p - old + new) as *const u8, s.len()) };
            unsafe { core::str::from_utf8_unchecked(bytes) }
        };
        self.cmdline = moved(self.cmdline);
        self.protocol = moved(self.protocol);
        self.loader = moved(self.loader);
    }
}

pub fn cstr_at(ptr: *const u8, max: usize) -> &'static str {
    let mut len = 0;
    while len < max && unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let bytes = unsafe { core::slice::from_raw_parts(ptr, len) };
    core::str::from_utf8(bytes).unwrap_or("")
}

pub fn early_params(arg: usize, protocol: &'static str) -> BootParams {
    const GIB: usize = 1 << 30;
    if handoff::is_block(arg) {
        let base = arg & !(GIB - 1);
        return handoff::parse(arg, Region::new(base, base + GIB));
    }
    let tree = unsafe { fdt::Fdt::from_ptr(crate::mem::phys_to_virt(arg) as *const u8) }.expect("no device tree");
    let mut params = BootParams::empty(protocol);
    fdt::parse_into(&tree, &mut params);
    params.fdt = Some(arg);
    params.reserved.add_or_merge(Region::new(arg, arg + tree.total_size()));
    params
}
