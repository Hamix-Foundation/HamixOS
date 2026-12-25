#![no_std]
#![no_main]

extern crate alloc;

mod rtc;

use rtc::Reading;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicI64, Ordering};

use hxproto::device;
use hxproto::platform::{RTC_CMOS, RTC_GOLDFISH, RTC_PL031};
use hxproto::ring::PAGE_BYTES;
use hxproto::time::{Clock, Error, SOURCE_FIRMWARE, SOURCE_NONE, Server, Service};
use hxproto::transport::Listener;
use hxproto::{Caller, Cap};
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::{CPtr, ObjectType, Rights};
use hxrt::sys::invoke::cnode_copy;
use hxrt::time::{self, NANOS_PER_SECOND, SECONDS_PER_DAY};
use hxrt::{println, space, thread};

hxrt::main!(main);

const DEVICES: &str = device::CLOCK;
const SERVICE: &str = "/svc/time";
const CONTROL: &str = "/svc/clock";
const CPTR_DEPTH: usize = usize::BITS as usize;

struct Board {
    frame: CPtr,
    offset: &'static AtomicI64,
}

impl Board {
    fn new(realtime_at_zero: i64) -> Result<Self, hxrt::sys::abi::Error> {
        let shared = space::create(ObjectType::SmallFrame, 0)?;
        let frame = space::alloc_slot()?;
        let cnode = space::cnode();
        cnode_copy(
            cnode,
            frame,
            CPTR_DEPTH,
            cnode,
            shared,
            CPTR_DEPTH,
            Rights::READ.union(Rights::GRANT),
        )?;
        let va = space::reserve(PAGE_BYTES)?;
        space::map_frame(shared, va, Rights::RW)?;
        let offset = unsafe { &*(va as *const AtomicI64) };
        offset.store(realtime_at_zero, Ordering::Release);
        Ok(Self { frame, offset })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Authority {
    Read,
    Set,
}

struct Time {
    board: Arc<Board>,
    source: u8,
    authority: Authority,
}

impl Server for Time {
    fn clock(&mut self, _: &Caller) -> Result<Clock, Error> {
        Ok(Clock {
            realtime_at_zero: self.board.offset.load(Ordering::Acquire),
            source: self.source,
        })
    }

    fn page(&mut self, _: &Caller) -> Result<Cap, Error> {
        Ok(Cap::Slot(self.board.frame))
    }

    fn set(&mut self, _: &Caller, realtime_at_zero: i64) -> Result<(), Error> {
        if self.authority != Authority::Set {
            return Err(Error::NotPermitted);
        }
        self.board.offset.store(realtime_at_zero, Ordering::Release);
        Ok(())
    }
}

fn source_name(source: u8) -> &'static str {
    match source {
        RTC_CMOS => "cmos",
        RTC_PL031 => "pl031",
        RTC_GOLDFISH => "goldfish",
        SOURCE_FIRMWARE => "firmware",
        _ => "no",
    }
}

fn clock_from(reading: Reading, source: u8) -> Option<Clock> {
    (reading.ticks <= time::ticks()).then(|| Clock {
        realtime_at_zero: reading.realtime_ns - time::ticks_to_ns(reading.ticks) as i64,
        source,
    })
}

fn from_rtc(devices: &device::Client) -> Option<Clock> {
    let rtc = devices.rtc().ok()?;
    match rtc::read(devices, rtc) {
        Ok(reading) => clock_from(reading, rtc.kind),
        Err(e) => {
            println!("hxtime: {} clock unreadable: {e:?}", source_name(rtc.kind));
            None
        }
    }
}

fn from_firmware(devices: &device::Client) -> Option<Clock> {
    let boot = devices.wall_clock().ok()?;
    let reading = Reading {
        realtime_ns: boot.unix_ns,
        ticks: boot.ticks,
    };
    clock_from(reading, SOURCE_FIRMWARE)
}

fn discover(devices: &device::Client) -> Clock {
    from_rtc(devices).or_else(|| from_firmware(devices)).unwrap_or_else(|| {
        println!("hxtime: no real-time clock, time starts at the epoch");
        Clock {
            realtime_at_zero: 0,
            source: SOURCE_NONE,
        }
    })
}

fn report(clock: Clock) {
    let now = clock.realtime_at_zero + time::monotonic_ns() as i64;
    let seconds = now.div_euclid(NANOS_PER_SECOND as i64);
    let date = time::civil_from_days(seconds.div_euclid(SECONDS_PER_DAY));
    let in_day = seconds.rem_euclid(SECONDS_PER_DAY);
    println!(
        "hxtime: {} clock, {:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        source_name(clock.source),
        date.year,
        date.month,
        date.day,
        in_day / 3600,
        in_day / 60 % 60,
        in_day % 60
    );
}

fn serve(endpoint: CPtr, time: Time) -> i32 {
    match Listener::new(Endpoint(endpoint)) {
        Ok(mut listener) => {
            listener.serve(&mut Service(time), |_| false);
            0
        }
        Err(e) => {
            println!("hxtime: cannot listen: {e:?}");
            1
        }
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let (Some(devices), Some(service)) = (hxrt::lookup(DEVICES), hxrt::lookup(SERVICE)) else {
        println!("hxtime: needs {DEVICES} and {SERVICE}");
        return 1;
    };
    let Ok(devices) = device::Client::connect(Endpoint(devices)) else {
        println!("hxtime: cannot reach {DEVICES}");
        return 1;
    };
    let clock = discover(&devices);
    report(clock);
    let board = match Board::new(clock.realtime_at_zero) {
        Ok(board) => Arc::new(board),
        Err(e) => {
            println!("hxtime: no shared clock page: {e:?}");
            return 1;
        }
    };
    let time = |authority| Time {
        board: board.clone(),
        source: clock.source,
        authority,
    };
    if let Some(control) = hxrt::lookup(CONTROL) {
        let setter = time(Authority::Set);
        if let Err(e) = thread::spawn(move || serve(control, setter)) {
            println!("hxtime: nobody can set the clock: {e:?}");
        }
    }
    serve(service, time(Authority::Read))
}
