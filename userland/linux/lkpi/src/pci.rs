use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicPtr, Ordering};

use hxdriver::pci::{BAR_COUNT, Function, find_all};
use hxdriver::wake::Interrupt;
use hxdriver::{DeviceError, Mmio};
use hxproto::Cap;
use hxproto::device::Client;
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sync::Mutex;
use hxrt::sys::abi::object::vm;

use crate::{EINVAL, EIO, ENODEV, ENOSPC};

const BARS: usize = BAR_COUNT as usize;
const NAME_BYTES: usize = 32;
const ANY: u32 = 0xffff_ffff;
const CONFIG_BYTES: usize = 256;
const SUBSYSTEM_VENDOR: usize = 0x2c;
const SUBSYSTEM_DEVICE: usize = 0x2e;
const MSI: c_int = 0x05;
const MSIX: c_int = 0x11;
const REVISION: usize = 0x08;
const PREFETCHABLE: u32 = 1 << 3;
const RESOURCE_MEMORY: c_ulong = 0x200;
const RESOURCE_PREFETCH: c_ulong = 0x2000;

#[repr(C)]
pub struct Device {
    name: [c_char; NAME_BYTES],
    data: *mut c_void,
    platform_data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Resource {
    start: u64,
    end: u64,
    flags: c_ulong,
}

#[repr(C)]
pub struct PciDevice {
    vendor: u16,
    device: u16,
    subsystem_vendor: u16,
    subsystem_device: u16,
    class: u32,
    revision: u8,
    irq: c_uint,
    has_msi: bool,
    has_msix: bool,
    resource: [Resource; BARS],
    pub dev: Device,
    function: usize,
}

#[repr(C)]
pub struct PciDeviceId {
    vendor: u32,
    device: u32,
    subsystem_vendor: u32,
    subsystem_device: u32,
    class: u32,
    class_mask: u32,
    data: c_ulong,
}

#[repr(C)]
pub struct PciDriver {
    name: *const c_char,
    ids: *const PciDeviceId,
    probe: Option<unsafe extern "C" fn(*mut PciDevice, *const PciDeviceId) -> c_int>,
    remove: Option<unsafe extern "C" fn(*mut PciDevice)>,
    bound: *mut PciDevice,
}

struct Bus {
    devices: Client,
    functions: Vec<Function>,
    mapped: Mutex<BTreeMap<usize, Mmio>>,
}

static BUS: AtomicPtr<Bus> = AtomicPtr::new(null_mut());

#[derive(Debug)]
pub enum Launch {
    NoDevices,
    Device(DeviceError),
    Kernel(hxrt::sys::abi::Error),
    Refused(c_int),
}

impl From<hxrt::sys::abi::Error> for Launch {
    fn from(e: hxrt::sys::abi::Error) -> Self {
        Self::Kernel(e)
    }
}

pub fn start(service: &str, module: unsafe extern "C" fn() -> c_int) -> Result<(), Launch> {
    let service = hxrt::lookup(service).ok_or(Launch::NoDevices)?;
    let devices = Client::connect(Endpoint(service)).map_err(|_| Launch::NoDevices)?;
    let functions = find_all(&devices, |_| true).map_err(Launch::Device)?;
    let bus = Box::new(Bus {
        devices,
        functions,
        mapped: Mutex::new(BTreeMap::new())?,
    });
    BUS.store(Box::into_raw(bus), Ordering::Release);
    crate::parking::open()?;
    crate::timers::open()?;
    crate::work::open()?;
    crate::dma::open()?;
    crate::interrupt::open()?;
    match unsafe { module() } {
        0 => Ok(()),
        error => Err(Launch::Refused(error)),
    }
}

fn bus() -> Option<&'static Bus> {
    unsafe { BUS.load(Ordering::Acquire).as_ref() }
}

fn function(device: *const PciDevice) -> Option<(&'static Bus, &'static Function)> {
    let bus = bus()?;
    let index = unsafe { device.as_ref() }?.function;
    Some((bus, bus.functions.get(index)?))
}

pub fn interrupt(number: c_uint, signal: Notification) -> Option<Interrupt> {
    let bus = bus()?;
    let function = bus.functions.get(usize::try_from(number).ok()?.checked_sub(1)?)?;
    Interrupt::of(&bus.devices, function, signal).ok().flatten()
}

