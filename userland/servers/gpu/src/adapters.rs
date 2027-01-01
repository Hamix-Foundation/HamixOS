use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use hxdriver::{Mmio, firmware, pci};
use hxproto::gpu_info::{Error, NAME_BYTES, SERVICE, Server, Service};
use hxproto::transport::Listener;
use hxproto::{Bytes, Caller, device};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::{println, thread, time};

const DISPLAY_CLASS: u32 = 0x03;
const INTEL: u16 = 0x8086;

const REGISTERS_BAR: u8 = 0;
const RING_BYTES: usize = 0x1000;
const RINGS: [u64; 4] = [0x2000, 0x1_2000, 0x1_a000, 0x2_2000];
const RING_TAIL: usize = 0x30;
const RING_HEAD: usize = 0x34;
const RING_CONTROL: usize = 0x3c;
const RING_IS_ON: u32 = 1;
const RING_PLACE: u32 = 0x1f_fff8;

const SAMPLE_NS: u64 = 20_000_000;
const SAMPLES_KEPT: u32 = 50;
const PERMILLE: u32 = 1000;
const INTEREST_NS: u64 = 5 * time::NANOS_PER_SECOND;

const QEMU_STANDARD_VGA: (u16, u16) = (0x1234, 0x1111);

fn name_of(ids: &str, adapter: (u16, u16)) -> String {
    if adapter == QEMU_STANDARD_VGA {
        return String::from("QEMU Standard VGA");
    }
    hxpci_names::find(ids, adapter).unwrap_or_else(|| {
        let (vendor, device) = adapter;
        alloc::format!("Graphics [{vendor:04x}:{device:04x}]")
    })
}

struct Rings(Vec<Mmio>);

impl Rings {
    fn open(devices: &device::Client, function: &pci::Function) -> Option<Self> {
        if function.ids().0 != INTEL {
            return None;
        }
        let open = |&at: &u64| Mmio::bar(devices, function, REGISTERS_BAR, at, RING_BYTES).ok();
        RINGS.iter().map(open).collect::<Option<Vec<_>>>().map(Self)
    }

    fn is_busy(&self) -> bool {
        self.0.iter().any(|ring| {
            let place = |at: usize| ring.read::<u32>(at) & RING_PLACE;
            let is_on = ring.read::<u32>(RING_CONTROL) & RING_IS_ON != 0;
            is_on && place(RING_HEAD) != place(RING_TAIL)
        })
    }
}

struct Gauge {
    wanted_at: AtomicU64,
    permille: AtomicU32,
    call: Notification,
}

impl Gauge {
    fn start(rings: Rings) -> Option<Arc<Self>> {
        let gauge = Arc::new(Self {
            wanted_at: AtomicU64::new(0),
            permille: AtomicU32::new(0),
            call: Notification::new().ok()?,
        });
        let shared = gauge.clone();
        thread::spawn(move || shared.follow(&rings)).ok()?;
        Some(gauge)
    }

    fn follow(&self, rings: &Rings) {
        loop {
            self.call.wait();
            while time::monotonic_ns().saturating_sub(self.wanted_at.load(Ordering::Relaxed)) < INTEREST_NS {
                let mut busy = 0;
                for _ in 0..SAMPLES_KEPT {
                    busy += u32::from(rings.is_busy());
                    let _ = time::sleep_ns(SAMPLE_NS);
                }
                self.permille.store(busy * PERMILLE / SAMPLES_KEPT, Ordering::Relaxed);
            }
        }
    }

    fn permille(&self) -> u16 {
        self.wanted_at.store(time::monotonic_ns(), Ordering::Relaxed);
        self.call.signal();
        self.permille.load(Ordering::Relaxed) as u16
    }
}

struct Adapter {
    ids: (u16, u16),
    name: String,
    gauge: Option<Arc<Gauge>>,
}

pub struct Adapters(Vec<Adapter>);

impl Adapters {
    pub fn find(devices: &device::Client) -> Self {
        let functions = pci::find_all(devices, |f| f.class() >> 16 == DISPLAY_CLASS).unwrap_or_default();
        let describe = |function: &pci::Function| Adapter {
            ids: function.ids(),
            name: String::new(),
            gauge: Rings::open(devices, function).and_then(Gauge::start),
        };
        Self(functions.iter().map(describe).collect())
    }

    fn learn_names(&mut self) {
        let list = firmware::stored(hxpci_names::PATH).unwrap_or_default();
        let ids = core::str::from_utf8(&list).unwrap_or_default();
        for adapter in &mut self.0 {
            adapter.name = name_of(ids, adapter.ids);
            println!("hxgpu: adapter {}", adapter.name);
        }
    }

    pub fn serve(mut self) {
        let Some(service) = hxrt::lookup(SERVICE).map(Endpoint) else {
            return;
        };
        let served = thread::spawn(move || {
            self.learn_names();
            match Listener::new(service) {
                Ok(mut listener) => listener.serve(&mut Service(self), |_| false),
                Err(e) => println!("hxgpu: {SERVICE}: {e:?}"),
            }
        });
        if let Err(e) = served {
            println!("hxgpu: cannot serve {SERVICE}: {e:?}");
        }
    }

    fn adapter(&self, index: u8) -> Result<&Adapter, Error> {
        self.0.get(usize::from(index)).ok_or(Error::NotFound)
    }
}

impl Server for Adapters {
    fn count(&mut self, _: &Caller) -> Result<u8, Error> {
        Ok(u8::try_from(self.0.len()).unwrap_or(u8::MAX))
    }

    fn name(&mut self, _: &Caller, index: u8) -> Result<Bytes<NAME_BYTES>, Error> {
        let name = self.adapter(index)?.name.as_bytes();
        let kept = &name[..name.len().min(NAME_BYTES)];
        Bytes::from_slice(kept).ok_or(Error::Unsupported)
    }

    fn load(&mut self, _: &Caller, index: u8) -> Result<u16, Error> {
        let gauge = self.adapter(index)?.gauge.as_ref();
        gauge.map(|gauge| gauge.permille()).ok_or(Error::Unsupported)
    }
}
