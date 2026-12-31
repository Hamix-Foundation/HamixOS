use alloc::vec::Vec;
use core::ops::Range;

use hxdriver::pci::{BAR_COUNT, Config, MSIX_ENTRY_BYTES};
use hxdriver::{DeviceError, Mmio};
use hxproto::device::{Address, CONFIG_BYTES, Error};
use hxproto::platform::{self, Client, Msi, PciHost};
use hxproto::{Bytes, Cap};
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::CPtr;

use crate::class::Class;

const PAGE: u64 = PAGE_SIZE as u64;
const VENDOR: usize = 0x00;
const INTEL: u16 = 0x8086;
const COMMAND: usize = 0x04;
const COMMAND_IO: u16 = 1 << 0;
const COMMAND_MEMORY: u16 = 1 << 1;
const COMMAND_MASTER: u16 = 1 << 2;
const COMMAND_NO_INTX: u16 = 1 << 10;
const HEADER_TYPE: usize = 0x0e;
const MULTI_FUNCTION: u8 = 0x80;
const HEADER_KIND_MASK: u8 = 0x7f;
const HEADER_BRIDGE: u8 = 1;
const SECONDARY_BUS: usize = 0x19;
const HEADER_WORDS: usize = 16;
const COMMAND_WORD: usize = 1;
const BARS_WORD: usize = 4;
const POWER_CAPABILITY: u8 = 0x01;
const POWER_CONTROL: usize = 4;
const POWER_STATE_MASK: u16 = 0b11;
const POWER_WAKE_NS: u64 = 10_000_000;
const EXPRESS_CAPABILITY: u8 = 0x10;
const EXPRESS_FLAGS: usize = 2;
const EXPRESS_ROOT_PORT: u16 = 4;
const EXPRESS_DOWNSTREAM_PORT: u16 = 6;
const EXPRESS_LINK_CONTROL: usize = 0x10;
const LINK_SLEEP_MASK: u16 = 0b11;
const CLASS_WORD: usize = 0x08;
const HD_AUDIO: u32 = 0x0403;
const HD_AUDIO_TRAFFIC: usize = 0x44;
const HD_AUDIO_TRAFFIC_MASK: u8 = 0b111;
const HD_AUDIO_CONTROL: usize = 0x78;
const HD_AUDIO_NO_SNOOP: u16 = 1 << 11;
const CLASS_EHCI: u32 = 0x0c_03_20;
const EHCI_CAPABILITY_BYTES: usize = 0x10;
const EHCI_PARAMETERS: usize = 0x08;
const FIRST_CAPABILITY: usize = 0x40;
const LEGACY_CAPABILITY: u8 = 1;
const LEGACY_FIRMWARE_OWNS: usize = 2;
const LEGACY_SYSTEM_OWNS: usize = 3;
const LEGACY_CONTROL: usize = 4;
const LEGACY_EVENTS: u32 = 0xe000_0000;
const LEGACY_POLLS: usize = 100;
const NO_DEVICE: u16 = 0xffff;
const DEVICES: u8 = 32;
const FUNCTIONS: u8 = 8;
const BAR_ADDRESS_MASK: u32 = !0xf;
const MSI_CONTROL: usize = 2;
const MSI_ADDRESS: usize = 4;
const MSI_ADDRESS_HIGH: usize = 8;
const MSI_NARROW_DATA: usize = 8;
const MSI_WIDE_DATA: usize = 12;
const MSI_ENABLE: u16 = 1 << 0;
const MSI_VECTORS_MASK: u16 = 0b111 << 4;
const MSI_WIDE: u16 = 1 << 7;
const MSI_MASKABLE: u16 = 1 << 8;
const MSIX_CONTROL: usize = 2;
const MSIX_ENABLE: u16 = 1 << 15;
const MSIX_FUNCTION_MASK: u16 = 1 << 14;
const MSIX_ADDRESS_LOW: usize = 0;
const MSIX_ADDRESS_HIGH: usize = 4;
const MSIX_DATA: usize = 8;
const MSIX_VECTOR_CONTROL: usize = 12;

pub fn refusal(e: platform::Error) -> Error {
    match e {
        platform::Error::Absent => Error::Absent,
        platform::Error::NotDevice => Error::Denied,
        platform::Error::Unsupported => Error::Unsupported,
        platform::Error::Exhausted | platform::Error::Quota => Error::Exhausted,
        _ => Error::NoMemory,
    }
}

