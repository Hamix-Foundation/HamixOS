use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

use hxhid::{Gesture, Pointer};
use hxusbhost::ehci::Ehci;
use hxusbhost::hid::Feed;
use hxusbhost::request::UsbError;
use hxusbhost::tree::{Board, Controller, SHARED_BYTES};

const OPERATIONAL: usize = 0x20;
const COMMAND: usize = OPERATIONAL;
const STATUS: usize = OPERATIONAL + 0x04;
const PERIODIC_BASE: usize = OPERATIONAL + 0x14;
const ASYNC_BASE: usize = OPERATIONAL + 0x18;
const PORT: usize = OPERATIONAL + 0x44;
const BASE: u32 = 0x0010_0000;
const HUB_PORTS: usize = 4;
const TERMINATE: u32 = 1;
const ACTIVE: u32 = 1 << 7;
const HALTED: u32 = 1 << 6;

const KEYBOARD_REPORT: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95,
    0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07,
    0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xc0,
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Hub,
    Keyboard,
    Mouse,
    Garbage,
    Silent,
}

struct Gadget {
    kind: Kind,
    port: usize,
    address: u8,
    next_address: Option<u8>,
    is_attached: bool,
    is_enabled: bool,
    is_configured: bool,
    connect_changed: bool,
    reset_changed: bool,
    toggle: bool,
    reports: VecDeque<Vec<u8>>,
}

impl Gadget {
    fn new(kind: Kind, port: usize) -> Self {
        Self {
            kind,
            port,
            address: 0,
            next_address: None,
            is_attached: true,
            is_enabled: false,
            is_configured: false,
            connect_changed: true,
            reset_changed: false,
            toggle: false,
            reports: VecDeque::new(),
        }
    }

    fn speed(&self) -> u32 {
        match self.kind {
            Kind::Hub => 2,
            Kind::Keyboard => 1,
            _ => 0,
        }
    }

    fn device_descriptor(&self) -> Vec<u8> {
        let class = if self.kind == Kind::Hub { 9 } else { 0 };
        let packet = if self.kind == Kind::Hub { 64 } else { 8 };
        vec![18, 1, 0, 2, class, 0, 0, packet, 0x87, 0x80, 0x24, 0, 0, 0, 0, 0, 0, 1]
    }

    fn configuration(&self) -> Vec<u8> {
        let (interface, hid, packet) = match self.kind {
            Kind::Hub => (vec![9, 4, 0, 0, 1, 9, 0, 0, 0], vec![], 1),
            Kind::Keyboard => {
                let length = KEYBOARD_REPORT.len() as u8;
                (
                    vec![9, 4, 0, 0, 1, 3, 1, 1, 0],
                    vec![9, 0x21, 0x11, 1, 0, 1, 0x22, length, 0],
                    8,
                )
            }
            _ => (
                vec![9, 4, 0, 0, 1, 3, 1, 2, 0],
                vec![9, 0x21, 0x11, 1, 0, 1, 0x22, 0, 0],
                4,
            ),
        };
        let mut all = vec![9, 2, 0, 0, 1, 1, 0, 0xa0, 50];
        all.extend(interface);
        all.extend(hid);
        all.extend([7, 5, 0x81, 3, packet, 0, 10]);
        all[2] = all.len() as u8;
        all
    }
}

struct World {
    memory: Vec<u8>,
    registers: Vec<u32>,
    gadgets: Vec<Gadget>,
    noise: u32,
    keys: Vec<(u16, bool)>,
    motions: Vec<(i32, i32, u8)>,
    attached: Vec<u32>,
    next_feed: u32,
    log: Vec<String>,
    freed_translators: u32,
    refuses_high_speed: bool,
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

    fn hub_address(&self) -> u32 {
        self.gadgets
            .iter()
            .find(|g| g.kind == Kind::Hub)
            .map_or(0, |g| g.address.into())
    }

