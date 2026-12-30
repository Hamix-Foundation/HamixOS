use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

use hxhid::{Gesture, Pointer};
use hxusbhost::hid::Feed;
use hxusbhost::ohci::Ohci;
use hxusbhost::request::UsbError;
use hxusbhost::tree::{Board, Controller, SHARED_BYTES};

const CONTROL: usize = 1;
const COMMAND: usize = 0x08 / 4;
const STATUS: usize = 0x0c / 4;
const AREA: usize = 0x18 / 4;
const CONTROL_HEAD: usize = 0x20 / 4;
const PORTS: usize = 0x54 / 4;
const PORT_COUNT: usize = 2;
const BASE: u32 = 0x0020_0000;
const UNTOUCHED: u32 = 0xf;
const STALL: u32 = 4;
const FRAME_NS: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Keyboard,
    Mouse,
    Silent,
}

struct Gadget {
    kind: Kind,
    address: u8,
    next_address: Option<u8>,
    toggle: bool,
    answer: Vec<u8>,
    reports: VecDeque<Vec<u8>>,
}

impl Gadget {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            address: 0,
            next_address: None,
            toggle: false,
            answer: Vec::new(),
            reports: VecDeque::new(),
        }
    }

    fn configuration(&self) -> Vec<u8> {
        let (protocol, packet) = if self.kind == Kind::Keyboard { (1, 8) } else { (2, 4) };
        let mut all = vec![9, 2, 34, 0, 1, 1, 0, 0xa0, 50];
        all.extend([9, 4, 0, 0, 1, 3, 1, protocol, 0]);
        all.extend([9, 0x21, 0x11, 1, 0, 1, 0x22, 0, 0]);
        all.extend([7, 5, 0x81, 3, packet, 0, 10]);
        all
    }

    fn setup(&mut self, setup: [u8; 8]) -> bool {
        let wanted = usize::from(u16::from_le_bytes([setup[6], setup[7]]));
        self.answer = match (setup[0], setup[1], setup[3]) {
            (0x80, 6, 1) => vec![18, 1, 0, 2, 0, 0, 0, 8, 0x87, 0x80, 0x24, 0, 0, 0, 0, 0, 0, 1],
            (0x80, 6, 2) => self.configuration(),
            (0, 5, _) => {
                self.next_address = Some(setup[2]);
                vec![]
            }
            (0, 9, _) | (0x02, 1, _) => {
                self.toggle = false;
                vec![]
            }
            (0x21, ..) => vec![],
            _ => return false,
        };
        self.answer.truncate(wanted);
        true
    }
}

struct World {
    memory: Vec<u8>,
    registers: Vec<u32>,
    gadgets: [Option<Gadget>; PORT_COUNT],
    frames: u64,
    keys: Vec<(u16, bool)>,
    motions: Vec<(i32, i32, u8)>,
    attached: Vec<u32>,
    next_feed: u32,
    log: Vec<String>,
}

#[derive(Clone)]
struct Fake {
    world: Rc<RefCell<World>>,
    now: Rc<Cell<u64>>,
}