fn mapping_error(e: DeviceError) -> Error {
    match e {
        DeviceError::Refused(e) => e,
        DeviceError::Kernel(_) => Error::NoMemory,
        _ => Error::Malformed,
    }
}

pub fn map(platform: &Client, address: u64, bytes: usize) -> Result<Mmio, Error> {
    let first = address & !(PAGE - 1);
    Mmio::map(address % PAGE, bytes, 0, |page| {
        platform
            .device_page(first + u64::from(page) * PAGE)
            .map_err(|e| DeviceError::Refused(refusal(e)))
    })
    .map_err(mapping_error)
}

pub struct Function {
    pub class: Option<Class>,
    pub address: Address,
    pub upstream: Option<usize>,
    registers: Mmio,
    interrupt: Option<CPtr>,
}

impl Function {
    fn open(
        platform: &Client,
        host: &PciHost,
        address: Address,
        upstream: Option<usize>,
    ) -> Result<Option<Self>, Error> {
        let offset = u64::from(address.bus - host.first_bus) << 20
            | u64::from(address.device) << 15
            | u64::from(address.function) << 12;
        let base = host.ecam.checked_add(offset).ok_or(Error::Malformed)?;
        let registers = map(platform, base, CONFIG_BYTES)?;
        if registers.read::<u16>(0) == NO_DEVICE {
            return Ok(None);
        }
        let mut function = Self {
            class: None,
            address,
            upstream,
            registers,
            interrupt: None,
        };
        function.class = Class::of_pci(function.config()?.class());
        Ok(Some(function))
    }

    pub fn config_bytes(&self) -> Bytes<CONFIG_BYTES> {
        let mut raw = [0u8; CONFIG_BYTES];
        for (i, word) in raw.as_chunks_mut::<{ size_of::<u32>() }>().0.iter_mut().enumerate() {
            *word = self.registers.read::<u32>(i * size_of::<u32>()).to_le_bytes();
        }
        Bytes::from_slice(&raw).unwrap_or_default()
    }

    fn config(&self) -> Result<Config, Error> {
        Config::new(self.config_bytes().as_slice()).ok_or(Error::Malformed)
    }

    pub fn requester(&self) -> u16 {
        let a = self.address;
        u16::from(a.bus) << 8 | u16::from(a.device) << 3 | u16::from(a.function)
    }

    fn permit(&self, bits: u16) {
        let command: u16 = self.registers.read(COMMAND);
        self.registers.write(COMMAND, command | bits);
    }

    fn keep_sound_coherent(&self) {
        let is_intel = self.registers.read::<u16>(VENDOR) == INTEL;
        if is_intel && self.registers.read::<u32>(CLASS_WORD) >> 16 == HD_AUDIO {
            let traffic: u8 = self.registers.read(HD_AUDIO_TRAFFIC);
            self.registers.write(HD_AUDIO_TRAFFIC, traffic & !HD_AUDIO_TRAFFIC_MASK);
            let control: u16 = self.registers.read(HD_AUDIO_CONTROL);
            self.registers.write(HD_AUDIO_CONTROL, control & !HD_AUDIO_NO_SNOOP);
        }
    }

    pub fn enable(&self) {
        self.wake();
        if self.class == Some(Class::Net) {
            self.keep_link_awake();
        }
        self.keep_sound_coherent();
        self.permit(COMMAND_MEMORY | COMMAND_MASTER | COMMAND_NO_INTX);
    }

    pub fn take_from_firmware(&self, platform: &Client) -> Result<(), Error> {
        if self.registers.read::<u32>(CLASS_WORD) >> 8 != CLASS_EHCI {
            return Ok(());
        }
        let base = self.config()?.bar(0).map_err(|_| Error::Malformed)?;
        let parameters: u32 = map(platform, base, EHCI_CAPABILITY_BYTES)?.read(EHCI_PARAMETERS);
        let at = (parameters >> 8 & 0xff) as usize;
        if at < FIRST_CAPABILITY || !at.is_multiple_of(4) || self.registers.read::<u8>(at) != LEGACY_CAPABILITY {
            return Ok(());
        }
        self.registers.write(at + LEGACY_SYSTEM_OWNS, 1u8);
        for _ in 0..LEGACY_POLLS {
            if self.registers.read::<u8>(at + LEGACY_FIRMWARE_OWNS) & 1 == 0 {
                break;
            }
            let _ = hxrt::time::sleep_ns(POWER_WAKE_NS);
        }
        self.registers.write(at + LEGACY_FIRMWARE_OWNS, 0u8);
        self.registers.write(at + LEGACY_CONTROL, LEGACY_EVENTS);
        Ok(())
    }

