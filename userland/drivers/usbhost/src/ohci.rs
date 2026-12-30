use alloc::vec::Vec;

use crate::request::{Request, UsbError};
use crate::tree::{
    Board, Connection, Engine, MAX_CONTROL_BYTES, MILLISECOND, RECOVERY_NS, REPORT_BYTES, Report, Speed, Target,
    deadline,
};

const REVISION: usize = 0x00;
const CONTROL: usize = 0x04;
const COMMAND: usize = 0x08;
const INTERRUPT_STATUS: usize = 0x0c;
const INTERRUPT_DISABLE: usize = 0x14;
const COMMUNICATION_AREA: usize = 0x18;
const CONTROL_HEAD: usize = 0x20;
const CONTROL_CURRENT: usize = 0x24;
const BULK_HEAD: usize = 0x28;
const FRAME_INTERVAL: usize = 0x34;
const PERIODIC_START: usize = 0x40;
const ROOT_DESCRIPTOR: usize = 0x48;
const ROOT_STATUS: usize = 0x50;
const PORTS: usize = 0x54;

const REVISION_MASK: u32 = 0xff;
const REVISION_ONE: u32 = 0x10;
const CONTROL_RATIO: u32 = 3;
const PERIODIC_ENABLE: u32 = 1 << 2;
const CONTROL_ENABLE: u32 = 1 << 4;
const STATE_MASK: u32 = 3 << 6;
const OPERATIONAL: u32 = 2 << 6;
const FIRMWARE_OWNS: u32 = 1 << 8;
const HOST_RESET: u32 = 1 << 0;
const CONTROL_FILLED: u32 = 1 << 1;
const OWNERSHIP_REQUEST: u32 = 1 << 3;
const FRAME_STARTED: u32 = 1 << 2;
const BROKEN: u32 = 1 << 4;
const EVERY_INTERRUPT: u32 = 0xc000_007f;
const INTERVAL_MASK: u32 = 0x3fff;
const INTERVAL_NOMINAL: u32 = 0x2edf;
const INTERVAL_TOGGLE: u32 = 1 << 31;
const FRAME_OVERHEAD_BITS: u32 = 210;
const PORT_COUNT_MASK: u32 = 0xff;
const MAX_PORTS: u32 = 15;
const POWER_TIME_SHIFT: u32 = 24;
const POWER_TIME_UNIT_NS: u64 = 2 * MILLISECOND;
const POWER_ALL: u32 = 1 << 16;

const PORT_CONNECTED: u32 = 1 << 0;
const PORT_ENABLED: u32 = 1 << 1;
const PORT_RESET: u32 = 1 << 4;
const PORT_LOW_SPEED: u32 = 1 << 9;
const PORT_CONNECT_CHANGE: u32 = 1 << 16;
const PORT_RESET_CHANGE: u32 = 1 << 20;
const PORT_CHANGES: u32 = 0x1f << 16;

const QUEUES: usize = 32;
const CONTROL_QUEUE: usize = 0;
const QUEUE_BYTES: usize = 16;
const QUEUE_TAIL: usize = 0x04;
const QUEUE_HEAD: usize = 0x08;
const QUEUE_NEXT: usize = 0x0c;
const QUEUE_HALTED: u32 = 1 << 0;
const POINTER: u32 = !0xf;
const FROM_DEVICE: u32 = 2 << 11;
const LOW_SPEED: u32 = 1 << 13;
const PACKET_SHIFT: u32 = 16;

const TRANSFER_BYTES: usize = 16;
const TRANSFER_BUFFER: usize = 0x04;
const TRANSFER_NEXT: usize = 0x08;
const TRANSFER_END: usize = 0x0c;
const SHORT_ALLOWED: u32 = 1 << 18;
const SETUP: u32 = 0 << 19;
const TO_DEVICE: u32 = 1 << 19;
const TO_HOST: u32 = 2 << 19;
const NO_INTERRUPT: u32 = 7 << 21;
const TOGGLE_ZERO: u32 = 2 << 24;
const TOGGLE_ONE: u32 = 3 << 24;
const CONDITION_SHIFT: u32 = 28;
const UNTOUCHED: u32 = 0xf << CONDITION_SHIFT;