impl Bus {
    fn has_page(&self, function: &Function, bar: u8, page: u32) -> bool {
        match self.devices.page(function.index(), bar, page) {
            Ok(Cap::Slot(frame)) => {
                let _ = space::destroy(frame);
                true
            }
            _ => false,
        }
    }

    fn pages(&self, function: &Function, bar: u8) -> u32 {
        let has = |page: u32| self.has_page(function, bar, page);
        if !has(0) {
            return 0;
        }
        let mut pages = 1;
        while pages < u32::MAX / 2 && has(pages) {
            pages *= 2;
        }
        pages
    }

    fn resource(&self, function: &Function, bar: u8) -> Resource {
        let Ok(start) = function.bar(bar) else {
            return Resource::default();
        };
        let pages = self.pages(function, bar);
        if pages == 0 {
            return Resource::default();
        }
        let shape: u32 = function.read(hxdriver::pci::Config::bar_register(bar));
        let prefetch = if shape & PREFETCHABLE != 0 {
            RESOURCE_PREFETCH
        } else {
            0
        };
        Resource {
            start,
            end: start + u64::from(pages) * PAGE_SIZE as u64 - 1,
            flags: RESOURCE_MEMORY | prefetch,
        }
    }

    fn describe(&self, index: usize, function: &Function) -> PciDevice {
        let (vendor, device) = function.ids();
        let mut resource = [Resource::default(); BARS];
        let mut bar = 0;
        while bar < BAR_COUNT {
            resource[usize::from(bar)] = self.resource(function, bar);
            bar += if function.is_wide(bar) { 2 } else { 1 };
        }
        let place = function.address;
        let text = alloc::format!("0000:{:02x}:{:02x}.{}", place.bus, place.device, place.function);
        let mut name = [0; NAME_BYTES];
        for (out, byte) in name.iter_mut().zip(text.bytes()).take(NAME_BYTES - 1) {
            *out = byte as c_char;
        }
        PciDevice {
            vendor,
            device,
            subsystem_vendor: function.read(SUBSYSTEM_VENDOR),
            subsystem_device: function.read(SUBSYSTEM_DEVICE),
            class: function.class(),
            revision: function.read(REVISION),
            irq: index as c_uint + 1,
            has_msi: false,
            has_msix: false,
            resource,
            dev: Device {
                name,
                data: null_mut(),
                platform_data: null_mut(),
            },
            function: index,
        }
    }
}

fn matches(id: &PciDeviceId, function: &Function) -> bool {
    let (vendor, device) = function.ids();
    let is = |wanted: u32, found: u16| wanted == ANY || wanted == u32::from(found);
    is(id.vendor, vendor)
        && is(id.device, device)
        && is(id.subsystem_vendor, function.read(SUBSYSTEM_VENDOR))
        && is(id.subsystem_device, function.read(SUBSYSTEM_DEVICE))
        && (id.class ^ function.class()) & id.class_mask == 0
}

