#![no_std]
#![no_main]

extern crate alloc;

mod hub;
mod pointer;
mod ps2;
mod virtio;

use alloc::sync::Arc;
use alloc::vec::Vec;

use hxdriver::DeviceError;
use hxdriver::pci::{self, Function};
use hxdriver::wake::{Interrupt, Timer};
use hxproto::input::{Error, KeyEvent, PRESSED, PointerEvent, RELEASED, Server, Service};
use hxproto::input_feed;
use hxproto::transport::Listener;
use hxproto::{Caller, Cap, device};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sync::Mutex;
use hxrt::sys::abi::{CPtr, ObjectType};
use hxrt::sys::invoke::{timer_arm, timer_set_notification};
use hxrt::{println, space, sys, thread};

use hub::{Hub, INTERNAL, Reader, SourceId, Stream};
use pointer::Report;
use virtio::{Device, Kind, NO_VECTOR};

hxrt::main!(main);

const DEVICES: &str = device::INPUT;
const SERVICE: &str = "/svc/input";
const FEED: &str = "/svc/input-feed";
const EV_KEY: u16 = 1;
const POLLS_PER_SECOND: u64 = 100;
const MSIX_VECTOR: u16 = 0;

pub fn deadline_after_ns(ns: u64) -> u64 {
    sys::counter().saturating_add(hxrt::time::ns_to_ticks(ns))
}

type Shared = Arc<Mutex<Hub>>;

struct Input(Shared);

impl Input {
    fn watch<T>(&self, caller: &Caller, signal: Cap, stream: fn(&mut Reader) -> &mut Stream<T>) -> Result<(), Error> {
        match self.0.lock().reader(caller.badge) {
            Ok(reader) => stream(reader).watch(signal),
            Err(e) => {
                if let Cap::Slot(slot) = signal {
                    let _ = space::destroy(slot);
                }
                Err(e)
            }
        }
    }
}

impl Server for Input {
    fn next(&mut self, caller: &Caller) -> Result<Option<KeyEvent>, Error> {
        Ok(self.0.lock().reader(caller.badge)?.keys.events.pop_front())
    }

    fn notify(&mut self, caller: &Caller, signal: Cap) -> Result<(), Error> {
        self.watch(caller, signal, |reader| &mut reader.keys)
    }

    fn pointer(&mut self, caller: &Caller) -> Result<Option<PointerEvent>, Error> {
        Ok(self.0.lock().reader(caller.badge)?.pointer.events.pop_front())
    }

    fn notify_pointer(&mut self, caller: &Caller, signal: Cap) -> Result<(), Error> {
        self.watch(caller, signal, |reader| &mut reader.pointer)
    }

    fn grab(&mut self, caller: &Caller) -> Result<(), Error> {
        self.0.lock().grab(caller.badge)
    }

    fn release(&mut self, caller: &Caller) -> Result<(), Error> {
        self.0.lock().ungrab(caller.badge);
        Ok(())
    }
}

struct Feed {
    hub: Shared,
    wake: Notification,
}

fn source(caller: &Caller, device: u32) -> SourceId {
    SourceId {
        client: caller.badge,
        device,
    }
}

impl input_feed::Server for Feed {
    fn attach(&mut self, caller: &Caller, repeats: bool) -> Result<u32, input_feed::Error> {
        if caller.badge == INTERNAL {
            return Err(input_feed::Error::UnknownDevice);
        }
        self.hub.lock().attach(caller.badge, repeats).map(|id| id.device)
    }

    fn key(&mut self, caller: &Caller, device: u32, code: u16, pressed: bool) -> Result<(), input_feed::Error> {
        let action = if pressed { PRESSED } else { RELEASED };
        self.hub.lock().key(source(caller, device), code, action)?;
        self.wake.signal();
        Ok(())
    }

    fn pointer(&mut self, caller: &Caller, device: u32, event: PointerEvent) -> Result<(), input_feed::Error> {
        self.hub.lock().pointer(source(caller, device), event)
    }

    fn detach(&mut self, caller: &Caller, device: u32) -> Result<(), input_feed::Error> {
        self.hub.lock().detach(source(caller, device))
    }
}

struct Source {
    device: Device,
    id: SourceId,
    report: Option<Report>,
    handler: Option<Interrupt>,
}

impl Source {
    fn drain(&mut self, hub: &Mutex<Hub>) {
        let Self { device, report, id, .. } = self;
        device.drain(|event| match report {
            None => {
                if event.kind == EV_KEY
                    && let Ok(action) = u8::try_from(event.value)
                {
                    let _ = hub.lock().key(*id, event.code, action);
                }
            }
            Some(report) => {
                if let Some(ready) = report.take(event) {
                    let _ = hub.lock().pointer(*id, ready);
                }
            }
        });
        if let Some(handler) = &self.handler {
            handler.ack();
        }
    }
}