const AREA: usize = 0x0000;
const INTERRUPT_SLOTS: usize = 32;
const QUEUE_AREA: usize = 0x1000;
const TRANSFER_AREA: usize = 0x2000;
const SETUP_BUFFER: usize = 0x3000;
const CONTROL_BUFFER: usize = 0x4000;
const REPORT_AREA: usize = 0x5000;
const SETUP_BYTES: usize = 8;
const PAIR: usize = 2;
const SETUP_TRANSFER: usize = PAIR * QUEUES;
const DATA_TRANSFER: usize = SETUP_TRANSFER + 1;
const STATUS_TRANSFER: usize = SETUP_TRANSFER + 2;
const LAST_TRANSFER: usize = SETUP_TRANSFER + 3;

const HANDSHAKE_NS: u64 = 100 * MILLISECOND;
const HANDSHAKE_STEP_NS: u64 = 100_000;
const OWNERSHIP_NS: u64 = 1000 * MILLISECOND;
const CONTROL_NS: u64 = 1000 * MILLISECOND;
const BUS_RESET_NS: u64 = 50 * MILLISECOND;
const PORT_RESETS: usize = 5;

#[derive(Clone, Copy, Default)]
struct Slot {
    packet: u16,
    active: usize,
}

pub struct Ohci<B: Board> {
    board: B,
    ports: u8,
    slots: [Slot; QUEUES],
    queues_in_use: u32,
}

const fn queue_at(queue: usize) -> usize {
    QUEUE_AREA + queue * QUEUE_BYTES
}

const fn transfer_at(transfer: usize) -> usize {
    TRANSFER_AREA + transfer * TRANSFER_BYTES
}

const fn report_at(queue: usize) -> usize {
    REPORT_AREA + queue * REPORT_BYTES
}

const fn transfer_of(queue: usize, half: usize) -> usize {
    queue * PAIR + half
}

fn endpoint_word(target: Target, endpoint: u8, direction: u32) -> u32 {
    let speed = if target.route.speed == Speed::Low { LOW_SPEED } else { 0 };
    let packet = u32::from(target.packet) << PACKET_SHIFT;
    u32::from(target.address) | u32::from(endpoint & 0xf) << 7 | direction | speed | packet
}

impl<B: Board> Ohci<B> {
    pub fn start(board: B) -> Result<Self, UsbError> {
        let descriptor = board.read(ROOT_DESCRIPTOR);
        let ports = descriptor & PORT_COUNT_MASK;
        if board.read(REVISION) & REVISION_MASK != REVISION_ONE || !(1..=MAX_PORTS).contains(&ports) {
            return Err(UsbError::Malformed);
        }
        if board.bus_address() >> 32 != 0 {
            return Err(UsbError::NoMemory);
        }
        let controller = Self {
            board,
            ports: ports as u8,
            slots: [Slot::default(); QUEUES],
            queues_in_use: 1 << CONTROL_QUEUE,
        };
        controller.take_ownership()?;
        let interval = match controller.board.read(FRAME_INTERVAL) & INTERVAL_MASK {
            0 => INTERVAL_NOMINAL,
            interval => interval,
        };
        controller.reset()?;
        controller.prepare_lists();
        controller.run(interval);
        controller.board.write(ROOT_STATUS, POWER_ALL);
        let power_time = u64::from(descriptor >> POWER_TIME_SHIFT) * POWER_TIME_UNIT_NS;
        controller.board.pause(power_time + RECOVERY_NS);
        controller.next_frame()?;
        Ok(controller)
    }

    fn address(&self, offset: usize) -> u32 {
        self.board.bus_address() as u32 + offset as u32
    }

    fn settles(&self, register: usize, mask: u32, wanted: u32, limit: u64) -> Result<(), UsbError> {
        let deadline = deadline(&self.board, limit);
        while self.board.read(register) & mask != wanted {
            if self.board.now_ns() >= deadline {
                return Err(UsbError::Timeout);
            }
            self.board.pause(HANDSHAKE_STEP_NS);
        }
        Ok(())
    }

