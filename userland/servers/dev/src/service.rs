use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::device::{Address, CONFIG_BYTES, Error, PS2_COMMAND, PS2_DATA, Server};
use hxproto::platform::{Client, Framebuffer, RTC_CMOS, Rtc, WallClock};
use hxproto::{Bytes, Caller, Cap};
use hxrt::println;
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sync::Mutex;
use hxrt::sys::abi::{CPtr, Error as KernelError, ObjectType};
use hxrt::sys::invoke::io_device_attach;

use crate::class::Class;
use crate::function::{self, Function, refusal};
use crate::onboard::{self, Onboard};

const PAGE: u64 = PAGE_SIZE as u64;
const CMOS_INDEX: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;
const KEYBOARD_LINE: u8 = 1;
const POINTER_LINE: u8 = 12;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Legacy {
    Port(u16),
    Line(u8),
}

pub struct Devices {
    platform: Client,
    functions: Vec<Function>,
    onboard: Vec<Onboard>,
    pages: BTreeMap<u64, CPtr>,
    screen: Option<Framebuffer>,
    rtc_ports: Option<CPtr>,
    legacy: BTreeMap<Legacy, CPtr>,
    io_spaces: Vec<(Class, CPtr)>,
}

impl Devices {
    pub fn discover(platform: Client) -> Self {
        let functions = match platform.pci_host() {
            Ok(host) => function::find_all(&platform, &host).unwrap_or_else(|e| {
                println!("hxdev: cannot list PCI devices: {e:?}");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self {
            onboard: onboard::find(&platform),
            platform,
            functions,
            pages: BTreeMap::new(),
            screen: None,
            rtc_ports: None,
            legacy: BTreeMap::new(),
            io_spaces: Vec::new(),
        }
    }

    pub fn count(&self) -> usize {
        self.functions.iter().filter(|f| f.class.is_some()).count()
    }

    pub fn count_onboard(&self) -> usize {
        self.onboard.len()
    }

    fn functions_of(&self, class: Class) -> usize {
        self.functions.iter().filter(|f| f.class == Some(class)).count()
    }

    fn onboard(&self, class: Class, index: u32) -> Option<&Onboard> {
        let after = (index as usize).checked_sub(self.functions_of(class))?;
        self.onboard.iter().filter(|o| o.class() == class).nth(after)
    }

    fn position(&self, class: Class, index: u32) -> Result<usize, Error> {
        self.functions
            .iter()
            .enumerate()
            .filter(|(_, f)| f.class == Some(class))
            .nth(index as usize)
            .map(|(at, _)| at)
            .ok_or(Error::Absent)
    }

    fn forward_to(&self, at: usize) {
        core::iter::successors(self.functions[at].upstream, |&bridge| self.functions[bridge].upstream)
            .for_each(|bridge| self.functions[bridge].forward());
    }

    fn io_space(&mut self, class: Class) -> Result<Option<CPtr>, Error> {
        if let Some(&(_, space)) = self.io_spaces.iter().find(|&&(owner, _)| owner == class) {
            return Ok(Some(space));
        }
        self.io_spaces.try_reserve(1).map_err(|_| Error::NoMemory)?;
        match space::create(ObjectType::IoSpace, 0) {
            Ok(space) => {
                self.io_spaces.push((class, space));
                println!("hxdev: {}: DMA is confined to an IoSpace", class.name());
                Ok(Some(space))
            }
            Err(KernelError::IllegalOperation) => Ok(None),
            Err(_) => Err(Error::NoMemory),
        }
    }

    fn confine(&mut self, class: Class, at: usize) -> Result<(), Error> {
        let Some(space) = self.io_space(class)? else {
            return Ok(());
        };
        let requester = self.functions[at].requester();
        let Cap::Slot(device) = self.platform.io_device(requester).map_err(refusal)? else {
            return Err(Error::Malformed);
        };
        let attached = io_device_attach(device, space);
        let _ = space::destroy(device);
        attached.map_err(|_| Error::Denied)
    }

    fn enable(&mut self, class: Class, index: u32) -> Result<(), Error> {
        if let Some(controller) = self.onboard(class, index) {
            return controller.start(&self.platform);
        }
        let at = self.position(class, index)?;
        self.confine(class, at)?;
        self.forward_to(at);
        self.functions[at].enable();
        self.functions[at].take_from_firmware(&self.platform)
    }

    fn interrupt(&mut self, class: Class, index: u32) -> Result<Cap, Error> {
        if self.onboard(class, index).is_some() {
            return Err(Error::Unsupported);
        }
        let at = self.position(class, index)?;
        self.forward_to(at);
        self.functions[at].interrupt(&self.platform).map(Cap::Slot)
    }

    fn frame(&mut self, page: u64) -> Result<Cap, Error> {
        if let Some(&frame) = self.pages.get(&page) {
            return Ok(Cap::Slot(frame));
        }
        let Cap::Slot(frame) = self.platform.device_page(page).map_err(refusal)? else {
            return Err(Error::Malformed);
        };
        self.pages.insert(page, frame);
        Ok(Cap::Slot(frame))
    }

    fn bar_page(&mut self, class: Class, index: u32, bar: u8, page: u32) -> Result<Cap, Error> {
        if let Some(controller) = self.onboard(class, index) {
            let registers = controller.registers();
            return match (bar, page) {
                (0, 0) => self.frame(registers),
                _ => Err(Error::Denied),
            };
        }
        let at = self.position(class, index)?;
        let page = self.functions[at].owned_page(bar, page)?;
        let shared = self
            .functions
            .iter()
            .enumerate()
            .any(|(other, f)| other != at && f.begins_in(page));
        match shared {
            true => Err(Error::Denied),
            false => self.frame(page),
        }
    }

    fn screen(&mut self) -> Result<Framebuffer, Error> {
        if let Some(screen) = self.screen {
            return Ok(screen);
        }
        let screen = self.platform.framebuffer().map_err(refusal)?;
        self.screen = Some(screen);
        Ok(screen)
    }

    fn screen_page(&mut self, index: u32) -> Result<Cap, Error> {
        let screen = self.screen()?;
        let end = screen.base.checked_add(screen.size).ok_or(Error::Malformed)?;
        let page = (screen.base & !(PAGE - 1))
            .checked_add(u64::from(index) * PAGE)
            .filter(|&page| page < end)
            .ok_or(Error::Denied)?;
        self.frame(page)
    }

    fn legacy(&mut self, wanted: Legacy) -> Result<Cap, Error> {
        if let Some(&issued) = self.legacy.get(&wanted) {
            return Ok(Cap::Slot(issued));
        }
        let issued = match wanted {
            Legacy::Port(port) => self.platform.io_ports(port, port),
            Legacy::Line(line) => self.platform.isa_interrupt(line),
        };
        let Cap::Slot(issued) = issued.map_err(refusal)? else {
            return Err(Error::Malformed);
        };
        self.legacy.insert(wanted, issued);
        Ok(Cap::Slot(issued))
    }

    fn rtc_page(&mut self) -> Result<Cap, Error> {
        let rtc = self.platform.rtc().map_err(refusal)?;
        match rtc.kind {
            RTC_CMOS => Err(Error::Absent),
            _ => self.frame(rtc.base & !(PAGE - 1)),
        }
    }

    fn rtc_ports(&mut self) -> Result<Cap, Error> {
        if let Some(ports) = self.rtc_ports {
            return Ok(Cap::Slot(ports));
        }
        if self.platform.rtc().map_err(refusal)?.kind != RTC_CMOS {
            return Err(Error::Absent);
        }
        let Cap::Slot(ports) = self.platform.io_ports(CMOS_INDEX, CMOS_DATA).map_err(refusal)? else {
            return Err(Error::Malformed);
        };
        self.rtc_ports = Some(ports);
        Ok(Cap::Slot(ports))
    }
}

pub struct Door {
    pub class: Class,
    pub devices: Arc<Mutex<Devices>>,
}

impl Door {
    fn only(&self, class: Class) -> Result<(), Error> {
        match self.class == class {
            true => Ok(()),
            false => Err(Error::Absent),
        }
    }

    fn describe<T>(
        &self,
        index: u32,
        of_onboard: impl FnOnce(&Onboard) -> T,
        of_function: impl FnOnce(&Function) -> T,
    ) -> Result<T, Error> {
        let devices = self.devices.lock();
        if let Some(controller) = devices.onboard(self.class, index) {
            return Ok(of_onboard(controller));
        }
        let at = devices.position(self.class, index)?;
        Ok(of_function(&devices.functions[at]))
    }
}

impl Server for Door {
    fn functions(&mut self, _: &Caller) -> Result<u32, Error> {
        let devices = self.devices.lock();
        let onboard = devices.onboard.iter().filter(|o| o.class() == self.class).count();
        Ok((devices.functions_of(self.class) + onboard) as u32)
    }

    fn address(&mut self, _: &Caller, function: u32) -> Result<Address, Error> {
        self.describe(function, Onboard::address, |f| f.address)
    }

    fn config(&mut self, _: &Caller, function: u32) -> Result<Bytes<CONFIG_BYTES>, Error> {
        self.describe(function, Onboard::config_bytes, Function::config_bytes)
    }

    fn enable(&mut self, _: &Caller, function: u32) -> Result<(), Error> {
        self.devices.lock().enable(self.class, function)
    }

    fn page(&mut self, _: &Caller, function: u32, bar: u8, index: u32) -> Result<Cap, Error> {
        self.devices.lock().bar_page(self.class, function, bar, index)
    }

    fn interrupt(&mut self, _: &Caller, function: u32) -> Result<Cap, Error> {
        self.devices.lock().interrupt(self.class, function)
    }

    fn framebuffer(&mut self, _: &Caller) -> Result<Framebuffer, Error> {
        self.only(Class::Display)?;
        self.devices.lock().screen()
    }

    fn screen_page(&mut self, _: &Caller, index: u32) -> Result<Cap, Error> {
        self.only(Class::Display)?;
        self.devices.lock().screen_page(index)
    }

    fn rtc(&mut self, _: &Caller) -> Result<Rtc, Error> {
        self.only(Class::Clock)?;
        self.devices.lock().platform.rtc().map_err(refusal)
    }

    fn rtc_page(&mut self, _: &Caller) -> Result<Cap, Error> {
        self.only(Class::Clock)?;
        self.devices.lock().rtc_page()
    }

    fn rtc_ports(&mut self, _: &Caller) -> Result<Cap, Error> {
        self.only(Class::Clock)?;
        self.devices.lock().rtc_ports()
    }

    fn wall_clock(&mut self, _: &Caller) -> Result<WallClock, Error> {
        self.only(Class::Clock)?;
        self.devices.lock().platform.wall_clock().map_err(refusal)
    }

    fn ps2_port(&mut self, _: &Caller, port: u16) -> Result<Cap, Error> {
        self.only(Class::Input)?;
        match port {
            PS2_DATA | PS2_COMMAND => self.devices.lock().legacy(Legacy::Port(port)),
            _ => Err(Error::Denied),
        }
    }

    fn ps2_interrupt(&mut self, _: &Caller, of_pointer: bool) -> Result<Cap, Error> {
        self.only(Class::Input)?;
        let line = if of_pointer { POINTER_LINE } else { KEYBOARD_LINE };
        self.devices.lock().legacy(Legacy::Line(line))
    }

    fn io_space(&mut self, _: &Caller) -> Result<Cap, Error> {
        self.devices
            .lock()
            .io_space(self.class)?
            .map(Cap::Slot)
            .ok_or(Error::Unsupported)
    }

    fn splash(&mut self, _: &Caller) -> Result<u8, Error> {
        self.only(Class::Console)?;
        self.devices.lock().platform.splash().map_err(refusal)
    }
}
