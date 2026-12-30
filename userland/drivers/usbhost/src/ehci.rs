use alloc::vec::Vec;

use crate::request::{Request, UsbError};
use crate::tree::{
    Board, Connection, Engine, MAX_CONTROL_BYTES, MILLISECOND, RECOVERY_NS, REPORT_BYTES, Report, Route, Speed, Target,
    deadline,
};

const HCSPARAMS: usize = 0x04;
const HCCPARAMS: usize = 0x08;
const PORT_COUNT_MASK: u32 = 0xf;
const PORT_POWER_CONTROL: u32 = 1 << 4;
const WIDE_ADDRESSES: u32 = 1;

const COMMAND: usize = 0x00;
const STATUS: usize = 0x04;
const INTERRUPTS: usize = 0x08;
const SEGMENT: usize = 0x10;
const PERIODIC_BASE: usize = 0x14;
const ASYNC_BASE: usize = 0x18;
const CONFIGURED: usize = 0x40;
const PORTS: usize = 0x44;

const RUN: u32 = 1 << 0;
const HOST_RESET: u32 = 1 << 1;
const PERIODIC_ENABLE: u32 = 1 << 4;
const ASYNC_ENABLE: u32 = 1 << 5;
const THRESHOLD_1MS: u32 = 8 << 16;
const SYSTEM_ERROR: u32 = 1 << 4;
const HALTED: u32 = 1 << 12;
const PERIODIC_RUNS: u32 = 1 << 14;
const ASYNC_RUNS: u32 = 1 << 15;

const PORT_CONNECTED: u32 = 1 << 0;
const PORT_CONNECT_CHANGE: u32 = 1 << 1;
const PORT_ENABLED: u32 = 1 << 2;
const PORT_CHANGES: u32 = 1 << 1 | 1 << 3 | 1 << 5;
const PORT_RESET: u32 = 1 << 8;
const PORT_LINES: u32 = 0b11 << 10;
const LINES_OF_LOW_SPEED: u32 = 0b01 << 10;
const PORT_POWER: u32 = 1 << 12;
const PORT_COMPANION: u32 = 1 << 13;

const TERMINATE: u32 = 1;
const LINK_QUEUE: u32 = 1 << 1;
const FRAMES: usize = 1024;

const QUEUE_BYTES: usize = 128;
const QUEUES: usize = 32;
const CONTROL_QUEUE: usize = 0;
const QUEUE_ENDPOINT: usize = 0x04;
const QUEUE_SCHEDULE: usize = 0x08;
const QUEUE_CURRENT: usize = 0x0c;
const QUEUE_NEXT: usize = 0x10;
const QUEUE_ALTERNATE: usize = 0x14;
const QUEUE_TOKEN: usize = 0x18;
const TOGGLE_FROM_TRANSFER: u32 = 1 << 14;
const LIST_HEAD: u32 = 1 << 15;
const SLOW_CONTROL: u32 = 1 << 27;
const ONE_PER_FRAME: u32 = 1 << 30;
const SPLIT_START_SLOTS: usize = 4;
const COMPLETE_SPLITS: u32 = 0b111 << 2;

const TRANSFER_BYTES: usize = 64;
const TRANSFER_ALTERNATE: usize = 0x04;
const TRANSFER_TOKEN: usize = 0x08;
const TRANSFER_BUFFERS: usize = 0x0c;
const TRANSFER_BUFFERS_HIGH: usize = 0x20;
const ACTIVE: u32 = 1 << 7;
const HALTED_TRANSFER: u32 = 1 << 6;
const TO_DEVICE: u32 = 0;
const TO_HOST: u32 = 1 << 8;
const SETUP: u32 = 2 << 8;
const THREE_TRIES: u32 = 3 << 10;
const TOGGLE: u32 = 1 << 31;
const LENGTH_SHIFT: u32 = 16;
const LENGTH_MASK: u32 = 0x7fff;

const FRAME_LIST: usize = 0x0000;
const QUEUE_AREA: usize = 0x1000;
const TRANSFER_AREA: usize = 0x2000;
const SETUP_BUFFER: usize = 0x3000;
const CONTROL_BUFFER: usize = 0x4000;
const REPORT_AREA: usize = 0x5000;
const SETUP_TRANSFER: usize = 0;
const DATA_TRANSFER: usize = QUEUES;
const STATUS_TRANSFER: usize = QUEUES + 1;

const SETUP_BYTES: usize = 8;