impl World {
    fn word(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.memory[at..at + 4].try_into().unwrap())
    }

    fn put(&mut self, at: usize, value: u32) {
        self.memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn offset(address: u32) -> usize {
        let at = address
            .checked_sub(BASE)
            .expect("the controller left the shared memory") as usize;
        assert!(at < SHARED_BYTES);
        at
    }

    fn frame(&mut self) {
        self.frames += 1;
        self.registers[STATUS] |= 1 << 2;
        let control = self.registers[CONTROL];
        if control >> 6 & 3 != 2 {
            return;
        }
        if control & 1 << 4 != 0 && self.registers[COMMAND] & 2 != 0 {
            for _ in 0..4 {
                self.queue(Self::offset(self.registers[CONTROL_HEAD]), false);
            }
        }
        if control & 1 << 2 != 0 {
            let table = Self::offset(self.registers[AREA]);
            let mut link = self.word(table + (self.frames as usize % 32) * 4);
            for _ in 0..40 {
                if link == 0 {
                    return;
                }
                assert_eq!(link & 0xf, 0);
                let queue = Self::offset(link);
                self.queue(queue, true);
                link = self.word(queue + 12);
            }
            panic!("the periodic list does not end");
        }
    }

    fn queue(&mut self, queue: usize, is_periodic: bool) {
        let (word, tail, head) = (self.word(queue), self.word(queue + 4), self.word(queue + 8));
        if head & 1 != 0 || head & !0xf == tail & !0xf || word & 1 << 14 != 0 {
            return;
        }
        let transfer = Self::offset(head & !0xf);
        assert_eq!(transfer % 16, 0);
        let bits = self.word(transfer);
        assert_eq!(bits >> 28, UNTOUCHED, "a finished transfer was queued again");
        let is_toggled = match bits >> 25 & 1 {
            1 => bits >> 24 & 1 != 0,
            _ => head & 2 != 0,
        };
        let start = self.word(transfer + 4);
        let length = match start {
            0 => 0,
            _ => (self.word(transfer + 12) - start + 1) as usize,
        };
        let address = (word & 0x7f) as u8;
        let found = (0..PORT_COUNT).find(|&port| {
            self.registers[PORTS + port] & 2 != 0 && self.gadgets[port].as_ref().is_some_and(|g| g.address == address)
        });
        let Some(port) = found else {
            return self.finish(queue, transfer, STALL, 0, is_toggled);
        };
        let mut gadget = self.gadgets[port].take().unwrap();
        assert_eq!(word >> 13 & 1 != 0, gadget.kind == Kind::Keyboard);
        self.serve(queue, transfer, &mut gadget, (is_periodic, is_toggled, start, length));
        self.gadgets[port] = Some(gadget);
    }

    fn serve(
        &mut self,
        queue: usize,
        transfer: usize,
        gadget: &mut Gadget,
        (is_periodic, is_toggled, start, length): (bool, bool, u32, usize),
    ) {
        if gadget.kind == Kind::Silent {
            return self.finish(queue, transfer, STALL, 0, is_toggled);
        }
        if is_periodic {
            assert_eq!(self.word(queue) >> 11 & 3, 2);
            let Some(report) = gadget.reports.pop_front() else {
                return;
            };
            assert_eq!(is_toggled, gadget.toggle, "a report was lost");
            gadget.toggle = !gadget.toggle;
            return self.receive(queue, transfer, &report, (start, length, is_toggled));
        }
        match self.word(transfer) >> 19 & 3 {
            0 => {
                assert!(length == 8 && !is_toggled);
                let at = Self::offset(start);
                let setup = self.memory[at..at + 8].try_into().unwrap();
                let condition = if gadget.setup(setup) { 0 } else { STALL };
                self.finish(queue, transfer, condition, 0, true);
            }
            2 if length > 0 => {
                assert!(is_toggled);
                let answer = core::mem::take(&mut gadget.answer);
                self.receive(queue, transfer, &answer, (start, length, is_toggled));
            }
            _ => {
                assert!(is_toggled && length == 0);
                if let Some(address) = gadget.next_address.take() {
                    gadget.address = address;
                }
                self.finish(queue, transfer, 0, 0, true);
            }
        }
    }

    fn receive(&mut self, queue: usize, transfer: usize, data: &[u8], (start, length, is_toggled): (u32, usize, bool)) {
        assert!(data.len() <= length);
        assert!(self.word(transfer) & 1 << 18 != 0);
        let at = Self::offset(start);
        self.memory[at..at + data.len()].copy_from_slice(data);
        let next = if data.len() == length {
            0
        } else {
            start + data.len() as u32
        };
        self.finish(queue, transfer, 0, next, !is_toggled);
    }

    fn finish(&mut self, queue: usize, transfer: usize, condition: u32, buffer: u32, carry: bool) {
        let next = self.word(transfer + 8);
        self.put(transfer, self.word(transfer) & 0x0fff_ffff | condition << 28);
        self.put(transfer + 4, buffer);
        self.put(transfer + 8, 0xdead_0000);
        self.put(
            queue + 8,
            next & !0xf | u32::from(carry) << 1 | u32::from(condition != 0),
        );
    }
}

impl Board for Fake {
    fn read(&self, register: usize) -> u32 {
        self.world.borrow().registers[register / 4]
    }

    fn write(&self, register: usize, value: u32) {
        let mut world = self.world.borrow_mut();
        let at = register / 4;
        match at {
            COMMAND => {
                let kept = world.registers[at] | value;
                world.registers[at] = kept & !(1 | 1 << 3);
                if value & 1 << 3 != 0 {
                    world.registers[CONTROL] &= !(1 << 8);
                }
            }
            STATUS => world.registers[at] &= !value,
            _ if (PORTS..PORTS + PORT_COUNT).contains(&at) => {
                world.registers[at] &= !(value & 0x1f << 16);
                if value & 1 << 4 != 0 {
                    world.registers[at] |= 1 << 20 | (world.registers[at] & 1) << 1;
                    if let Some(gadget) = &mut world.gadgets[at - PORTS] {
                        gadget.address = 0;
                    }
                }
            }
            _ => world.registers[at] = value,
        }
    }

    fn load(&self, offset: usize) -> u32 {
        self.world.borrow().word(offset)
    }

    fn store(&self, offset: usize, value: u32) {
        self.world.borrow_mut().put(offset, value);
    }

    fn copy_out(&self, offset: usize, out: &mut [u8]) {
        out.copy_from_slice(&self.world.borrow().memory[offset..offset + out.len()]);
    }

    fn settle(&self) {}

    fn bus_address(&self) -> u64 {
        BASE.into()
    }

    fn now_ns(&self) -> u64 {
        self.now.get()
    }

    fn pause(&self, ns: u64) {
        self.now.set(self.now.get() + ns);
        (0..ns.div_ceil(FRAME_NS).min(8)).for_each(|_| self.world.borrow_mut().frame());
    }

    fn say(&self, text: fmt::Arguments) {
        self.world.borrow_mut().log.push(text.to_string());
    }
}

impl Feed for Fake {
    fn attach(&self, _: bool) -> Result<Option<u32>, UsbError> {
        let mut world = self.world.borrow_mut();
        world.next_feed += 1;
        let id = world.next_feed;
        world.attached.push(id);
        Ok(Some(id))
    }