    fn run(&mut self) {
        let command = self.registers[COMMAND / 4];
        if command & 1 == 0 {
            return;
        }
        if command & 1 << 5 != 0 {
            let head = Self::offset(self.registers[ASYNC_BASE / 4]);
            assert_eq!(self.word(head) & !0x1f, BASE + head as u32);
            for _ in 0..8 {
                self.queue(head, false);
            }
        }
        if command & 1 << 4 != 0 {
            let list = Self::offset(self.registers[PERIODIC_BASE / 4]);
            let mut link = self.word(list);
            assert_eq!(link, self.word(list + 1023 * 4));
            for _ in 0..40 {
                if link & TERMINATE != 0 {
                    return;
                }
                assert_eq!(link >> 1 & 3, 1);
                let queue = Self::offset(link & !0x1f);
                self.queue(queue, true);
                link = self.word(queue);
            }
            panic!("the periodic list does not end");
        }
    }

    fn queue(&mut self, queue: usize, is_periodic: bool) {
        let overlay = self.word(queue + 0x18);
        if overlay & HALTED != 0 {
            return;
        }
        let next = self.word(queue + 0x10);
        if next & TERMINATE != 0 {
            return;
        }
        let transfer = Self::offset(next);
        let token = self.word(transfer + 8);
        if token & ACTIVE == 0 {
            return;
        }
        let (endpoint, schedule) = (self.word(queue + 4), self.word(queue + 8));
        let is_data_toggled = match endpoint & 1 << 14 {
            0 => overlay >> 31 != 0,
            _ => token >> 31 != 0,
        };
        let Some(at) = self.target(endpoint, schedule, is_periodic) else {
            return self.finish(queue, transfer, token | HALTED, is_data_toggled);
        };
        let length = (token >> 16 & 0x7fff) as usize;
        let buffer = Self::offset(self.word(transfer + 0x0c));
        match token >> 8 & 3 {
            2 => {
                assert!(length == 8 && token >> 31 == 0);
                let setup: [u8; 8] = self.memory[buffer..buffer + 8].try_into().unwrap();
                match self.setup(at, setup) {
                    Some(answer) => {
                        assert!(answer.len() <= SHARED_BYTES);
                        self.finish(queue, transfer, token & 0xffff, true);
                        let data = Self::offset(self.word(transfer));
                        let wanted = usize::from(u16::from_le_bytes([setup[6], setup[7]]));
                        if wanted > 0 {
                            let sent = answer.len().min(wanted);
                            let into = Self::offset(self.word(data + 0x0c));
                            self.memory[into..into + sent].copy_from_slice(&answer[..sent]);
                            let token = self.word(data + 8);
                            assert_eq!(token >> 8 & 3, 1);
                            assert!(token >> 31 == 1);
                            self.finish(queue, data, token & 0xffff | ((wanted - sent) as u32) << 16, true);
                        }
                    }
                    None => self.finish(queue, transfer, token | HALTED, false),
                }
            }
            1 if is_periodic => {
                let toggle = self.gadgets[at].toggle;
                let Some(report) = self.report(at) else {
                    return;
                };
                assert_eq!(is_data_toggled, toggle, "{:?} lost a report", self.gadgets[at].kind);
                assert!(report.len() <= length);
                self.memory[buffer..buffer + report.len()].copy_from_slice(&report);
                self.gadgets[at].toggle = !toggle;
                self.finish(
                    queue,
                    transfer,
                    token & 0xffff | ((length - report.len()) as u32) << 16,
                    !toggle,
                );
            }
            _ => {
                assert_eq!(length, 0);
                assert!(token >> 31 == 1);
                if let Some(address) = self.gadgets[at].next_address.take() {
                    self.gadgets[at].address = address;
                }
                self.finish(queue, transfer, token & 0xffff, true);
            }
        }
    }

    fn finish(&mut self, queue: usize, transfer: usize, token: u32, toggle: bool) {
        let token = token & !(ACTIVE | 1 << 31) | u32::from(toggle) << 31;
        self.put(transfer + 8, token);
        self.put(queue + 0x18, token);
        let next = self.word(transfer);
        self.put(queue + 0x10, next);
    }

