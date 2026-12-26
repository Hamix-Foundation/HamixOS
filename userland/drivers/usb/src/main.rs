#![no_std]
#![no_main]

extern crate alloc;

mod companion;
mod device;
mod hid;
mod inputs;
mod older;
mod ring;
mod xhci;

use alloc::format;
use alloc::string::String;

use hxdriver::DeviceError;
use hxdriver::pci::{self, Function};
use hxdriver::wake::{Interrupt, Timer};
use hxproto::device::{Client, USB};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sys::abi::{CPtr, ObjectType};
use hxrt::sys::invoke::timer_set_notification;
use hxrt::{println, space, thread};

use hxusbhost::ehci::Ehci;
use hxusbhost::ohci::Ohci;
use hxusbhost::request::UsbError;
use hxusbhost::tree::{self, Engine};

use inputs::Inputs;
use older::Machine;
use xhci::{Controller, Wake};

hxrt::main!(main);

const XHCI_CLASS: u32 = 0x0c_03_30;
const EHCI_CLASS: u32 = 0x0c_03_20;
const OHCI_CLASS: u32 = 0x0c_03_10;
const POLLS_PER_SECOND: u64 = 100;
const OLDER_POLLS_PER_SECOND: u64 = 200;

fn is_supported(function: &Function) -> bool {
    [XHCI_CLASS, EHCI_CLASS, OHCI_CLASS].contains(&function.class())
}

fn wake_for(devices: &Client, function: &Function) -> Result<Wake, DeviceError> {
    let signal = Notification::new()?;
    let timer = space::create(ObjectType::Timer, 0)?;
    timer_set_notification(timer, signal.0)?;
    let interrupt = Interrupt::of(devices, function, signal)?;
    if interrupt.is_none() {
        Timer::periodic(signal, POLLS_PER_SECOND)?;
    }
    Ok(Wake {
        signal,
        timer,
        interrupt,
    })
}

fn poll<E: Engine>(kind: &str, name: &str, engine: Result<E, UsbError>) -> Result<(), DeviceError> {
    let mut controller = tree::Controller::new(engine.map_err(older::refusal)?);
    let signal = Notification::new()?;
    Timer::periodic(signal, OLDER_POLLS_PER_SECOND)?;
    println!("hxusb: {name}: {kind} with {} ports, polled", controller.ports());
    while controller.is_alive() {
        controller.collect();
        controller.service_ports();
        signal.wait();
    }
    Err(DeviceError::Unresponsive)
}

fn poll_older(devices: &Client, function: &Function, name: &str) -> Result<(), DeviceError> {
    function.enable(devices)?;
    let machine = |offset| Machine::new(devices, function, name, offset);
    match function.class() {
        EHCI_CLASS => poll("EHCI", name, Ehci::start(machine(0)?)),
        _ => poll("OHCI", name, Ohci::start(machine(companion::offset(function))?)),
    }
}

fn run(devices: CPtr, function: Function, name: String) {
    let Ok(devices) = Client::connect(Endpoint(devices)) else {
        println!("hxusb: {name}: cannot reach {USB}");
        return;
    };
    if function.class() != XHCI_CLASS {
        if let Err(e) = poll_older(&devices, &function, &name) {
            println!("hxusb: {name}: {e:?}");
        }
        return;
    }
    let setup = function.enable(&devices).and_then(|()| {
        let mapped = Controller::map(&devices, &function)?;
        wake_for(&devices, &function).map(|wake| (mapped, wake))
    });
    let ((regs, op, runtime, doorbells), wake) = match setup {
        Ok(ready) => ready,
        Err(e) => {
            println!("hxusb: {name}: {e:?}");
            return;
        }
    };
    let interrupts = if wake.interrupt.is_some() { "msi-x" } else { "polled" };
    let mut controller = match Controller::start(regs, (op, runtime, doorbells), wake, Inputs::connect(), name.clone())
    {
        Ok(c) => c,
        Err(e) => {
            println!("hxusb: {name}: cannot start: {e:?}");
            return;
        }
    };
    println!("hxusb: {name}: xHCI with {} ports, {interrupts}", controller.ports);
    loop {
        controller.drain_events();
        controller.service_ports();
        controller.idle();
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(devices) = hxrt::lookup(USB) else {
        println!("hxusb: needs {USB}");
        return 1;
    };
    let Ok(client) = Client::connect(Endpoint(devices)) else {
        println!("hxusb: cannot reach {USB}");
        return 1;
    };
    let controllers = match pci::find_all(&client, is_supported) {
        Ok(c) if !c.is_empty() => c,
        Ok(_) => {
            println!("hxusb: no xHCI, EHCI or OHCI controller");
            return 0;
        }
        Err(e) => {
            println!("hxusb: {e:?}");
            return 1;
        }
    };
    let mut workers = alloc::vec::Vec::new();
    for function in controllers {
        let a = function.address;
        let name = format!("{:02x}:{:02x}.{}", a.bus, a.device, a.function);
        match thread::spawn(move || run(devices, function, name)) {
            Ok(worker) => workers.push(worker),
            Err(e) => println!("hxusb: cannot start a controller thread: {e:?}"),
        }
    }
    for worker in workers {
        worker.join();
    }
    0
}