    pub fn forward(&self) {
        self.wake();
        self.permit(COMMAND_MEMORY | COMMAND_MASTER);
    }

    fn capability(&self, wanted: u8) -> Option<usize> {
        let config = self.config().ok()?;
        config.capabilities().find(|&(id, _)| id == wanted).map(|(_, at)| at)
    }

    fn wake(&self) {
        let Some(at) = self.capability(POWER_CAPABILITY).map(|at| at + POWER_CONTROL) else {
            return;
        };
        let control: u16 = self.registers.read(at);
        if control & POWER_STATE_MASK != 0 {
            let kept: [u32; HEADER_WORDS] = core::array::from_fn(|word| self.registers.read(word * size_of::<u32>()));
            self.registers.write(at, control & !POWER_STATE_MASK);
            let _ = hxrt::time::sleep_ns(POWER_WAKE_NS);
            for word in (BARS_WORD..HEADER_WORDS).chain([COMMAND_WORD]) {
                self.registers.write(word * size_of::<u32>(), kept[word]);
            }
        }
    }

    fn keep_link_awake(&self) {
        if let Some(at) = self.capability(EXPRESS_CAPABILITY).map(|at| at + EXPRESS_LINK_CONTROL) {
            let control: u16 = self.registers.read(at);
            self.registers.write(at, control & !LINK_SLEEP_MASK);
        }
    }

    fn secondary(&self) -> Option<Secondary> {
        if self.registers.read::<u8>(HEADER_TYPE) & HEADER_KIND_MASK != HEADER_BRIDGE {
            return None;
        }
        let kind = self
            .capability(EXPRESS_CAPABILITY)
            .map(|at| self.registers.read::<u16>(at + EXPRESS_FLAGS) >> 4 & 0xf);
        Some(Secondary {
            bus: self.registers.read(SECONDARY_BUS),
            devices: match kind {
                Some(EXPRESS_ROOT_PORT | EXPRESS_DOWNSTREAM_PORT) => 1,
                _ => DEVICES,
            },
        })
    }

    fn bar_bytes(&self, config: &Config, bar: u8) -> u64 {
        let at = Config::bar_register(bar);
        let (low, high): (u32, u32) = (self.registers.read(at), self.registers.read(at + 4));
        let command: u16 = self.registers.read(COMMAND);
        self.registers.write(COMMAND, command & !(COMMAND_MEMORY | COMMAND_IO));
        self.registers.write(at, u32::MAX);
        let low_mask = self.registers.read::<u32>(at) & BAR_ADDRESS_MASK;
        self.registers.write(at, low);
        let high_mask = match config.is_wide(bar) {
            true => {
                self.registers.write(at + 4, u32::MAX);
                let mask = self.registers.read::<u32>(at + 4);
                self.registers.write(at + 4, high);
                mask
            }
            false => u32::MAX,
        };
        self.registers.write(COMMAND, command);
        match low_mask {
            0 if high_mask == u32::MAX => 0,
            _ => (!(u64::from(high_mask) << 32 | u64::from(low_mask))).wrapping_add(1),
        }
    }

    pub fn owned_page(&self, bar: u8, index: u32) -> Result<u64, Error> {
        let config = self.config()?;
        let base = config.bar(bar).map_err(|_| Error::Absent)?;
        let end = base.checked_add(self.bar_bytes(&config, bar)).ok_or(Error::Malformed)?;
        let page = (base & !(PAGE - 1))
            .checked_add(u64::from(index) * PAGE)
            .filter(|&page| page < end)
            .ok_or(Error::Denied)?;
        match self.vector_table(&config).is_some_and(|table| overlaps(&table, page)) {
            true => Err(Error::Denied),
            false => Ok(page),
        }
    }

    fn vector_table(&self, config: &Config) -> Option<Range<u64>> {
        let table = config.msix()?;
        let start = config.bar(table.bar).ok()?.checked_add(table.offset)?;
        Some(start..start.checked_add(table.entries * MSIX_ENTRY_BYTES)?)
    }

    pub fn begins_in(&self, page: u64) -> bool {
        self.config()
            .is_ok_and(|config| (0..BAR_COUNT).any(|bar| config.bar(bar).is_ok_and(|base| base & !(PAGE - 1) == page)))
    }