    fn take_ownership(&self) -> Result<(), UsbError> {
        if self.board.read(CONTROL) & FIRMWARE_OWNS == 0 {
            return Ok(());
        }
        self.board.write(COMMAND, OWNERSHIP_REQUEST);
        self.settles(CONTROL, FIRMWARE_OWNS, 0, OWNERSHIP_NS)
    }

    fn reset(&self) -> Result<(), UsbError> {
        self.board.write(INTERRUPT_DISABLE, EVERY_INTERRUPT);
        self.board.write(CONTROL, 0);
        self.board.pause(BUS_RESET_NS);
        self.board.write(COMMAND, HOST_RESET);
        self.settles(COMMAND, HOST_RESET, 0, HANDSHAKE_NS)
    }

    fn run(&self, interval: u32) {
        self.board.write(COMMUNICATION_AREA, self.address(AREA));
        self.board.write(CONTROL_HEAD, self.address(queue_at(CONTROL_QUEUE)));
        self.board.write(CONTROL_CURRENT, 0);
        self.board.write(BULK_HEAD, 0);
        let largest = (interval - FRAME_OVERHEAD_BITS) * 6 / 7;
        let toggle = !self.board.read(FRAME_INTERVAL) & INTERVAL_TOGGLE;
        self.board.write(FRAME_INTERVAL, interval | largest << 16 | toggle);
        self.board.write(PERIODIC_START, interval * 9 / 10);
        self.board.write(CONTROL, OPERATIONAL | CONTROL_RATIO);
    }

    fn next_frame(&self) -> Result<(), UsbError> {
        self.board.write(INTERRUPT_STATUS, FRAME_STARTED);
        self.settles(INTERRUPT_STATUS, FRAME_STARTED, FRAME_STARTED, HANDSHAKE_NS)
    }

    fn enable(&self, list: u32) {
        self.board.settle();
        self.board.write(CONTROL, self.board.read(CONTROL) | list);
    }

    fn disable(&self, list: u32) -> Result<(), UsbError> {
        self.board.write(CONTROL, self.board.read(CONTROL) & !list);
        self.next_frame()
    }

    fn prepare_lists(&self) {
        (0..INTERRUPT_SLOTS).for_each(|slot| self.board.store(AREA + slot * 4, 0));
        self.empty_queue(CONTROL_QUEUE, 0, LAST_TRANSFER);
        self.board.store(queue_at(CONTROL_QUEUE) + QUEUE_NEXT, 0);
        self.board.settle();
    }

    fn empty_queue(&self, queue: usize, endpoint: u32, transfer: usize) {
        let (at, link) = (queue_at(queue), self.address(transfer_at(transfer)));
        self.board.store(at, endpoint);
        self.board.store(at + QUEUE_TAIL, link);
        self.board.store(at + QUEUE_HEAD, link);
    }

    fn describe(&self, transfer: usize, next: usize, bits: u32, (buffer, length): (usize, usize)) {
        let at = transfer_at(transfer);
        let (first, last) = match length {
            0 => (0, 0),
            _ => (self.address(buffer), self.address(buffer + length - 1)),
        };
        self.board.store(at + TRANSFER_BUFFER, first);
        self.board.store(at + TRANSFER_NEXT, self.address(transfer_at(next)));
        self.board.store(at + TRANSFER_END, last);
        self.board.store(at, bits | NO_INTERRUPT | UNTOUCHED);
    }

    fn condition(&self, transfer: usize) -> Option<u32> {
        let word = self.board.load(transfer_at(transfer));
        (word & UNTOUCHED != UNTOUCHED).then_some(word >> CONDITION_SHIFT)
    }

    fn received(&self, transfer: usize, buffer: usize, length: usize) -> usize {
        match self.board.load(transfer_at(transfer) + TRANSFER_BUFFER) {
            0 => length,
            next => (next.wrapping_sub(self.address(buffer)) as usize).min(length),
        }
    }

    fn head(&self, queue: usize) -> u32 {
        self.board.load(queue_at(queue) + QUEUE_HEAD)
    }

