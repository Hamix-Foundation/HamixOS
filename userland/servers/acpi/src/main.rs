#![no_std]
#![no_main]

extern crate alloc;

mod firmware;
mod hardware;
mod service;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use hxproto::transport::Listener;
use hxproto::{battery, platform, power};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sync::Mutex;
use hxrt::time::Timer;
use hxrt::{println, thread};

use firmware::Firmware;
use service::{Gauge, Report, Switch};

hxrt::main!(main);

const PLATFORM: &str = "/svc/platform";
const CHECKS_PER_SECOND: u64 = 2;
const CHECKS_PER_READING: u32 = 20;

fn serve_battery(report: Arc<Mutex<Report>>) {
    let Some(endpoint) = hxrt::lookup(battery::SERVICE).map(Endpoint) else {
        return;
    };
    spawn(battery::SERVICE, move || match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut battery::Service(Gauge(report)), |_| false),
        Err(e) => println!("hxacpi: battery listener: {e:?}"),
    });
}

fn serve_power(switch: Switch) {
    let Some(endpoint) = hxrt::lookup(power::SOFT_OFF).map(Endpoint) else {
        return;
    };
    spawn(power::SOFT_OFF, move || match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut power::Service(switch), |_| false),
        Err(e) => println!("hxacpi: power listener: {e:?}"),
    });
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = thread::spawn(work) {
        println!("hxacpi: cannot serve {name}: {e:?}");
    }
}

fn follow(mut firmware: Firmware, report: &Mutex<Report>, wanted: &AtomicBool, signal: Notification) -> ! {
    let is_watching = firmware.is_worth_watching() && Timer::periodic(signal, CHECKS_PER_SECOND).is_ok();
    let mut checks = 0;
    loop {
        signal.wait();
        if wanted.swap(false, Ordering::AcqRel) {
            let refusal = firmware.power_off();
            println!("hxacpi: power off: {refusal:?}");
        }
        if !is_watching {
            continue;
        }
        checks += 1;
        if firmware.follow_events() || checks >= CHECKS_PER_READING {
            checks = 0;
            let fresh = Report::read(&mut firmware);
            report.lock().renew(fresh);
        }
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let platform = hxrt::lookup(PLATFORM).and_then(|platform| platform::Client::connect(Endpoint(platform)).ok());
    let Some(platform) = platform else {
        println!("hxacpi: needs {PLATFORM}");
        return 1;
    };
    let mut firmware = match Firmware::load(platform) {
        Ok(firmware) => firmware,
        Err(e) => {
            println!("hxacpi: no usable ACPI tables: {e:?}");
            return 0;
        }
    };
    let report = Report::read(&mut firmware);
    report.announce();
    let (Ok(report), Ok(signal)) = (Mutex::new(report), Notification::new()) else {
        println!("hxacpi: out of memory");
        return 1;
    };
    let (report, wanted) = (Arc::new(report), Arc::new(AtomicBool::new(false)));
    serve_battery(report.clone());
    serve_power(Switch {
        works: firmware.can_power_off(),
        wanted: wanted.clone(),
        signal,
    });
    follow(firmware, &report, &wanted, signal)
}