    pub fn interrupt(&mut self, platform: &Client) -> Result<CPtr, Error> {
        if let Some(handler) = self.interrupt {
            return Ok(handler);
        }
        self.wake();
        let config = self.config()?;
        let (Cap::Slot(handler), msi) = platform.msi(self.requester()).map_err(refusal)? else {
            return Err(Error::Malformed);
        };
        if let Err(e) = self.deliver_to(platform, &config, msi) {
            let _ = space::destroy(handler);
            return Err(e);
        }
        self.interrupt = Some(handler);
        Ok(handler)
    }

    fn deliver_to(&self, platform: &Client, config: &Config, msi: Msi) -> Result<(), Error> {
        let Some(table) = config.msix() else {
            return self.deliver_single_to(config, msi);
        };
        let base = config.bar(table.bar).map_err(|_| Error::Malformed)?;
        let first = base.checked_add(table.offset).ok_or(Error::Malformed)?;
        self.permit(COMMAND_MEMORY);
        let entry = map(platform, first, MSIX_ENTRY_BYTES as usize)?;
        entry.write(MSIX_ADDRESS_LOW, msi.address as u32);
        entry.write(MSIX_ADDRESS_HIGH, (msi.address >> 32) as u32);
        entry.write(MSIX_DATA, msi.data);
        entry.write(MSIX_VECTOR_CONTROL, 0u32);
        if entry.read::<u32>(MSIX_ADDRESS_LOW) != msi.address as u32 || entry.read::<u32>(MSIX_DATA) != msi.data {
            return Err(Error::Malformed);
        }
        let at = table.capability + MSIX_CONTROL;
        let control: u16 = self.registers.read(at);
        self.registers.write(at, (control | MSIX_ENABLE) & !MSIX_FUNCTION_MASK);
        Ok(())
    }
}

impl Function {
    fn deliver_single_to(&self, config: &Config, msi: Msi) -> Result<(), Error> {
        let capability = config.msi().ok_or(Error::Unsupported)?;
        let registers = &self.registers;
        let control: u16 = registers.read(capability + MSI_CONTROL);
        let data = u16::try_from(msi.data).map_err(|_| Error::Unsupported)?;
        let high = (msi.address >> 32) as u32;
        registers.write(capability + MSI_CONTROL, control & !MSI_ENABLE);
        registers.write(capability + MSI_ADDRESS, msi.address as u32);
        let data_at = match control & MSI_WIDE {
            0 if high != 0 => return Err(Error::Unsupported),
            0 => capability + MSI_NARROW_DATA,
            _ => {
                registers.write(capability + MSI_ADDRESS_HIGH, high);
                capability + MSI_WIDE_DATA
            }
        };
        registers.write(data_at, data);
        if control & MSI_MASKABLE != 0 {
            registers.write(data_at + size_of::<u32>(), 0u32);
        }
        registers.write(capability + MSI_CONTROL, control & !MSI_VECTORS_MASK | MSI_ENABLE);
        Ok(())
    }
}

fn overlaps(range: &Range<u64>, page: u64) -> bool {
    range.start < page + PAGE && page < range.end
}

struct Secondary {
    bus: u8,
    devices: u8,
}

fn scan(
    platform: &Client,
    host: &PciHost,
    bus: &Secondary,
    upstream: Option<usize>,
    found: &mut Vec<Function>,
) -> Result<(), Error> {
    for device in 0..bus.devices {
        let mut functions = 1;
        for function in 0..FUNCTIONS {
            if function >= functions {
                break;
            }
            let address = Address {
                bus: bus.bus,
                device,
                function,
            };
            let Some(opened) = Function::open(platform, host, address, upstream)? else {
                if function == 0 {
                    break;
                }
                continue;
            };
            if function == 0 && opened.registers.read::<u8>(HEADER_TYPE) & MULTI_FUNCTION != 0 {
                functions = FUNCTIONS;
            }
            found.push(opened);
        }
    }
    Ok(())
}

pub fn find_all(platform: &Client, host: &PciHost) -> Result<Vec<Function>, Error> {
    let mut found = Vec::new();
    let root = Secondary {
        bus: host.first_bus,
        devices: DEVICES,
    };
    scan(platform, host, &root, None, &mut found)?;
    let mut at = 0;
    while let Some(bridge) = found.get(at) {
        let reachable = bridge
            .secondary()
            .filter(|below| below.bus > bridge.address.bus && below.bus <= host.last_bus);
        if let Some(below) = reachable
            && !found.iter().any(|f: &Function| f.address.bus == below.bus)
            && let Err(e) = scan(platform, host, &below, Some(at), &mut found)
        {
            hxrt::println!("hxdev: bus {:02x}: {e:?}", below.bus);
        }
        at += 1;
    }
    Ok(found)
}
