use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use hxaml::{Battery, Error, Fixed, Header, Interpreter, NodeId, Value, ports_of, soft_off, tables_of_root};
use hxproto::battery::{BATTERIES_MAX, Supply};
use hxproto::platform;
use hxrt::{println, time};

use crate::hardware::{Controller, Hardware};

const HEADER_BYTES: usize = 36;
const LARGEST_TABLE: usize = 4 << 20;
const ROOT_POINTER: &[u8] = b"RSD PTR ";
const ROOT_POINTER_BYTES: usize = 36;
const CONTROL_ENABLED: u32 = 1;
const SLEEP_ENABLE: u32 = 1 << 13;
const SLEEP_KIND_SHIFT: u32 = 10;
const SLEEP_KIND_MASK: u32 = 0b111 << SLEEP_KIND_SHIFT;
const POWER_BUTTON: u32 = 1 << 8;
const EVENT_ENABLE_OFFSET: u16 = 2;
const ENABLE_WAIT_NS: u64 = 3_000_000_000;
const ENABLE_NAP_NS: u64 = 1_000_000;
const SOFT_OFF_WAIT_NS: u64 = 2_000_000_000;
const CONTROLLER_SPACE: u64 = 3;
const USUAL_CONTROLLER: Controller = Controller {
    data: 0x62,
    command: 0x66,
};
const EVENTS_AT_ONCE: usize = 16;
const SOFT_OFF: u64 = 5;

const BATTERY: &str = "PNP0C0A";
const ADAPTER: &str = "ACPI0003";
const LID: &str = "PNP0C0D";
const EMBEDDED_CONTROLLER: &str = "PNP0C09";

pub struct Firmware {
    machine: Interpreter<Hardware>,
    fixed: Fixed,
    batteries: Vec<NodeId>,
    adapter: Option<NodeId>,
    lid: Option<NodeId>,
    controller: Option<NodeId>,
    presses: u32,
}

fn table(hardware: &mut Hardware, address: u64) -> Result<Vec<u8>, Error> {
    let header = Header::read(&hardware.bytes(address, HEADER_BYTES)?)?;
    if header.length > LARGEST_TABLE {
        return Err(Error::TooLarge);
    }
    let bytes = hardware.bytes(address, header.length)?;
    match bytes.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)) {
        0 => Ok(bytes),
        _ => Err(Error::Refused),
    }
}

fn tables(hardware: &mut Hardware) -> Result<Vec<Vec<u8>>, Error> {
    let pointer = hardware.acpi_root().ok_or(Error::NotFound)?;
    let pointer = hardware.bytes(pointer, ROOT_POINTER_BYTES)?;
    if !pointer.starts_with(ROOT_POINTER) {
        return Err(Error::BadName);
    }
    let number = |at: usize, bytes: usize| {
        let bytes = pointer.get(at..at + bytes).unwrap_or_default();
        bytes.iter().rev().fold(0, |all, &byte| all << 8 | u64::from(byte))
    };
    let root = match (pointer[15] >= 2, number(24, 8)) {
        (true, wide) if wide != 0 => wide,
        _ => number(16, 4),
    };
    let root = table(hardware, root)?;
    let listed = tables_of_root(&root).into_iter();
    Ok(listed.filter_map(|address| table(hardware, address).ok()).collect())
}

fn identity(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        value => value.as_integer().map_or_else(String::new, |id| {
            let id = (id as u32).swap_bytes();
            let letter = |shift: u32| char::from((id >> shift & 0x1f) as u8 + b'@');
            format!("{}{}{}{:04X}", letter(26), letter(21), letter(16), id & 0xffff)
        }),
    }
}

