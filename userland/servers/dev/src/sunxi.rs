use alloc::vec::Vec;

use hxdriver::Mmio;
use hxproto::Bytes;
use hxproto::device::{Address, CONFIG_BYTES, Error};
use hxproto::platform::Client;
use hxrt::println;
use hxrt::space::PAGE_SIZE;
use hxsunxi::{COMPATIBLE, Peripheral, Soc, map, onboard};

use crate::class::Class;
use crate::function;

const ONBOARD_BUS: u8 = 0xff;
const NANOSECONDS_PER_MICROSECOND: u64 = 1000;

struct Registers(Vec<(u32, Mmio)>);

impl Registers {
    fn open(platform: &Client, own: Option<Peripheral>) -> Result<Self, Error> {
        let shared_phy = Peripheral::SHARED_USB.registers();
        let own = own.map(Peripheral::registers);
        let mut blocks: Vec<u32> = map::CONTROL_BLOCKS.into_iter().chain([shared_phy]).chain(own).collect();
        blocks.sort_unstable();
        blocks.dedup();
        blocks
            .into_iter()
            .map(|base| Ok((base, function::map(platform, base.into(), PAGE_SIZE)?)))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    fn block(&self, address: u32) -> Option<(&Mmio, usize)> {
        self.0.iter().find_map(|(base, registers)| {
            let offset = address.checked_sub(*base)? as usize;
            (offset < registers.len()).then_some((registers, offset))
        })
    }
}

impl Soc for Registers {
    fn read(&self, address: u32) -> u32 {
        self.block(address).map_or(0, |(registers, at)| registers.read(at))
    }

    fn write(&self, address: u32, value: u32) {
        if let Some((registers, at)) = self.block(address) {
            registers.write(at, value);
        }
    }

    fn pause(&self, microseconds: u32) {
        let _ = hxrt::time::sleep_ns(u64::from(microseconds) * NANOSECONDS_PER_MICROSECOND);
    }
}

pub struct Onboard {
    peripheral: Peripheral,
    index: u8,
    config: [u8; CONFIG_BYTES],
}

impl Onboard {
    pub fn class(&self) -> Class {
        match self.peripheral {
            Peripheral::Usb(_) | Peripheral::CompanionUsb(_) => Class::Usb,
            Peripheral::Ethernet => Class::Net,
            Peripheral::Card => Class::Disk,
        }
    }

    pub fn address(&self) -> Address {
        Address {
            bus: ONBOARD_BUS,
            device: self.index,
            function: 0,
        }
    }

    pub fn registers(&self) -> u64 {
        self.peripheral.registers().into()
    }

    pub fn config_bytes(&self) -> Bytes<CONFIG_BYTES> {
        Bytes::from_slice(&self.config).unwrap_or_default()
    }

    pub fn start(&self, platform: &Client) -> Result<(), Error> {
        self.peripheral
            .start(&Registers::open(platform, Some(self.peripheral))?);
        Ok(())
    }
}

pub fn find(platform: &Client) -> Vec<Onboard> {
    if !platform
        .board()
        .is_ok_and(|name| name.as_slice() == COMPATIBLE.as_bytes())
    {
        return Vec::new();
    }
    let registers = match Registers::open(platform, None) {
        Ok(registers) => registers,
        Err(e) => {
            println!("hxdev: cannot reach the onboard controllers: {e:?}");
            return Vec::new();
        }
    };
    (0..)
        .zip(Peripheral::ORANGE_PI_ZERO_2W)
        .map(|(index, peripheral)| Onboard {
            peripheral,
            index,
            config: onboard::describe(&registers, peripheral),
        })
        .collect()
}