    fn await_control(&self) -> Result<(), UsbError> {
        let deadline = deadline(&self.board, CONTROL_NS);
        let last = self.address(transfer_at(LAST_TRANSFER));
        loop {
            let head = self.head(CONTROL_QUEUE);
            if head & QUEUE_HALTED != 0 {
                let faults = [SETUP_TRANSFER, DATA_TRANSFER, STATUS_TRANSFER];
                let fault = faults.iter().filter_map(|&t| self.condition(t)).max().unwrap_or(0);
                return Err(UsbError::Completion(fault));
            }
            if head & POINTER == last && self.condition(STATUS_TRANSFER).is_some() {
                return Ok(());
            }
            if self.board.now_ns() >= deadline {
                return Err(UsbError::Timeout);
            }
            self.board.pause(MILLISECOND);
        }
    }

    fn port(&self, port: u8) -> u32 {
        self.board.read(PORTS + usize::from(port - 1) * 4)
    }

    fn write_port(&self, port: u8, bits: u32) {
        self.board.write(PORTS + usize::from(port - 1) * 4, bits);
    }

    fn relink(&self) -> Result<(), UsbError> {
        self.disable(PERIODIC_ENABLE)?;
        let mut first = 0;
        for queue in (CONTROL_QUEUE + 1..QUEUES).filter(|queue| self.queues_in_use & 1 << queue != 0) {
            self.board.store(queue_at(queue) + QUEUE_NEXT, first);
            first = self.address(queue_at(queue));
        }
        (0..INTERRUPT_SLOTS).for_each(|slot| self.board.store(AREA + slot * 4, first));
        if first != 0 {
            self.enable(PERIODIC_ENABLE);
        }
        Ok(())
    }
}

impl<B: Board> Engine for Ohci<B> {
    type Board = B;

    fn board(&self) -> &B {
        &self.board
    }

    fn ports(&self) -> u8 {
        self.ports
    }

    fn is_alive(&self) -> bool {
        let status = self.board.read(INTERRUPT_STATUS);
        status != u32::MAX && status & BROKEN == 0 && self.board.read(CONTROL) & STATE_MASK == OPERATIONAL
    }

    fn control(&mut self, target: Target, request: &Request) -> Result<Vec<u8>, UsbError> {
        let length = usize::from(request.length).min(MAX_CONTROL_BYTES);
        let incoming = request.is_incoming();
        if !request.is_sendable() {
            return Err(UsbError::Malformed);
        }
        let setup = request.packet(length as u16);
        self.board.store(SETUP_BUFFER, setup as u32);
        self.board.store(SETUP_BUFFER + 4, (setup >> 32) as u32);
        if !incoming {
            self.board.store(CONTROL_BUFFER, request.payload as u32);
            self.board.store(CONTROL_BUFFER + 4, (request.payload >> 32) as u32);
        }
        let after_setup = if length > 0 { DATA_TRANSFER } else { STATUS_TRANSFER };
        let packet = (SETUP_BUFFER, SETUP_BYTES);
        self.describe(SETUP_TRANSFER, after_setup, SETUP | TOGGLE_ZERO, packet);
        if length > 0 {
            let way = if incoming { TO_HOST } else { TO_DEVICE };
            let bits = way | TOGGLE_ONE | SHORT_ALLOWED;
            self.describe(DATA_TRANSFER, STATUS_TRANSFER, bits, (CONTROL_BUFFER, length));
        }
        let status = if length > 0 && incoming { TO_DEVICE } else { TO_HOST };
        self.describe(STATUS_TRANSFER, LAST_TRANSFER, status | TOGGLE_ONE, (SETUP_BUFFER, 0));
        self.empty_queue(CONTROL_QUEUE, endpoint_word(target, 0, 0), LAST_TRANSFER);
        let first = self.address(transfer_at(SETUP_TRANSFER));
        self.board.store(queue_at(CONTROL_QUEUE) + QUEUE_HEAD, first);
        self.enable(CONTROL_ENABLE);
        self.board.write(COMMAND, CONTROL_FILLED);
        let finished = self.await_control();
        self.disable(CONTROL_ENABLE)?;
        self.board.write(CONTROL_CURRENT, 0);
        finished?;
        self.board.settle();
        let received = match length {
            0 => 0,
            _ => self.received(DATA_TRANSFER, CONTROL_BUFFER, length),
        };
        let mut data = alloc::vec![0; received];
        self.board.copy_out(CONTROL_BUFFER, &mut data);
        Ok(data)
    }