impl Firmware {
    pub fn load(platform: platform::Client) -> Result<Self, Error> {
        let mut hardware = Hardware::new(platform);
        let tables = tables(&mut hardware)?;
        let fixed = tables.iter().find(|table| table.starts_with(b"FACP"));
        let fixed = Fixed::read(fixed.ok_or(Error::NotFound)?);
        let main = table(&mut hardware, fixed.dsdt)?;
        let mut firmware = Self {
            machine: Interpreter::new(hardware),
            fixed,
            batteries: Vec::new(),
            adapter: None,
            lid: None,
            controller: None,
            presses: 0,
        };
        firmware.enable();
        let secondary = tables.iter().filter(|table| table.starts_with(b"SSDT"));
        for table in core::iter::once(&main).chain(secondary) {
            if let Err(e) = firmware.machine.load(table) {
                println!("hxacpi: a table of {} bytes is loaded in part: {e:?}", table.len());
            }
        }
        firmware.start();
        firmware.allow_button();
        Ok(firmware)
    }

    fn control(&mut self) -> Option<u32> {
        match self.fixed.control {
            0 => None,
            port => self.machine.host.port_read(port, 2).ok(),
        }
    }

    fn enable(&mut self) {
        let Fixed {
            smi_command,
            acpi_enable,
            ..
        } = self.fixed;
        let is_on = |control: Option<u32>| control.is_none_or(|control| control & CONTROL_ENABLED != 0);
        if is_on(self.control()) || smi_command == 0 || acpi_enable == 0 {
            return;
        }
        if self
            .machine
            .host
            .port_write(smi_command, 1, acpi_enable.into())
            .is_err()
        {
            println!("hxacpi: the firmware cannot be asked for ACPI mode");
            return;
        }
        let deadline = time::monotonic_ns() + ENABLE_WAIT_NS;
        while !is_on(self.control()) {
            if time::monotonic_ns() > deadline {
                println!("hxacpi: the firmware did not switch to ACPI mode");
                return;
            }
            let _ = time::sleep_ns(ENABLE_NAP_NS);
        }
    }

    fn ask(&mut self, node: NodeId, method: &str) -> Option<Value> {
        self.machine.child(node, method)?;
        self.machine.call(node, method, Vec::new()).ok()
    }

    fn is_there(&mut self, node: NodeId) -> bool {
        self.ask(node, "_STA")
            .and_then(|status| status.as_integer())
            .is_none_or(|status| status & 0b1001 != 0)
    }

    fn start(&mut self) {
        let devices = self.machine.devices();
        let mut named = Vec::new();
        for &device in &devices {
            if let Some(id) = self.ask(device, "_HID") {
                named.push((device, identity(&id)));
            }
        }
        let all = |wanted: &str| -> Vec<NodeId> {
            let matching = named.iter().filter(|(_, id)| id == wanted);
            matching.map(|&(device, _)| device).collect()
        };
        if let Some(&controller) = all(EMBEDDED_CONTROLLER).first() {
            self.connect_controller(controller);
        }
        if let Some(system) = self.machine.find("\\_SB") {
            self.ask(system, "_INI");
        }
        for &device in &devices {
            if self.machine.child(device, "_INI").is_some() && self.is_there(device) {
                self.ask(device, "_INI");
            }
        }
        self.batteries = all(BATTERY);
        self.batteries.truncate(BATTERIES_MAX.into());
        self.adapter = all(ADAPTER).first().copied();
        self.lid = all(LID).first().copied();
        println!(
            "hxacpi: {} devices, {} battery bays, adapter {}, lid {}",
            devices.len(),
            self.batteries.len(),
            self.adapter.is_some(),
            self.lid.is_some()
        );
    }

    fn connect_controller(&mut self, node: NodeId) {
        let resources = self.ask(node, "_CRS").and_then(|resources| match resources {
            Value::Buffer(bytes) => Some(ports_of(&bytes.borrow())),
            _ => None,
        });
        let controller = match resources.as_deref() {
            Some(&[data, command, ..]) => Controller { data, command },
            _ => USUAL_CONTROLLER,
        };
        self.machine.host.controller = Some(controller);
        self.controller = Some(node);
        if self.machine.child(node, "_REG").is_some() {
            let connected = vec![Value::Integer(CONTROLLER_SPACE), Value::Integer(1)];
            if let Err(e) = self.machine.call(node, "_REG", connected) {
                println!("hxacpi: the embedded controller is not connected: {e:?}");
            }
        }
    }

