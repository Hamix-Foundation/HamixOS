use hxdriver::{DeviceError, Mmio};
use hxproto::Cap;
use hxproto::device;
use hxproto::platform::{RTC_CMOS, RTC_GOLDFISH, RTC_PL031, Rtc};
use hxrt::sys::abi::CPtr;
use hxrt::sys::invoke::{io_port_in8, io_port_out8};
use hxrt::time::{self, Date, DateTime, NANOS_PER_SECOND};

const CMOS_INDEX: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;
const CMOS_SECONDS: u8 = 0x00;
const CMOS_MINUTES: u8 = 0x02;
const CMOS_HOURS: u8 = 0x04;
const CMOS_DAY: u8 = 0x07;
const CMOS_MONTH: u8 = 0x08;
const CMOS_YEAR: u8 = 0x09;
const CMOS_STATUS_A: u8 = 0x0a;
const CMOS_STATUS_B: u8 = 0x0b;
const UPDATE_IN_PROGRESS: u8 = 1 << 7;
const BINARY_MODE: u8 = 1 << 2;
const HOURS_24: u8 = 1 << 1;
const PM_BIT: u8 = 1 << 7;
const STABLE_READ_ATTEMPTS: usize = 8;
const UPDATE_WAIT_NS: u64 = 3_000_000;
const PL031_DATA: usize = 0x00;
const GOLDFISH_TIME_LOW: usize = 0x00;
const GOLDFISH_TIME_HIGH: usize = 0x04;
const REGISTER_BYTES: usize = 8;
const PIVOT_YEAR: u8 = 70;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtcError {
    Device(DeviceError),
    Unstable,
    Invalid,
    UnknownKind(u8),
}

impl From<DeviceError> for RtcError {
    fn from(e: DeviceError) -> Self {
        Self::Device(e)
    }
}

impl From<device::Error> for RtcError {
    fn from(e: device::Error) -> Self {
        Self::Device(e.into())
    }
}

pub struct Reading {
    pub realtime_ns: i64,
    pub ticks: u64,
}

pub fn read(devices: &device::Client, rtc: Rtc) -> Result<Reading, RtcError> {
    match rtc.kind {
        RTC_CMOS => read_cmos(devices, rtc.century),
        RTC_PL031 => {
            let registers = Mmio::rtc(devices, &rtc, REGISTER_BYTES)?;
            let seconds = registers.read::<u32>(PL031_DATA);
            let ticks = time::ticks();
            seconds_to_ns(i64::from(seconds), ticks)
        }
        RTC_GOLDFISH => {
            let registers = Mmio::rtc(devices, &rtc, REGISTER_BYTES)?;
            let low = registers.read::<u32>(GOLDFISH_TIME_LOW);
            let high = registers.read::<u32>(GOLDFISH_TIME_HIGH);
            let ticks = time::ticks();
            let ns = u64::from(high) << 32 | u64::from(low);
            let realtime_ns = i64::try_from(ns).map_err(|_| RtcError::Invalid)?;
            Ok(Reading { realtime_ns, ticks })
        }
        other => Err(RtcError::UnknownKind(other)),
    }
}

fn seconds_to_ns(seconds: i64, ticks: u64) -> Result<Reading, RtcError> {
    let realtime_ns = seconds.checked_mul(NANOS_PER_SECOND as i64).ok_or(RtcError::Invalid)?;
    Ok(Reading { realtime_ns, ticks })
}

struct Cmos(CPtr);

impl Cmos {
    fn register(&self, index: u8) -> Result<u8, RtcError> {
        let kernel = |e| RtcError::Device(DeviceError::Kernel(e));
        io_port_out8(self.0, CMOS_INDEX, index).map_err(kernel)?;
        io_port_in8(self.0, CMOS_DATA).map_err(kernel)
    }

    fn updating(&self) -> Result<bool, RtcError> {
        Ok(self.register(CMOS_STATUS_A)? & UPDATE_IN_PROGRESS != 0)
    }

    fn snapshot(&self, century: u8) -> Result<[u8; 7], RtcError> {
        let deadline = time::ticks().saturating_add(time::ns_to_ticks(UPDATE_WAIT_NS));
        while self.updating()? {
            if time::ticks() > deadline {
                return Err(RtcError::Unstable);
            }
        }
        let century = if century == 0 { 0 } else { self.register(century)? };
        Ok([
            self.register(CMOS_SECONDS)?,
            self.register(CMOS_MINUTES)?,
            self.register(CMOS_HOURS)?,
            self.register(CMOS_DAY)?,
            self.register(CMOS_MONTH)?,
            self.register(CMOS_YEAR)?,
            century,
        ])
    }
}

fn read_cmos(devices: &device::Client, century_register: u8) -> Result<Reading, RtcError> {
    let Cap::Slot(ports) = devices.rtc_ports()? else {
        return Err(RtcError::Device(DeviceError::Malformed));
    };
    let cmos = Cmos(ports);
    let mut previous = cmos.snapshot(century_register)?;
    for _ in 0..STABLE_READ_ATTEMPTS {
        let current = cmos.snapshot(century_register)?;
        let ticks = time::ticks();
        if current == previous {
            let seconds = cmos_seconds(current, cmos.register(CMOS_STATUS_B)?)?;
            return seconds_to_ns(seconds, ticks);
        }
        previous = current;
    }
    Err(RtcError::Unstable)
}

fn from_bcd(value: u8) -> Option<u8> {
    let (high, low) = (value >> 4, value & 0x0f);
    (high < 10 && low < 10).then_some(high * 10 + low)
}

fn cmos_seconds(raw: [u8; 7], status_b: u8) -> Result<i64, RtcError> {
    let binary = status_b & BINARY_MODE != 0;
    let decode = |v: u8| if binary { Some(v) } else { from_bcd(v) };
    let field = |v: u8| decode(v).ok_or(RtcError::Invalid);
    let [seconds, minutes, hours, day, month, year, century] = raw;
    let pm = hours & PM_BIT != 0;
    let hour = field(hours & !PM_BIT)?;
    let hour = if status_b & HOURS_24 != 0 {
        hour
    } else {
        hour % 12 + if pm { 12 } else { 0 }
    };
    let year = field(year)?;
    let full_year = match century {
        0 if year < PIVOT_YEAR => 2000 + i64::from(year),
        0 => 1900 + i64::from(year),
        c => i64::from(field(c)?) * 100 + i64::from(year),
    };
    let date = Date {
        year: full_year,
        month: u32::from(field(month)?),
        day: u32::from(field(day)?),
    };
    DateTime {
        date,
        hour: u32::from(hour),
        minute: u32::from(field(minutes)?),
        second: u32::from(field(seconds)?),
    }
    .unix_seconds()
    .ok_or(RtcError::Invalid)
}