unsafe fn matching(ids: *const PciDeviceId, function: &Function) -> *const PciDeviceId {
    let mut id = ids;
    while let Some(entry) = unsafe { id.as_ref() } {
        if (entry.vendor, entry.device, entry.class_mask) == (0, 0, 0) {
            break;
        }
        if matches(entry, function) {
            return id;
        }
        id = unsafe { id.add(1) };
    }
    null()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pci_register_driver(driver: *mut PciDriver) -> c_int {
    let (Some(bus), Some(driver)) = (bus(), unsafe { driver.as_mut() }) else {
        return -EINVAL;
    };
    for (index, function) in bus.functions.iter().enumerate() {
        let id = unsafe { matching(driver.ids, function) };
        let Some(probe) = driver.probe.filter(|_| !id.is_null()) else {
            continue;
        };
        let device = Box::into_raw(Box::new(bus.describe(index, function)));
        match unsafe { probe(device, id) } {
            0 => {
                driver.bound = device;
                return 0;
            }
            error => {
                println!("hxlkpi: the driver refused the device: {error}");
                drop(unsafe { Box::from_raw(device) });
            }
        }
    }
    -ENODEV
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pci_unregister_driver(driver: *mut PciDriver) {
    let Some(driver) = (unsafe { driver.as_mut() }) else {
        return;
    };
    let device = core::mem::take(&mut driver.bound);
    if device.is_null() {
        return;
    }
    if let Some(remove) = driver.remove {
        unsafe { remove(device) };
    }
    drop(unsafe { Box::from_raw(device) });
}

#[unsafe(no_mangle)]
pub extern "C" fn pci_enable_device(device: *mut PciDevice) -> c_int {
    let enabled = function(device).map(|(bus, function)| function.enable(&bus.devices));
    if matches!(enabled, Some(Ok(()))) { 0 } else { -EIO }
}

unsafe fn read_config<T: Copy>(
    device: *const PciDevice,
    at: c_int,
    out: *mut T,
    read: impl FnOnce(&Function, usize) -> T,
) -> c_int {
    let at = usize::try_from(at).unwrap_or(CONFIG_BYTES);
    let Some((_, function)) = function(device).filter(|_| at + size_of::<T>() <= CONFIG_BYTES) else {
        return -EINVAL;
    };
    unsafe { out.write(read(function, at)) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pci_read_config_byte(device: *const PciDevice, at: c_int, out: *mut u8) -> c_int {
    unsafe { read_config(device, at, out, Function::read) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pci_read_config_word(device: *const PciDevice, at: c_int, out: *mut u16) -> c_int {
    unsafe { read_config(device, at, out, Function::read) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pci_read_config_dword(device: *const PciDevice, at: c_int, out: *mut u32) -> c_int {
    unsafe { read_config(device, at, out, Function::read) }
}

fn capability(device: *const PciDevice, kind: c_int, after: usize) -> u8 {
    let found = function(device).and_then(|(_, function)| {
        let mut places = function.capabilities().skip_while(|&(_, at)| after != 0 && at != after);
        let skipped = usize::from(after != 0);
        places
            .by_ref()
            .skip(skipped)
            .find(|&(id, _)| c_int::from(id) == kind)
            .map(|(_, at)| at as u8)
    });
    found.unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pci_find_capability(device: *mut PciDevice, kind: c_int) -> u8 {
    capability(device, kind, 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pci_find_next_capability(device: *mut PciDevice, after: u8, kind: c_int) -> u8 {
    capability(device, kind, after.into())
}

fn map(device: *const PciDevice, bar: c_int, offset: u64, most: usize, attributes: usize) -> *mut c_void {
    let mapped = function(device).and_then(|(bus, function)| {
        let bar = u8::try_from(bar).ok()?;
        let resource = unsafe { device.as_ref() }?.resource.get(usize::from(bar))?;
        let whole = (resource.end + 1).checked_sub(resource.start.max(1))?;
        let left = usize::try_from(whole.checked_sub(offset)?).ok()?;
        let length = if most == 0 { left } else { most.min(left) };
        let at = resource.start % PAGE_SIZE as u64 + offset;
        let page = |page| Ok(bus.devices.page(function.index(), bar, page)?);
        let mmio = Mmio::map(at, length, attributes, page).ok()?;
        let start = mmio.start();
        bus.mapped.lock().insert(start, mmio);
        Some(start)
    });
    mapped.map_or(null_mut(), |start| start as *mut c_void)
}

#[unsafe(no_mangle)]
pub extern "C" fn pci_iomap_range(device: *mut PciDevice, bar: c_int, offset: c_ulong, most: c_ulong) -> *mut c_void {
    map(device, bar, offset, most as usize, 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pci_iomap_wc(device: *mut PciDevice, bar: c_int, most: c_ulong) -> *mut c_void {
    map(device, bar, 0, most as usize, vm::ATTR_WRITE_COMBINE)
}

#[unsafe(no_mangle)]
pub extern "C" fn iounmap(memory: *mut c_void) {
    let mapped = bus().and_then(|bus| bus.mapped.lock().remove(&(memory as usize)));
    drop(mapped);
}

#[unsafe(no_mangle)]
pub extern "C" fn pci_alloc_irq_vectors(device: *mut PciDevice, least: c_uint, _: c_uint, _: c_uint) -> c_int {
    let has = |kind| capability(device, kind, 0) != 0;
    let Some(shared) = (unsafe { device.as_mut() }).filter(|_| least <= 1) else {
        return -ENOSPC;
    };
    shared.has_msix = has(MSIX);
    shared.has_msi = !shared.has_msix && has(MSI);
    if shared.has_msix || shared.has_msi { 1 } else { -ENOSPC }
}

#[unsafe(no_mangle)]
pub extern "C" fn pci_irq_vector(device: *mut PciDevice, index: c_uint) -> c_int {
    match unsafe { device.as_ref() }.filter(|_| index == 0) {
        Some(device) => device.irq.cast_signed(),
        None => -EINVAL,
    }
}