    pub fn is_worth_watching(&self) -> bool {
        self.fixed.event != 0 || self.controller.is_some() || !self.batteries.is_empty()
    }

    pub fn follow_events(&mut self) -> bool {
        let mut has_news = self.follow_button();
        for _ in 0..EVENTS_AT_ONCE {
            let Some((event, node)) = self.machine.host.controller_event().zip(self.controller) else {
                break;
            };
            self.ask(node, &format!("_Q{event:02X}"));
            has_news = true;
        }
        self.machine.take_notices();
        has_news
    }

    fn allow_button(&mut self) {
        let status = self.fixed.event;
        let Some(enable) = status.checked_add(EVENT_ENABLE_OFFSET).filter(|_| status != 0) else {
            return;
        };
        let host = &mut self.machine.host;
        let allowed = host.port_read(enable, 2).and_then(|events| {
            host.port_write(status, 2, POWER_BUTTON)?;
            host.port_write(enable, 2, events | POWER_BUTTON)
        });
        if let Err(e) = allowed {
            println!("hxacpi: the power button cannot be followed: {e:?}");
        }
    }

    fn follow_button(&mut self) -> bool {
        let port = self.fixed.event;
        if port == 0 {
            return false;
        }
        let status = self.machine.host.port_read(port, 2).unwrap_or(0);
        if status == u32::from(u16::MAX) || status & POWER_BUTTON == 0 {
            return false;
        }
        let _ = self.machine.host.port_write(port, 2, POWER_BUTTON);
        self.presses = self.presses.wrapping_add(1);
        println!("hxacpi: the power button is pressed");
        true
    }

    fn number(&mut self, node: Option<NodeId>, method: &str) -> Option<u64> {
        self.ask(node?, method)?.as_integer()
    }

    pub fn batteries(&mut self) -> Vec<Battery> {
        let bays = self.batteries.clone();
        let read = |bay| match Battery::read(&mut self.machine, bay) {
            Ok(battery) => battery,
            Err(e) => {
                println!("hxacpi: {} does not answer: {e:?}", self.machine.path(bay));
                None
            }
        };
        bays.into_iter().filter_map(read).collect()
    }

    pub fn supply(&mut self, batteries: usize) -> Supply {
        let adapter = self.number(self.adapter, "_PSR");
        let lid = self.number(self.lid, "_LID");
        Supply {
            batteries: batteries as u8,
            has_adapter: adapter.is_some(),
            on_adapter: adapter.is_some_and(|state| state & 1 != 0),
            has_lid: lid.is_some(),
            lid_closed: lid == Some(0),
            power_presses: self.presses,
        }
    }

    pub const fn can_power_off(&self) -> bool {
        self.fixed.control != 0
    }

    pub fn power_off(&mut self) -> Result<(), Error> {
        let (first, second) = soft_off(&mut self.machine)?;
        if let Some(prepare) = self.machine.find("\\_PTS") {
            let _ = self.machine.run(prepare, vec![Value::Integer(SOFT_OFF)]);
        }
        let Fixed {
            control,
            second_control,
            ..
        } = self.fixed;
        for (port, kind) in [(control, first), (second_control, second)] {
            if port == 0 {
                continue;
            }
            let kept = self.machine.host.port_read(port, 2)? & !(SLEEP_KIND_MASK | SLEEP_ENABLE);
            let word = kept | u32::from(kind) << SLEEP_KIND_SHIFT;
            self.machine.host.port_write(port, 2, word)?;
            self.machine.host.port_write(port, 2, word | SLEEP_ENABLE)?;
        }
        let _ = time::sleep_ns(SOFT_OFF_WAIT_NS);
        Err(Error::Refused)
    }
}