    fn has_changed(&self, port: u8) -> bool {
        self.port(port) & PORT_CONNECT_CHANGE != 0
    }

    fn is_connected(&self, port: u8) -> bool {
        self.port(port) & PORT_CONNECTED != 0
    }

    fn take_changes(&mut self, port: u8) -> Connection {
        let status = self.port(port);
        self.write_port(port, status & PORT_CHANGES);
        Connection {
            is_present: status & PORT_CONNECTED != 0,
            is_new: status & PORT_CONNECT_CHANGE != 0,
        }
    }

    fn reset_port(&mut self, port: u8) -> Result<Speed, UsbError> {
        let register = PORTS + usize::from(port - 1) * 4;
        for _ in 0..PORT_RESETS {
            self.write_port(port, PORT_RESET);
            self.settles(register, PORT_RESET_CHANGE, PORT_RESET_CHANGE, HANDSHAKE_NS)?;
            self.write_port(port, PORT_RESET_CHANGE);
        }
        let status = self.port(port);
        match status & (PORT_CONNECTED | PORT_ENABLED) == PORT_CONNECTED | PORT_ENABLED {
            false => Err(UsbError::Gone),
            true if status & PORT_LOW_SPEED != 0 => Ok(Speed::Low),
            true => Ok(Speed::Full),
        }
    }

    fn open(&mut self, target: Target, endpoint: u8) -> Result<usize, UsbError> {
        let queue = self.queues_in_use.trailing_ones() as usize;
        if queue >= QUEUES {
            return Err(UsbError::NoMemory);
        }
        self.queues_in_use |= 1 << queue;
        self.slots[queue] = Slot {
            packet: target.packet,
            active: 0,
        };
        let word = endpoint_word(target, endpoint, FROM_DEVICE);
        self.empty_queue(queue, word, transfer_of(queue, 0));
        self.arm(queue);
        self.relink()?;
        Ok(queue)
    }

    fn close(&mut self, queues: u32) -> Result<(), UsbError> {
        self.queues_in_use &= !queues;
        self.relink().inspect_err(|_| self.queues_in_use |= queues)
    }

    fn report(&mut self, queue: usize, out: &mut [u8; REPORT_BYTES]) -> Report {
        let Slot { packet, active } = self.slots[queue];
        let head = self.head(queue);
        if head & QUEUE_HALTED != 0 {
            return Report::Failed;
        }
        let transfer = transfer_of(queue, active);
        let next = self.address(transfer_at(transfer_of(queue, 1 - active)));
        if head & POINTER != next || self.condition(transfer).is_none() {
            return Report::Pending;
        }
        self.board.settle();
        let length = self.received(transfer, report_at(queue), packet.into());
        self.board.copy_out(report_at(queue), &mut out[..length]);
        self.slots[queue].active = 1 - active;
        Report::Ready(length)
    }

    fn arm(&mut self, queue: usize) {
        let Slot { packet, active } = self.slots[queue];
        let next = transfer_of(queue, 1 - active);
        let buffer = (report_at(queue), usize::from(packet));
        self.describe(transfer_of(queue, active), next, TO_HOST | SHORT_ALLOWED, buffer);
        self.board.settle();
        self.board
            .store(queue_at(queue) + QUEUE_TAIL, self.address(transfer_at(next)));
    }

    fn restart(&mut self, queue: usize) {
        let first = self.address(transfer_at(transfer_of(queue, 0)));
        self.slots[queue].active = 0;
        self.board.store(queue_at(queue) + QUEUE_TAIL, first);
        self.board.store(queue_at(queue) + QUEUE_HEAD, first);
        self.arm(queue);
    }
}

impl<B: Board> Drop for Ohci<B> {
    fn drop(&mut self) {
        if self.reset().is_err() {
            self.board.say(format_args!("the controller does not stop"));
        }
    }
}