fn name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Keyboard => "keyboard",
        Kind::Mouse => "mouse",
        Kind::Tablet { .. } => "tablet",
    }
}

fn open(
    devices: &device::Client,
    function: Function,
    signal: Notification,
    hub: &Mutex<Hub>,
) -> Result<Source, DeviceError> {
    let handler = Interrupt::of(devices, &function, signal)?;
    let vector = if handler.is_some() { MSIX_VECTOR } else { NO_VECTOR };
    let (device, kind) = Device::open(devices, &function, vector)?;
    if device.vector() != vector {
        return Err(DeviceError::Malformed);
    }
    let a = function.address;
    println!(
        "hxinput: virtio {} at {:02x}:{:02x}.{}, {}",
        name(&kind),
        a.bus,
        a.device,
        a.function,
        if handler.is_some() { "msi-x" } else { "polled" }
    );
    let id = hub
        .lock()
        .attach(INTERNAL, matches!(kind, Kind::Keyboard))
        .map_err(|_| DeviceError::Malformed)?;
    Ok(Source {
        device,
        id,
        report: Report::for_kind(kind),
        handler,
    })
}

fn open_all(devices: &device::Client, signal: Notification, hub: &Mutex<Hub>) -> Vec<Source> {
    let Ok(functions) = pci::find_all(devices, |f| f.ids() == (virtio::VENDOR, virtio::INPUT)) else {
        return Vec::new();
    };
    let mut sources = Vec::new();
    for function in functions {
        let a = function.address;
        match open(devices, function, signal, hub) {
            Ok(source) => sources.push(source),
            Err(e) => println!("hxinput: {:02x}:{:02x}.{}: {e:?}", a.bus, a.device, a.function),
        }
    }
    sources
}

fn open_ps2(devices: &device::Client, signal: Notification, hub: &Mutex<Hub>) -> Option<ps2::Controller> {
    match ps2::Controller::open(devices, signal, hub) {
        Ok(controller) => {
            println!("hxinput: ps/2 {}", controller.describe());
            Some(controller)
        }
        Err(DeviceError::NotFound | DeviceError::Refused(device::Error::Unsupported)) => None,
        Err(e) => {
            println!("hxinput: ps/2: {e:?}");
            None
        }
    }
}

fn serve(name: &str, endpoint: CPtr, run: impl FnOnce(Listener) + Send + 'static) -> bool {
    let started = thread::spawn(move || match Listener::new(Endpoint(endpoint)) {
        Ok(listener) => run(listener),
        Err(e) => println!("hxinput: listener: {e:?}"),
    });
    if let Err(e) = started {
        println!("hxinput: cannot serve {name}: {e:?}");
    }
    started.is_ok()
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let (Some(devices), Some(service), Some(feed)) = (hxrt::lookup(DEVICES), hxrt::lookup(SERVICE), hxrt::lookup(FEED))
    else {
        println!("hxinput: needs {DEVICES}, {SERVICE} and {FEED}");
        return 1;
    };
    let Ok(devices) = device::Client::connect(Endpoint(devices)) else {
        println!("hxinput: cannot reach {DEVICES}");
        return 1;
    };
    let (Ok(signal), Ok(hub)) = (Notification::new(), Mutex::new(Hub::new())) else {
        println!("hxinput: cannot create a notification");
        return 1;
    };
    let Ok(repeat_timer) = space::create(ObjectType::Timer, 0) else {
        println!("hxinput: cannot create a timer");
        return 1;
    };
    if timer_set_notification(repeat_timer, signal.0).is_err() {
        println!("hxinput: cannot bind the repeat timer");
        return 1;
    }
    let hub: Shared = Arc::new(hub);
    let mut sources = open_all(&devices, signal, &hub);
    let mut ps2 = open_ps2(&devices, signal, &hub);
    if sources.iter().any(|s| s.handler.is_none()) && Timer::periodic(signal, POLLS_PER_SECOND).is_err() {
        println!("hxinput: cannot poll devices");
        return 1;
    }
    let (readers, feeders) = (hub.clone(), hub.clone());
    let input_up = serve(SERVICE, service, move |mut l| {
        l.serve(&mut Service(Input(readers)), |_| false)
    });
    let feed_up = serve(FEED, feed, move |mut l| {
        l.serve(
            &mut input_feed::Service(Feed {
                hub: feeders,
                wake: signal,
            }),
            |_| false,
        )
    });
    if !input_up || !feed_up {
        return 1;
    }
    loop {
        signal.wait();
        for source in &mut sources {
            source.drain(&hub);
        }
        if let Some(ps2) = &mut ps2 {
            ps2.drain(&hub);
        }
        if let Some(due) = hub.lock().repeat_due(sys::counter()) {
            let _ = timer_arm(repeat_timer, due, 0);
        }
    }
}
