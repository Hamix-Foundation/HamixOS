use alloc::vec::Vec;

use hxproto::device::{Address, CONFIG_BYTES, Client};

use crate::confine;
use crate::mmio::DeviceError;

const VENDOR: usize = 0x00;
const DEVICE: usize = 0x02;
const STATUS: usize = 0x06;
const CLASS: usize = 0x08;
const BARS: usize = 0x10;
pub const BAR_COUNT: u8 = 6;
const CAPABILITIES: usize = 0x34;
const FIRST_CAPABILITY: usize = 0x40;
const MAX_CAPABILITIES: usize = 48;
const STATUS_CAPABILITIES: u16 = 1 << 4;
const BAR_IO: u32 = 1;
const BAR_TYPE_MASK: u32 = 0b110;
const BAR_64: u32 = 0b100;
const BAR_ADDRESS_MASK: u32 = !0xf;
const MSI: u8 = 0x05;
const MSIX: u8 = 0x11;
const MSIX_CONTROL: usize = 2;
const MSIX_TABLE: usize = 4;
const MSIX_BIR_MASK: u32 = 0b111;
const MSIX_SIZE_MASK: u16 = 0x7ff;
pub const MSIX_ENTRY_BYTES: u64 = 16;

pub trait Register: Copy {
    fn from_config(config: &[u8], offset: usize) -> Option<Self>;
}

macro_rules! registers {
    ($($int:ty),*) => {
        $(impl Register for $int {
            fn from_config(config: &[u8], offset: usize) -> Option<Self> {
                let bytes = config.get(offset..offset.checked_add(size_of::<Self>())?)?;
                bytes.try_into().ok().map(Self::from_le_bytes)
            }
        })*
    };
}

registers!(u8, u16, u32);

pub struct MsixTable {
    pub capability: usize,
    pub bar: u8,
    pub offset: u64,
    pub entries: u64,
}

pub struct Config([u8; CONFIG_BYTES]);

impl Config {
    pub fn new(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn read<T: Register + Default>(&self, offset: usize) -> T {
        T::from_config(&self.0, offset).unwrap_or_default()
    }

    pub fn ids(&self) -> (u16, u16) {
        (self.read(VENDOR), self.read(DEVICE))
    }

    pub fn class(&self) -> u32 {
        self.read::<u32>(CLASS) >> 8
    }

    pub fn capabilities(&self) -> impl Iterator<Item = (u8, usize)> + '_ {
        let listed = self.read::<u16>(STATUS) & STATUS_CAPABILITIES != 0;
        let first = if listed {
            usize::from(self.read::<u8>(CAPABILITIES) & !3)
        } else {
            0
        };
        core::iter::successors(Some(first), |&at| Some(usize::from(self.read::<u8>(at + 1) & !3)))
            .take_while(|at| (FIRST_CAPABILITY..CONFIG_BYTES).contains(at))
            .take(MAX_CAPABILITIES)
            .map(|at| (self.read::<u8>(at), at))
    }

    pub fn bar_register(index: u8) -> usize {
        BARS + usize::from(index) * 4
    }

    pub fn is_wide(&self, index: u8) -> bool {
        self.read::<u32>(Self::bar_register(index)) & BAR_TYPE_MASK == BAR_64
    }

    pub fn bar(&self, index: u8) -> Result<u64, DeviceError> {
        if index >= BAR_COUNT {
            return Err(DeviceError::Malformed);
        }
        let at = Self::bar_register(index);
        let low: u32 = self.read(at);
        if low & BAR_IO != 0 {
            return Err(DeviceError::Malformed);
        }
        let high = match self.is_wide(index) {
            true if index + 1 < BAR_COUNT => u64::from(self.read::<u32>(at + 4)),
            true => return Err(DeviceError::Malformed),
            false => 0,
        };
        match high << 32 | u64::from(low & BAR_ADDRESS_MASK) {
            0 => Err(DeviceError::Unassigned),
            address => Ok(address),
        }
    }

    pub fn msi(&self) -> Option<usize> {
        self.capabilities().find(|&(id, _)| id == MSI).map(|(_, at)| at)
    }

    pub fn msix(&self) -> Option<MsixTable> {
        let (_, capability) = self.capabilities().find(|&(id, _)| id == MSIX)?;
        let table: u32 = self.read(capability + MSIX_TABLE);
        Some(MsixTable {
            capability,
            bar: (table & MSIX_BIR_MASK) as u8,
            offset: u64::from(table & !MSIX_BIR_MASK),
            entries: u64::from(self.read::<u16>(capability + MSIX_CONTROL) & MSIX_SIZE_MASK) + 1,
        })
    }
}

pub struct Function {
    pub address: Address,
    pub(crate) index: u32,
    config: Config,
}

impl Function {
    fn open(devices: &Client, index: u32) -> Result<Self, DeviceError> {
        let config = Config::new(devices.config(index)?.as_slice()).ok_or(DeviceError::Malformed)?;
        let address = devices.address(index)?;
        Ok(Self { address, index, config })
    }

    pub fn index(&self) -> u32 {
        self.index
    }

    pub fn is_wide(&self, bar: u8) -> bool {
        self.config.is_wide(bar)
    }

    pub fn ids(&self) -> (u16, u16) {
        self.config.ids()
    }

    pub fn class(&self) -> u32 {
        self.config.class()
    }

    pub fn read<T: Register + Default>(&self, offset: usize) -> T {
        self.config.read(offset)
    }

    pub fn capabilities(&self) -> impl Iterator<Item = (u8, usize)> + '_ {
        self.config.capabilities()
    }

    pub fn bar(&self, index: u8) -> Result<u64, DeviceError> {
        self.config.bar(index)
    }

    pub fn enable(&self, devices: &Client) -> Result<(), DeviceError> {
        Ok(devices.enable(self.index)?)
    }
}

pub fn find_all(devices: &Client, mut wanted: impl FnMut(&Function) -> bool) -> Result<Vec<Function>, DeviceError> {
    confine::enter(devices)?;
    let mut found = Vec::new();
    for index in 0..devices.functions()? {
        let function = Function::open(devices, index)?;
        if wanted(&function) {
            found.push(function);
        }
    }
    Ok(found)
}