    fn detach(&self, id: u32) {
        let mut world = self.world.borrow_mut();
        let at = world.attached.iter().position(|&a| a == id).expect("detached twice");
        world.attached.remove(at);
    }

    fn key(&self, _: u32, code: u16, pressed: bool) {
        self.world.borrow_mut().keys.push((code, pressed));
    }

    fn pointer(&self, _: u32, p: &Pointer) {
        self.world.borrow_mut().motions.push((p.x, p.y, p.buttons));
    }

    fn gesture(&self, _: u32, g: &Gesture) {
        self.world.borrow_mut().motions.push((g.x, g.y, g.buttons));
    }

    fn now_ms(&self) -> u64 {
        self.now.get() / 1_000_000
    }
}

fn port_status(kind: Kind) -> u32 {
    1 | 1 << 8 | u32::from(kind == Kind::Keyboard) << 9
}

fn machine(kinds: [Option<Kind>; PORT_COUNT]) -> Fake {
    let mut registers = vec![0; 1024];
    registers[0] = 0x10;
    registers[CONTROL] = 1 << 8;
    registers[0x34 / 4] = 0x2edf;
    registers[0x48 / 4] = PORT_COUNT as u32 | 5 << 24;
    for (port, kind) in kinds.iter().enumerate() {
        registers[PORTS + port] = kind.map_or(1 << 8, port_status);
    }
    Fake {
        world: Rc::new(RefCell::new(World {
            memory: vec![0; SHARED_BYTES],
            registers,
            gadgets: kinds.map(|kind| kind.map(Gadget::new)),
            frames: 0,
            keys: vec![],
            motions: vec![],
            attached: vec![],
            next_feed: 0,
            log: vec![],
        })),
        now: Rc::new(Cell::new(1)),
    }
}

fn start(fake: &Fake) -> Controller<Ohci<Fake>> {
    Controller::new(Ohci::start(fake.clone()).unwrap())
}

fn turn(fake: &Fake, controller: &mut Controller<Ohci<Fake>>, times: usize) {
    for _ in 0..times {
        controller.collect();
        controller.service_ports();
        fake.pause(5 * FRAME_NS);
    }
}

fn send(fake: &Fake, port: usize, report: &[u8]) {
    let mut world = fake.world.borrow_mut();
    let gadget = world.gadgets[port].as_mut().unwrap();
    gadget.reports.push_back(report.to_vec());
}

#[test]
fn slow_devices_on_the_root_ports_work() {
    let fake = machine([Some(Kind::Keyboard), Some(Kind::Mouse)]);
    let mut controller = start(&fake);
    turn(&fake, &mut controller, 10);
    assert_eq!(fake.world.borrow().attached.len(), 2, "{:#?}", fake.world.borrow().log);
    for _ in 0..5 {
        send(&fake, 0, &[0, 0, 4, 0, 0, 0, 0, 0]);
        send(&fake, 0, &[0; 8]);
        send(&fake, 1, &[1, 5, 0xfe]);
        send(&fake, 1, &[0, 0, 0]);
    }
    turn(&fake, &mut controller, 20);
    assert!(controller.is_alive());
    let world = fake.world.borrow();
    assert_eq!(world.keys, [(30, true), (30, false)].repeat(5));
    assert_eq!(world.motions, [(5, -2, 1), (0, 0, 0)].repeat(5));
}

#[test]
fn a_device_can_leave_and_return() {
    let fake = machine([Some(Kind::Keyboard), None]);
    let mut controller = start(&fake);
    turn(&fake, &mut controller, 10);
    for is_attached in [false, true, false, true] {
        {
            let mut world = fake.world.borrow_mut();
            world.gadgets[0] = is_attached.then(|| Gadget::new(Kind::Keyboard));
            world.registers[PORTS] = 1 << 16
                | if is_attached {
                    port_status(Kind::Keyboard)
                } else {
                    1 << 8
                };
        }
        turn(&fake, &mut controller, 10);
        assert_eq!(fake.world.borrow().attached.len(), usize::from(is_attached));
    }
    send(&fake, 0, &[0, 0, 5, 0, 0, 0, 0, 0]);
    turn(&fake, &mut controller, 5);
    assert_eq!(fake.world.borrow().keys, [(48, true)]);
}

#[test]
fn a_silent_device_does_not_stop_the_keyboard() {
    let fake = machine([Some(Kind::Keyboard), Some(Kind::Silent)]);
    let mut controller = start(&fake);
    turn(&fake, &mut controller, 300);
    send(&fake, 0, &[0, 0, 4, 0, 0, 0, 0, 0]);
    turn(&fake, &mut controller, 5);
    let world = fake.world.borrow();
    assert_eq!(world.keys, [(30, true)]);
    assert!(world.log.iter().any(|line| line.contains("ignored until")));
}

#[test]
fn a_missing_controller_is_refused() {
    let fake = machine([None, None]);
    fake.world.borrow_mut().registers.fill(u32::MAX);
    assert!(Ohci::start(fake).is_err());
}