    fn target(&self, endpoint: u32, schedule: u32, is_periodic: bool) -> Option<usize> {
        let (address, speed) = (endpoint & 0x7f, endpoint >> 12 & 3);
        let (start, complete) = (schedule & 0xff, schedule >> 8 & 0xff);
        assert_eq!(schedule >> 30, 1);
        let at = self.gadgets.iter().position(|g| {
            let is_reachable = g.kind == Kind::Hub || self.gadgets[0].is_configured;
            g.is_attached && g.is_enabled && is_reachable && u32::from(g.address) == address
        })?;
        let gadget = &self.gadgets[at];
        if gadget.kind == Kind::Silent {
            return None;
        }
        assert_eq!(speed, gadget.speed(), "{:?}", gadget.kind);
        let is_slow = speed != 2;
        if is_slow {
            assert_eq!(schedule >> 16 & 0x7f, self.hub_address());
            assert_eq!(schedule >> 23 & 0x7f, gadget.port as u32);
        }
        match is_periodic {
            true => {
                assert_eq!(start.count_ones(), 1);
                assert_eq!(complete, if is_slow { start * 0b11100 } else { 0 });
                assert_eq!(endpoint & 1 << 27, 0);
            }
            false => {
                assert_eq!((start, complete), (0, 0));
                assert_eq!(endpoint >> 27 & 1 != 0, is_slow);
                let packet = endpoint >> 16 & 0x7ff;
                assert!(gadget.kind == Kind::Garbage || packet == if is_slow { 8 } else { 64 });
            }
        }
        Some(at)
    }

    fn report(&mut self, at: usize) -> Option<Vec<u8>> {
        if self.gadgets[at].kind != Kind::Hub {
            return self.gadgets[at].reports.pop_front();
        }
        let changed = self.gadgets[1..]
            .iter()
            .filter(|g| g.connect_changed || g.reset_changed)
            .fold(0, |bits, g| bits | 1 << g.port);
        (changed != 0).then(|| vec![changed])
    }

    fn random(&mut self) -> u32 {
        self.noise = self.noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.noise >> 8
    }

    fn setup(&mut self, at: usize, setup: [u8; 8]) -> Option<Vec<u8>> {
        let [kind, request, value_low, value_high, index, _, _, _] = setup;
        if self.gadgets[at].kind == Kind::Garbage && request != 5 {
            let length = self.random() as usize % 64;
            return Some((0..length).map(|_| self.random() as u8).collect());
        }
        let gadget = &mut self.gadgets[at];
        match (kind, request) {
            (0x80, 6) => Some(match value_high {
                1 => gadget.device_descriptor(),
                _ => gadget.configuration(),
            }),
            (0x81, 6) => Some(KEYBOARD_REPORT.to_vec()),
            (0, 5) => {
                gadget.next_address = Some(value_low);
                Some(vec![])
            }
            (0, 9) => {
                gadget.is_configured = true;
                gadget.toggle = false;
                Some(vec![])
            }
            (0x02, 1) => {
                gadget.toggle = false;
                Some(vec![])
            }
            (0x21, _) => Some(vec![]),
            (0xa0, 6) => Some(vec![9, 0x29, HUB_PORTS as u8, 0, 0, 1, 0, 0, 0xff]),
            (0x23, 8) => {
                assert_eq!(index, 1);
                self.freed_translators += 1;
                Some(vec![])
            }
            (0xa3 | 0x23, _) => self.hub_port(request, value_low, index.into()),
            _ => None,
        }
    }

