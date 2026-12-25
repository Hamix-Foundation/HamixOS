#![no_std]
#![no_main]

extern crate alloc;

mod messages;
mod service;
mod stack;
mod switch;
mod virtio_net;
mod wire;

use alloc::sync::Arc;

use hxdriver::wake::{Timer, ticks_after_ns};
use hxproto::device;
use hxproto::transport::Listener;
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sync::Mutex;
use hxrt::{println, thread};

use service::Service;
use stack::Net;
use switch::Switch;

hxrt::main!(main);

const DEVICES: &str = device::NET;
const POLLS_PER_SECOND: u64 = 100;
const IDLE_NS: u64 = 1_000_000_000;

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let (Some(devices), Some(service)) = (hxrt::lookup(DEVICES), hxrt::lookup(hxproto::net::SERVICE)) else {
        println!("hxnet: needs {DEVICES} and {}", hxproto::net::SERVICE);
        return 1;
    };
    let Ok(devices) = device::Client::connect(Endpoint(devices)) else {
        println!("hxnet: cannot reach {DEVICES}");
        return 1;
    };
    let Ok(signal) = Notification::new() else {
        println!("hxnet: cannot create a notification");
        return 1;
    };
    let wire = wire::find(&devices, signal);
    if wire.is_none() {
        println!("hxnet: no network device, only lo0");
    }
    let polled = wire.as_ref().is_some_and(wire::Wire::is_polled);
    let Ok(timer) = Timer::new(signal) else {
        println!("hxnet: cannot create a timer");
        return 1;
    };
    if polled && Timer::periodic(signal, POLLS_PER_SECOND).is_err() {
        println!("hxnet: cannot poll the device");
        return 1;
    }
    let switch = Switch::new(wire, wire::fallback_station());
    let Ok(net) = Mutex::new(Net::new(switch, Endpoint(service), hxrt::random::u64())) else {
        println!("hxnet: cannot create a lock");
        return 1;
    };
    let net = Arc::new(net);
    let shared = net.clone();
    let served = thread::spawn(move || match Listener::new(Endpoint(service)) {
        Ok(mut listener) => listener.serve(
            &mut hxproto::net::Service(Service {
                net: shared,
                kick: signal,
            }),
            |_| false,
        ),
        Err(e) => println!("hxnet: listener: {e:?}"),
    });
    if served.is_err() {
        println!("hxnet: cannot serve {}", hxproto::net::SERVICE);
        return 1;
    }
    loop {
        let delay = {
            let mut net = net.lock();
            net.acknowledge();
            net.poll()
        };
        let ns = delay.map_or(IDLE_NS, |d| d.total_micros().saturating_mul(1000).min(IDLE_NS));
        timer.at(ticks_after_ns(ns.max(1)));
        signal.wait();
    }
}