const HANDSHAKE_NS: u64 = 100 * MILLISECOND;
const HANDSHAKE_STEP_NS: u64 = 100_000;
const CONTROL_NS: u64 = 1000 * MILLISECOND;
const ROOT_RESET_NS: u64 = 50 * MILLISECOND;

pub struct Ehci<B: Board> {
    board: B,
    op: usize,
    ports: u8,
    packets: [u16; QUEUES],
    queues_in_use: u32,
}

const fn speed_code(speed: Speed) -> u32 {
    match speed {
        Speed::Full => 0,
        Speed::Low => 1,
        Speed::High => 2,
    }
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

fn endpoint_word(address: u8, endpoint: u8, speed: Speed, packet: u16) -> u32 {
    u32::from(address) | u32::from(endpoint & 0xf) << 8 | speed_code(speed) << 12 | u32::from(packet) << 16
}

fn translator_bits(route: Route) -> u32 {
    match route.speed {
        Speed::High => 0,
        _ => u32::from(route.translator) << 16 | u32::from(route.translator_port) << 23,
    }
}

fn schedule_word(route: Route, queue: usize) -> u32 {
    let start = queue % SPLIT_START_SLOTS;
    let splits = match route.speed {
        Speed::High => 0,
        _ => COMPLETE_SPLITS << start << 8,
    };
    ONE_PER_FRAME | 1 << start | splits | translator_bits(route)
}

impl<B: Board> Ehci<B> {
    pub fn start(board: B) -> Result<Self, UsbError> {
        let op = (board.read(0) & 0xff) as usize;
        let (structure, capability) = (board.read(HCSPARAMS), board.read(HCCPARAMS));
        let ports = (structure & PORT_COUNT_MASK) as u8;
        if structure == u32::MAX || ports == 0 || op < HCCPARAMS + 4 || !op.is_multiple_of(4) {
            return Err(UsbError::Malformed);
        }
        let segment = (board.bus_address() >> 32) as u32;
        if segment != 0 && capability & WIDE_ADDRESSES == 0 {
            return Err(UsbError::NoMemory);
        }
        let controller = Self {
            board,
            op,
            ports,
            packets: [0; QUEUES],
            queues_in_use: 1 << CONTROL_QUEUE,
        };
        controller.reset()?;
        controller.prepare_lists();
        if capability & WIDE_ADDRESSES != 0 {
            controller.write(SEGMENT, segment);
        }
        controller.write(INTERRUPTS, 0);
        controller.write(PERIODIC_BASE, controller.address(FRAME_LIST));
        controller.write(ASYNC_BASE, controller.address(queue_at(CONTROL_QUEUE)));
        controller.write(COMMAND, THRESHOLD_1MS | RUN);
        controller.write(CONFIGURED, 1);
        controller.settles(STATUS, HALTED, 0)?;
        if structure & PORT_POWER_CONTROL != 0 {
            (1..=ports).for_each(|port| controller.write_port(port, PORT_POWER));
        }
        controller.board.pause(RECOVERY_NS);
        Ok(controller)
    }

    fn read(&self, register: usize) -> u32 {
        self.board.read(self.op + register)
    }

    fn write(&self, register: usize, value: u32) {
        self.board.write(self.op + register, value);
    }

    fn address(&self, offset: usize) -> u32 {
        self.board.bus_address() as u32 + offset as u32
    }

    fn settles(&self, register: usize, mask: u32, wanted: u32) -> Result<(), UsbError> {
        let deadline = deadline(&self.board, HANDSHAKE_NS);
        while self.read(register) & mask != wanted {
            if self.board.now_ns() >= deadline {
                return Err(UsbError::Timeout);
            }
            self.board.pause(HANDSHAKE_STEP_NS);
        }
        Ok(())
    }

    fn reset(&self) -> Result<(), UsbError> {
        self.write(COMMAND, self.read(COMMAND) & !(RUN | PERIODIC_ENABLE | ASYNC_ENABLE));
        self.settles(STATUS, HALTED, HALTED)?;
        self.write(COMMAND, HOST_RESET);
        self.settles(COMMAND, HOST_RESET, 0)
    }

    fn switch(&self, enable: u32, runs: u32, on: bool) -> Result<(), UsbError> {
        let command = self.read(COMMAND) & !enable;
        self.write(COMMAND, if on { command | enable } else { command });
        self.settles(STATUS, runs, if on { runs } else { 0 })
    }

    fn prepare_lists(&self) {
        (0..FRAMES).for_each(|frame| self.board.store(FRAME_LIST + frame * 4, TERMINATE));
        let head = queue_at(CONTROL_QUEUE);
        self.board.store(head, self.address(head) | LINK_QUEUE);
        self.board.store(head + QUEUE_ENDPOINT, LIST_HEAD);
        self.board.store(head + QUEUE_NEXT, TERMINATE);
        self.board.store(head + QUEUE_ALTERNATE, TERMINATE);
    }

    fn describe_transfer(&self, transfer: usize, next: u32, token: u32, buffer: usize, length: usize) {
        let at = transfer_at(transfer);
        self.board.store(at, next);
        self.board.store(at + TRANSFER_ALTERNATE, TERMINATE);
        self.board.store(at + TRANSFER_BUFFERS, self.address(buffer));
        let high = (self.board.bus_address() >> 32) as u32;
        self.board.store(at + TRANSFER_BUFFERS_HIGH, high);
        self.board.settle();
        let token = token | ACTIVE | THREE_TRIES | (length as u32) << LENGTH_SHIFT;
        self.board.store(at + TRANSFER_TOKEN, token);
    }

    fn token(&self, transfer: usize) -> u32 {
        self.board.load(transfer_at(transfer) + TRANSFER_TOKEN)
    }

    fn await_control(&self, has_data: bool) -> Result<(), UsbError> {
        let deadline = deadline(&self.board, CONTROL_NS);
        loop {
            let status = self.token(STATUS_TRANSFER);
            let data = if has_data { self.token(DATA_TRANSFER) } else { 0 };
            let faults = [self.token(SETUP_TRANSFER), data, status]
                .iter()
                .filter(|&&token| token & ACTIVE == 0)
                .fold(0, |all, token| all | token & HALTED_TRANSFER);
            match (faults, status & ACTIVE) {
                (0, 0) => return Ok(()),
                (0, _) if self.board.now_ns() >= deadline => return Err(UsbError::Timeout),
                (0, _) => self.board.pause(MILLISECOND),
                _ => return Err(UsbError::Completion(faults)),
            }
        }
    }

    fn port(&self, port: u8) -> u32 {
        self.read(PORTS + usize::from(port - 1) * 4)
    }

    fn write_port(&self, port: u8, bits: u32) {
        let kept = self.port(port) & !(PORT_CHANGES | PORT_RESET);
        self.write(PORTS + usize::from(port - 1) * 4, kept | bits);
    }

    fn hand_over(&self, port: u8) -> UsbError {
        self.write_port(port, PORT_COMPANION);
        UsbError::NeedsCompanion
    }

    fn relink(&self) -> Result<(), UsbError> {
        self.switch(PERIODIC_ENABLE, PERIODIC_RUNS, false)?;
        let mut first = TERMINATE;
        for queue in (CONTROL_QUEUE + 1..QUEUES).filter(|queue| self.queues_in_use & 1 << queue != 0) {
            self.board.store(queue_at(queue), first);
            first = self.address(queue_at(queue)) | LINK_QUEUE;
        }
        (0..FRAMES).for_each(|frame| self.board.store(FRAME_LIST + frame * 4, first));
        self.board.settle();
        match first {
            TERMINATE => Ok(()),
            _ => self.switch(PERIODIC_ENABLE, PERIODIC_RUNS, true),
        }
    }
}

impl<B: Board> Engine for Ehci<B> {
    type Board = B;

    fn board(&self) -> &B {
        &self.board
    }

    fn ports(&self) -> u8 {
        self.ports
    }

    fn is_alive(&self) -> bool {
        let status = self.read(STATUS);
        status != u32::MAX && status & (SYSTEM_ERROR | HALTED) == 0
    }

    fn control(&mut self, target: Target, request: &Request) -> Result<Vec<u8>, UsbError> {
        let Target { address, route, packet } = target;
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
        let link = |transfer| self.address(transfer_at(transfer));
        let after_setup = if length > 0 { DATA_TRANSFER } else { STATUS_TRANSFER };
        self.describe_transfer(SETUP_TRANSFER, link(after_setup), SETUP, SETUP_BUFFER, SETUP_BYTES);
        if length > 0 {
            let next = link(STATUS_TRANSFER);
            let way = if incoming { TO_HOST } else { TO_DEVICE };
            self.describe_transfer(DATA_TRANSFER, next, way | TOGGLE, CONTROL_BUFFER, length);
        }
        let status = if length > 0 && incoming { TO_DEVICE } else { TO_HOST };
        self.describe_transfer(STATUS_TRANSFER, TERMINATE, status | TOGGLE, SETUP_BUFFER, 0);
        let head = queue_at(CONTROL_QUEUE);
        let slow = if route.speed == Speed::High { 0 } else { SLOW_CONTROL };
        let endpoint = endpoint_word(address, 0, route.speed, packet) | LIST_HEAD | TOGGLE_FROM_TRANSFER | slow;
        self.board.store(head + QUEUE_ENDPOINT, endpoint);
        self.board
            .store(head + QUEUE_SCHEDULE, ONE_PER_FRAME | translator_bits(route));
        self.board.store(head + QUEUE_CURRENT, 0u32);
        self.board.store(head + QUEUE_ALTERNATE, TERMINATE);
        self.board.store(head + QUEUE_TOKEN, 0u32);
        self.board.store(head + QUEUE_NEXT, link(SETUP_TRANSFER));
        self.board.settle();
        let started = self.switch(ASYNC_ENABLE, ASYNC_RUNS, true);
        let finished = started.and_then(|()| self.await_control(length > 0));
        self.switch(ASYNC_ENABLE, ASYNC_RUNS, false)?;
        self.board.store(head + QUEUE_NEXT, TERMINATE);
        finished?;
        let left = match length {
            0 => 0,
            _ => (self.token(DATA_TRANSFER) >> LENGTH_SHIFT & LENGTH_MASK) as usize,
        };
        let mut data = alloc::vec![0; length.saturating_sub(left)];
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
        if self.port(port) & (PORT_LINES | PORT_ENABLED) == LINES_OF_LOW_SPEED {
            return Err(self.hand_over(port));
        }
        let kept = self.port(port) & !(PORT_CHANGES | PORT_ENABLED);
        self.write(register, kept | PORT_RESET);
        self.board.pause(ROOT_RESET_NS);
        self.write_port(port, 0);
        self.settles(register, PORT_RESET, 0)?;
        let status = self.port(port);
        if status & PORT_CONNECTED == 0 {
            return Err(UsbError::Gone);
        }
        if status & PORT_ENABLED == 0 {
            return Err(self.hand_over(port));
        }
        Ok(Speed::High)
    }

    fn open(&mut self, target: Target, endpoint: u8) -> Result<usize, UsbError> {
        let queue = self.queues_in_use.trailing_ones() as usize;
        if queue >= QUEUES {
            return Err(UsbError::NoMemory);
        }
        let Target { address, route, packet } = target;
        self.queues_in_use |= 1 << queue;
        self.packets[queue] = packet;
        let at = queue_at(queue);
        self.board.store(
            at + QUEUE_ENDPOINT,
            endpoint_word(address, endpoint, route.speed, packet),
        );
        self.board.store(at + QUEUE_SCHEDULE, schedule_word(route, queue));
        self.board.store(at + QUEUE_CURRENT, 0u32);
        self.board.store(at + QUEUE_ALTERNATE, TERMINATE);
        self.restart(queue);
        self.relink()?;
        Ok(queue)
    }

    fn close(&mut self, queues: u32) -> Result<(), UsbError> {
        self.queues_in_use &= !queues;
        self.relink().inspect_err(|_| self.queues_in_use |= queues)
    }

    fn report(&mut self, queue: usize, out: &mut [u8; REPORT_BYTES]) -> Report {
        let token = self.token(queue);
        if token & ACTIVE != 0 {
            return Report::Pending;
        }
        if token & HALTED_TRANSFER != 0 {
            return Report::Failed;
        }
        self.board.settle();
        let left = (token >> LENGTH_SHIFT & LENGTH_MASK) as usize;
        let length = usize::from(self.packets[queue]).saturating_sub(left);
        self.board.copy_out(report_at(queue), &mut out[..length]);
        Report::Ready(length)
    }

    fn arm(&mut self, queue: usize) {
        let packet = self.packets[queue];
        self.describe_transfer(queue, TERMINATE, TO_HOST, report_at(queue), packet.into());
        self.board.settle();
        self.board
            .store(queue_at(queue) + QUEUE_NEXT, self.address(transfer_at(queue)));
    }

    fn restart(&mut self, queue: usize) {
        self.board.store(queue_at(queue) + QUEUE_TOKEN, 0u32);
        self.arm(queue);
    }
}

impl<B: Board> Drop for Ehci<B> {
    fn drop(&mut self) {
        if self.reset().is_err() {
            self.board.say(format_args!("the controller does not stop"));
        }
    }
}
