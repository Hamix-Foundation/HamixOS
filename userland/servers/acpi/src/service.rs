use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use hxaml::Flow;
use hxproto::battery::{self, Battery, CHARGING, DISCHARGING, IDLE, Supply};
use hxproto::power;
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Caller, Cap};
use hxrt::ipc::Notification;
use hxrt::println;
use hxrt::sync::Mutex;

use crate::firmware::Firmware;

const POWER_OFF_NS: u64 = 4_000_000_000;

fn described(battery: &hxaml::Battery) -> Battery {
    Battery {
        state: match battery.flow {
            Flow::Idle => IDLE,
            Flow::Discharging => DISCHARGING,
            Flow::Charging => CHARGING,
        },
        percent: battery.percent(),
        health: battery.health(),
        cycles: battery.cycles,
        milliwatts: battery.rate,
        charge: battery.charge,
        full: battery.full,
        design: battery.design,
        minutes: battery.minutes(),
    }
}

pub struct Report {
    supply: Supply,
    batteries: Vec<Battery>,
    watchers: Watchers,
}

impl Report {
    pub fn read(firmware: &mut Firmware) -> Self {
        let batteries: Vec<Battery> = firmware.batteries().iter().map(described).collect();
        Self {
            supply: firmware.supply(batteries.len()),
            batteries,
            watchers: Watchers::new(),
        }
    }

    pub fn announce(&self) {
        for battery in &self.batteries {
            println!(
                "hxacpi: battery {}%, state {}, {} of {} mWh, health {}%",
                battery.percent, battery.state, battery.charge, battery.full, battery.health
            );
        }
    }

    pub fn renew(&mut self, fresh: Self) {
        if fresh.supply == self.supply && fresh.batteries == self.batteries {
            return;
        }
        self.supply = fresh.supply;
        self.batteries = fresh.batteries;
        self.watchers.wake_all();
    }
}

pub struct Gauge(pub Arc<Mutex<Report>>);

impl battery::Server for Gauge {
    fn supply(&mut self, _: &Caller) -> Result<Supply, battery::Error> {
        Ok(self.0.lock().supply)
    }

    fn battery(&mut self, _: &Caller, index: u8) -> Result<Battery, battery::Error> {
        let report = self.0.lock();
        let battery = report.batteries.get(usize::from(index)).copied();
        battery.ok_or(battery::Error::NotFound)
    }

    fn watch(&mut self, caller: &Caller, signal: Cap) -> Result<(), battery::Error> {
        let Cap::Slot(cap) = signal else {
            return Err(battery::Error::Invalid);
        };
        self.0.lock().watchers.add(Watcher {
            owner: caller.badge,
            cap,
        });
        Ok(())
    }
}

pub struct Switch {
    pub works: bool,
    pub wanted: Arc<AtomicBool>,
    pub signal: Notification,
}

impl power::Server for Switch {
    fn power_off(&mut self, caller: &Caller) -> Result<(), power::Error> {
        println!("hxacpi: power off requested by [{}]", caller.badge);
        if self.works {
            self.wanted.store(true, Ordering::Release);
            self.signal.signal();
            let _ = hxrt::time::sleep_ns(POWER_OFF_NS);
        }
        println!("hxacpi: the machine cannot be switched off");
        Err(power::Error::Unsupported)
    }

    fn reset(&mut self, _: &Caller) -> Result<(), power::Error> {
        Err(power::Error::Unsupported)
    }
}