    fn hub_port(&mut self, request: u8, feature: u8, port: usize) -> Option<Vec<u8>> {
        assert!((1..=HUB_PORTS).contains(&port));
        let Some(gadget) = self.gadgets[1..].iter_mut().find(|g| g.port == port) else {
            return Some(if request == 0 { vec![0, 1, 0, 0] } else { vec![] });
        };
        match (request, feature) {
            (0, _) => {
                let speed = u16::from(gadget.speed() == 1) << 9;
                let status = u16::from(gadget.is_attached) | u16::from(gadget.is_enabled) << 1 | 1 << 8 | speed;
                let changes = u16::from(gadget.connect_changed) | u16::from(gadget.reset_changed) << 4;
                return Some([status.to_le_bytes(), changes.to_le_bytes()].concat());
            }
            (3, 4) => {
                gadget.address = 0;
                gadget.is_enabled = gadget.is_attached;
                gadget.reset_changed = true;
            }
            (1, 16) => gadget.connect_changed = false,
            (1, 20) => gadget.reset_changed = false,
            _ => {}
        }
        Some(vec![])
    }
}

impl Board for Fake {
    fn read(&self, register: usize) -> u32 {
        self.world.borrow().registers[register / 4]
    }

    fn write(&self, register: usize, value: u32) {
        let mut world = self.world.borrow_mut();
        let old = world.registers[register / 4];
        world.registers[register / 4] = match register {
            COMMAND => {
                let halted = u32::from(value & 1 == 0) << 12;
                world.registers[STATUS / 4] = halted | (value >> 4 & 3) << 14;
                value & !2
            }
            STATUS => old,
            PORT => {
                let mut kept = value & !0x2a | old & 0x2a & !value;
                if old & 1 << 8 != 0 && value & 1 << 8 == 0 && !world.refuses_high_speed {
                    kept |= 1 << 2;
                    world.gadgets[0].is_enabled = true;
                    world.gadgets[0].address = 0;
                }
                kept
            }
            _ => value,
        };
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
        self.world.borrow_mut().run();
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

fn machine(kinds: &[Kind]) -> Fake {
    let mut gadgets = vec![Gadget::new(Kind::Hub, 1)];
    gadgets.extend(kinds.iter().enumerate().map(|(at, &kind)| Gadget::new(kind, at + 1)));
    let mut registers = vec![0; 1024];
    registers[0] = OPERATIONAL as u32;
    registers[1] = 1;
    registers[PORT / 4] = 0b11 | 1 << 12;
    Fake {
        world: Rc::new(RefCell::new(World {
            memory: vec![0; SHARED_BYTES],
            registers,
            gadgets,
            noise: 7,
            keys: vec![],
            motions: vec![],
            attached: vec![],
            next_feed: 0,
            log: vec![],
            freed_translators: 0,
            refuses_high_speed: false,
        })),
        now: Rc::new(Cell::new(1)),
    }
}

fn turn(fake: &Fake, controller: &mut Controller<Ehci<Fake>>, times: usize) {
    for _ in 0..times {
        controller.collect();
        controller.service_ports();
        fake.pause(5_000_000);
    }
}

fn send(fake: &Fake, at: usize, report: &[u8]) {
    fake.world.borrow_mut().gadgets[at].reports.push_back(report.to_vec());
}

#[test]
fn slow_devices_behind_the_hub_work() {
    let fake = machine(&[Kind::Keyboard, Kind::Mouse]);
    let mut controller = Controller::new(Ehci::start(fake.clone()).unwrap());
    turn(&fake, &mut controller, 10);
    assert_eq!(fake.world.borrow().attached.len(), 2, "{:#?}", fake.world.borrow().log);
    for _ in 0..5 {
        send(&fake, 1, &[0, 0, 4, 0, 0, 0, 0, 0]);
        send(&fake, 1, &[0; 8]);
        send(&fake, 2, &[1, 5, 0xfe]);
        send(&fake, 2, &[0, 0, 0]);
    }
    turn(&fake, &mut controller, 20);
    let world = fake.world.borrow();
    assert_eq!(world.keys, [(30, true), (30, false)].repeat(5));
    assert_eq!(world.motions, [(5, -2, 1), (0, 0, 0)].repeat(5));
}

#[test]
fn a_device_can_leave_and_return() {
    let fake = machine(&[Kind::Keyboard]);
    let mut controller = Controller::new(Ehci::start(fake.clone()).unwrap());
    turn(&fake, &mut controller, 10);
    for is_attached in [false, true, false, true] {
        {
            let mut world = fake.world.borrow_mut();
            world.gadgets[1].is_attached = is_attached;
            world.gadgets[1].is_enabled = false;
            world.gadgets[1].connect_changed = true;
        }
        turn(&fake, &mut controller, 10);
        assert_eq!(fake.world.borrow().attached.len(), usize::from(is_attached));
    }
    send(&fake, 1, &[0, 0, 5, 0, 0, 0, 0, 0]);
    turn(&fake, &mut controller, 5);
    assert_eq!(fake.world.borrow().keys, [(48, true)]);
}

#[test]
fn unplugging_the_hub_removes_everything_behind_it() {
    let fake = machine(&[Kind::Keyboard, Kind::Mouse]);
    let mut controller = Controller::new(Ehci::start(fake.clone()).unwrap());
    turn(&fake, &mut controller, 10);
    fake.world.borrow_mut().gadgets[0].is_enabled = false;
    fake.world.borrow_mut().registers[PORT / 4] = 0b10 | 1 << 12;
    turn(&fake, &mut controller, 10);
    assert!(fake.world.borrow().attached.is_empty());
}

#[test]
fn a_silent_device_does_not_stop_the_keyboard() {
    let fake = machine(&[Kind::Keyboard, Kind::Silent]);
    let mut controller = Controller::new(Ehci::start(fake.clone()).unwrap());
    turn(&fake, &mut controller, 300);
    send(&fake, 1, &[0, 0, 4, 0, 0, 0, 0, 0]);
    turn(&fake, &mut controller, 5);
    let world = fake.world.borrow();
    assert_eq!(world.keys, [(30, true)]);
    assert!(world.freed_translators > 0);
    assert!(world.log.iter().any(|line| line.contains("ignored until")));
}

#[test]
fn garbage_descriptors_are_survived() {
    for noise in 0..400 {
        let fake = machine(&[Kind::Garbage, Kind::Keyboard]);
        fake.world.borrow_mut().noise = noise * 7919;
        let mut controller = Controller::new(Ehci::start(fake.clone()).unwrap());
        turn(&fake, &mut controller, 300);
        send(&fake, 2, &[0, 0, 4, 0, 0, 0, 0, 0]);
        turn(&fake, &mut controller, 5);
        assert!(
            fake.world.borrow().keys.contains(&(30, true)),
            "{:#?}",
            fake.world.borrow().log
        );
    }
}

#[test]
fn a_missing_controller_is_refused() {
    let fake = machine(&[]);
    fake.world.borrow_mut().registers.fill(u32::MAX);
    assert!(Ehci::start(fake).is_err());
}

#[test]
fn a_slow_device_goes_to_the_companion() {
    let fake = machine(&[]);
    fake.world.borrow_mut().refuses_high_speed = true;
    let mut controller = Controller::new(Ehci::start(fake.clone()).unwrap());
    turn(&fake, &mut controller, 5);
    let world = fake.world.borrow();
    assert!(world.registers[PORT / 4] & 1 << 13 != 0, "{:#?}", world.log);
    assert!(world.attached.is_empty());
}

#[test]
fn a_low_speed_device_goes_to_the_companion_without_a_reset() {
    let fake = machine(&[]);
    fake.world.borrow_mut().registers[PORT / 4] |= 0b01 << 10;
    let mut controller = Controller::new(Ehci::start(fake.clone()).unwrap());
    turn(&fake, &mut controller, 5);
    let world = fake.world.borrow();
    assert!(world.registers[PORT / 4] & 1 << 13 != 0, "{:#?}", world.log);
    assert!(world.registers[PORT / 4] & 1 << 2 == 0);
    assert!(world.attached.is_empty());
}
