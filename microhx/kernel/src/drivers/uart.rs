use super::ns16550::Ns16550;
use super::pl011::Pl011;
#[cfg(feature = "orangepi-zero2w")]
use super::usb_serial::UsbSerial;

#[derive(Clone, Copy, Debug)]
pub struct Device {
    pub kind: usize,
    pub address: usize,
    pub shift: u8,
    pub wide: bool,
}

#[derive(Clone, Copy)]
pub enum Uart {
    None,
    Ns16550(Ns16550, bool),
    Pl011(Pl011),
    #[cfg(feature = "orangepi-zero2w")]
    Usb(UsbSerial),
    #[cfg(target_arch = "riscv64")]
    Sbi,
}

impl Uart {
    pub fn init(&self) {
        match self {
            Self::None => {}
            Self::Ns16550(u, program_baud) => u.init(*program_baud),
            Self::Pl011(u) => u.init(),
            #[cfg(feature = "orangepi-zero2w")]
            Self::Usb(_) => {}
            #[cfg(target_arch = "riscv64")]
            Self::Sbi => {}
        }
    }

    pub fn putc(&self, c: u8) {
        match self {
            Self::None => {}
            Self::Ns16550(u, _) => u.putc(c),
            Self::Pl011(u) => u.putc(c),
            #[cfg(feature = "orangepi-zero2w")]
            Self::Usb(u) => u.putc(c),
            #[cfg(target_arch = "riscv64")]
            Self::Sbi => crate::arch::sbi::console_putchar(c),
        }
    }

    pub fn device(&self) -> Option<Device> {
        use super::ns16550::Bus;
        use microhx_abi::object::console;
        let mmio = |va: usize| crate::mem::kspace::device_pa(va);
        match *self {
            Self::Ns16550(u, _) => match u.bus() {
                #[cfg(target_arch = "x86_64")]
                Bus::Port(port) => Some(Device {
                    kind: console::NS16550_PORT,
                    address: port as usize,
                    shift: 0,
                    wide: false,
                }),
                Bus::Mmio { base, shift, wide } => Some(Device {
                    kind: console::NS16550_MMIO,
                    address: mmio(base.0)?,
                    shift,
                    wide,
                }),
            },
            Self::Pl011(u) => Some(Device {
                kind: console::PL011,
                address: mmio(u.base())?,
                shift: 0,
                wide: true,
            }),
            _ => None,
        }
    }

    pub fn is_connected(&self) -> bool {
        match self {
            Self::Ns16550(u, _) => u.is_connected(),
            Self::Pl011(_) => true,
            #[cfg(feature = "orangepi-zero2w")]
            Self::Usb(_) => true,
            _ => false,
        }
    }

    pub fn getc(&self) -> Option<u8> {
        match self {
            Self::None => None,
            Self::Ns16550(u, _) => u.getc(),
            Self::Pl011(u) => u.getc(),
            #[cfg(feature = "orangepi-zero2w")]
            Self::Usb(u) => u.getc(),
            #[cfg(target_arch = "riscv64")]
            Self::Sbi => None,
        }
    }
}

pub fn from_fdt(fdt: &crate::boot::fdt::Fdt) -> Option<Uart> {
    #[cfg(feature = "orangepi-zero2w")]
    if let Some(port) = UsbSerial::left_by_firmware(fdt) {
        return Some(Uart::Usb(port));
    }
    const PL011: &[&str] = &["arm,pl011", "arm,primecell"];
    const NS16550: &[&str] = &[
        "ns16550a",
        "ns16550",
        "ns16750",
        "snps,dw-apb-uart",
        "nvidia,tegra20-uart",
    ];
    let node = fdt
        .stdout()
        .filter(|n| n.is_compatible(PL011) || n.is_compatible(NS16550))
        .or_else(|| fdt.find_compatible(PL011))
        .or_else(|| fdt.find_compatible(NS16550))?;
    let (pa, size) = node.reg(0)?;
    let va = crate::mem::kspace::map_device(pa, size.max(0x1000));
    if node.is_compatible(PL011) {
        return Some(Uart::Pl011(Pl011::new(va)));
    }
    let shift = node.u32_prop("reg-shift").unwrap_or(0) as u8;
    let wide = node.u32_prop("reg-io-width").unwrap_or(1) == 4;
    let bus = super::ns16550::Bus::Mmio {
        base: super::mmio::Mmio(va),
        shift,
        wide,
    };
    Some(Uart::Ns16550(Ns16550::new(bus), false))
}

#[cfg(not(target_arch = "x86_64"))]
pub fn from_spcr(spcr: &[u8]) -> Option<Uart> {
    let interface = *spcr.get(36)?;
    let space = *spcr.get(40)?;
    let width = *spcr.get(41)?;
    let pa = crate::boot::acpi::u64_at(spcr, 44)? as usize;
    if space != 0 || pa == 0 {
        return None;
    }
    match interface {
        0x03 | 0x0d | 0x0e => Some(Uart::Pl011(Pl011::new(crate::mem::kspace::map_device(pa, 0x1000)))),
        0x00 | 0x01 | 0x12 => {
            let va = crate::mem::kspace::map_device(pa, 0x1000);
            let wide = width == 32;
            let bus = super::ns16550::Bus::Mmio {
                base: super::mmio::Mmio(va),
                shift: if wide { 2 } else { 0 },
                wide,
            };
            Some(Uart::Ns16550(Ns16550::new(bus), false))
        }
        _ => None,
    }
}
