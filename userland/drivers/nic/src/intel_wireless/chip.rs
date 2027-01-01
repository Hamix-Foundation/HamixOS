use core::ops::RangeInclusive;

use crate::board::{Board, Fault, Memory};

const CONFIGURATION: usize = 0x000;
const COALESCING: usize = 0x004;
const CAUSES: usize = 0x008;
const CAUSE_MASK: usize = 0x00c;
const TRANSFER_CAUSES: usize = 0x010;
const RESET: usize = 0x020;
const CONTROL: usize = 0x024;
const REVISION: usize = 0x028;
const LINK_STATES: usize = 0x03c;
const DRIVER_FLAGS_CLEAR: usize = 0x05c;
const MAILBOX_SET: usize = 0x088;
const SHADOW_REGISTERS: usize = 0x0a8;
const LINK_WORKAROUNDS: usize = 0x100;
const EVENT_TIMER: usize = 0x240;
const LINK_POWER: usize = 0x250;
const MEMORY_WRITE_ADDRESS: usize = 0x410;
const MEMORY_WRITE: usize = 0x418;
const PERIPHERY_WRITE_ADDRESS: usize = 0x444;
const PERIPHERY_READ_ADDRESS: usize = 0x448;
const PERIPHERY_WRITE: usize = 0x44c;
const PERIPHERY_READ: usize = 0x450;
const QUEUE_POINTER: usize = 0x460;
const LOAD_DESCRIPTOR: usize = 0x1948;
const KEEP_WARM: usize = 0x197c;
const LOAD_TARGET: usize = 0x19c8;
const QUEUE_BASES: usize = 0x19d0;
const LOADED_SECTIONS: usize = 0x1af0;
const RECEIVE_STATUS_BASE: usize = 0x1bc0;
const RECEIVE_BASE: usize = 0x1bc4;
const RECEIVE_WRITE: usize = 0x1bc8;
const RECEIVE_READ: usize = 0x1bcc;
const RECEIVE_CONFIGURATION: usize = 0x1c00;
const RECEIVE_CHANNEL_WRITE: usize = 0x1c08;
const RECEIVE_FLUSH: usize = 0x1c10;
const RECEIVE_STATUS: usize = 0x1c44;
const TRANSMIT_CONFIGURATION: usize = 0x1d00;
const TRANSMIT_BUFFER_STATUS: usize = 0x1d08;
const TRANSMIT_WORKAROUNDS: usize = 0x1e98;
const TRANSMIT_STATUS: usize = 0x1eb0;
const CHANNEL_STRIDE: usize = 0x20;
const CHANNELS: usize = 8;
const LOAD_CHANNEL: usize = 9;

const CONFIGURATION_STEP: u32 = 0xf | 0x300 | 0xfc00;
const CONFIGURATION_WAKE: u32 = 0x0008_0000;
const CONFIGURATION_READY: u32 = 0x0040_0000;
const CONFIGURATION_PREPARE: u32 = 0x0800_0000;
const CONFIGURATION_WAKE_EVENTS: u32 = 0x1000_0000;
const RESET_ALL: u32 = 0x80;
const RESET_MASTER_IDLE: u32 = 0x100;
const RESET_STOP_MASTER: u32 = 0x200;
const CONTROL_CLOCK_READY: u32 = 0x01;
const CONTROL_INITIALIZED: u32 = 0x04;
const CONTROL_ACCESS_REQUEST: u32 = 0x08;
const CONTROL_FALLING_ASLEEP: u32 = 0x10;
const CONTROL_RADIO_ALLOWED: u32 = 0x0800_0000;
const LINK_NO_SHALLOW_SLEEP: u32 = 0x02;
const LINK_WAKE_WITHOUT_SLEEP: u32 = 0x0080_0000;
const EVENT_TIMER_VALUE: u32 = 0xffff_0000;
const LINK_POWER_DISABLED: u32 = 0x8000_0000;
const MAILBOX_ALIVE: u32 = 0x20;
const FLAG_RADIO_KILLED: u32 = 0x02;
const FLAG_COMMANDS_BLOCKED: u32 = 0x04;
const SHADOW_ALL: u32 = 0x800f_ffff;
const COALESCING_TIME: u8 = 0x40;
const CAUSE_RECEIVED: u32 = 1 << 31;
const CAUSE_HARDWARE: u32 = 1 << 29;
const CAUSE_TRANSFERRED: u32 = 1 << 27;
const CAUSE_SOFTWARE: u32 = 1 << 25;
const CAUSES_WHILE_STARTING: u32 = CAUSE_TRANSFERRED | CAUSE_HARDWARE | CAUSE_SOFTWARE;
const TRANSFER_RECEIVED: u32 = 1 << 30 | 1 << 17 | 1 << 16;
const TRANSFER_SENT: u32 = 1 << 1 | 1 << 0;
const LOST: u32 = 0xffff_ffff;

const CHANNEL_ENABLE: u32 = 0x8000_0000;
const CHANNEL_CREDIT: u32 = 0x08;
const CHANNEL_NOTIFY_AT_END: u32 = 0x0010_0000;
const LOAD_VALID: u32 = 1 << 20 | 1 << 12 | 3;
const RECEIVE_ENABLE: u32 = 0x8000_0000;
const RECEIVE_ENTRIES_LOG: u32 = 8 << 20;
const RECEIVE_NOTIFY_HOST: u32 = 0x1000;
const RECEIVE_TIMEOUT: u32 = 0x11 << 4;
const RECEIVE_KEEP_WHEN_EMPTY: u32 = 0x04;
const RECEIVE_IDLE: u32 = 0x0100_0000;
const RECEIVE_FIRST_WRITE: u32 = 8;
const TRANSMIT_AUTOMATIC_RETRY: u32 = 0x02;

const RELEASE_PROCESSOR: u32 = 0x300c;
const RELEASE_PROCESSOR_BIT: u32 = 0x0100_0000;
const POWER_MANAGER: u32 = 0xa0_3030;
const POWER_MANAGER_ENABLE: u32 = 0x8000_0000;
const HARDWARE_STEP: u32 = 0xa2_00b0;
const HARDWARE_STEP_SHIFT: u32 = 24;
const STEP_C_MARK: u32 = 3;
const STEP_C: u32 = 2;
const LARGE_ADDRESSES: u32 = 0xa0_1ff8;
const LARGE_ADDRESSES_BIT: u32 = 1;
const LARGE_ADDRESS_RANGE: RangeInclusive<u32> = 0x4_0000..=0x5_7fff;
const STATION_HIGH: u32 = 0xa0_3080;
const STATION_LOW: u32 = 0xa0_3084;
const SCHEDULER: u32 = 0xa0_2c00;
const SCHEDULER_MEMORY: u32 = SCHEDULER;
const SCHEDULER_TABLE: u32 = SCHEDULER + 0x08;
const SCHEDULER_ACTIVE_FIFOS: u32 = SCHEDULER + 0x10;
const SCHEDULER_READ_POINTERS: u32 = SCHEDULER + 0x68;
const SCHEDULER_QUEUE_STATUS: u32 = SCHEDULER + 0x10c;
const SCHEDULER_CONTROL: u32 = SCHEDULER + 0x1a8;
const SCHEDULER_CHAIN: u32 = SCHEDULER + 0x244;
const SCHEDULER_AGGREGATED: u32 = SCHEDULER + 0x248;
const SCHEDULER_ENABLED: u32 = SCHEDULER + 0x254;
const SCHEDULER_CONTROL_BITS: u32 = 1 << 18 | 1;
const SCHEDULER_CONTEXTS: u32 = 0x600;
const SCHEDULER_MEMORY_END: u32 = 0x808;
const QUEUE_STATUS_CHANGE: u32 = 1 << 19;
const QUEUE_STATUS_ACTIVE: u32 = 0x017f_0000 | 1 << 4 | 1 << 3;
const QUEUE_WINDOW: u32 = 64 << 16 | 64;
const PERIPHERY_WORDS: u32 = 3 << 24;
const PERIPHERY_MASK: u32 = 0x000f_ffff;

const POLL: u32 = 10;
const LONG_POLL: u32 = 200;
const RESET_TIME: u32 = 5000;
const ADDRESS_LIMIT: u64 = 1 << 36;

pub const REGISTER_BYTES: usize = 0x2000;
pub const LOAD_BYTES: usize = 0x8000;
pub const COMMAND_FIFO: u32 = 7;

pub struct Chip<B> {
    pub board: B,
}

#[derive(Clone, Copy)]
pub struct RadioShape {
    pub kind: u32,
    pub step: u32,
    pub dash: u32,
}

pub fn dma_address(address: u64) -> Result<u64, Fault> {
    (address < ADDRESS_LIMIT).then_some(address).ok_or(Fault::Unsupported)
}

impl<B: Board> Chip<B> {
    fn set(&self, at: usize, bits: u32) {
        self.board.change32(at, 0, bits);
    }

    fn clear(&self, at: usize, bits: u32) {
        self.board.change32(at, bits, 0);
    }

    fn waits(&self, at: usize, mask: u32, wanted: u32, polls: u32) -> bool {
        self.board
            .settles(polls, POLL, |board| board.read32(at) & mask == wanted)
    }

    fn awake<T>(&self, work: impl FnOnce(&Self) -> T) -> Result<T, Fault> {
        self.set(CONTROL, CONTROL_ACCESS_REQUEST);
        self.board.pause(2);
        let mask = CONTROL_CLOCK_READY | CONTROL_FALLING_ASLEEP;
        let is_awake = self.waits(CONTROL, mask, CONTROL_CLOCK_READY, 15_000);
        let result = is_awake.then(|| work(self)).ok_or(Fault::Unresponsive);
        self.clear(CONTROL, CONTROL_ACCESS_REQUEST);
        result
    }

    fn periphery(&self, address: u32) -> u32 {
        self.board
            .write32(PERIPHERY_READ_ADDRESS, address & PERIPHERY_MASK | PERIPHERY_WORDS);
        self.board.read32(PERIPHERY_READ)
    }

    fn put_periphery(&self, address: u32, value: u32) {
        self.board
            .write32(PERIPHERY_WRITE_ADDRESS, address & PERIPHERY_MASK | PERIPHERY_WORDS);
        self.board.write32(PERIPHERY_WRITE, value);
    }

    fn put_memory(&self, address: u32, words: impl Iterator<Item = u32>) {
        self.board.write32(MEMORY_WRITE_ADDRESS, address);
        for word in words {
            self.board.write32(MEMORY_WRITE, word);
        }
    }

    fn reports_ready(&self) -> bool {
        self.set(CONFIGURATION, CONFIGURATION_READY);
        let is_ready = self.waits(CONFIGURATION, CONFIGURATION_READY, CONFIGURATION_READY, 5);
        if is_ready {
            self.set(MAILBOX_SET, MAILBOX_ALIVE);
        }
        is_ready
    }

    pub fn prepare(&self) -> Result<(), Fault> {
        if self.reports_ready() {
            return Ok(());
        }
        self.set(LINK_POWER, LINK_POWER_DISABLED);
        self.board.pause(1000);
        for _ in 0..10 {
            self.set(CONFIGURATION, CONFIGURATION_PREPARE);
            if self.board.settles(75, LONG_POLL, |_| self.reports_ready()) {
                return Ok(());
            }
            self.board.pause(25_000);
        }
        Err(Fault::Unresponsive)
    }

    fn power_up(&self) -> Result<(), Fault> {
        self.set(LINK_WORKAROUNDS, LINK_WAKE_WITHOUT_SLEEP);
        self.set(EVENT_TIMER, EVENT_TIMER_VALUE);
        self.set(CONFIGURATION, CONFIGURATION_WAKE);
        self.set(LINK_STATES, LINK_NO_SHALLOW_SLEEP);
        self.set(CONTROL, CONTROL_INITIALIZED);
        self.waits(CONTROL, CONTROL_CLOCK_READY, CONTROL_CLOCK_READY, 2500)
            .then_some(())
            .ok_or(Fault::Unresponsive)
    }

    pub fn reset(&self) -> Result<(), Fault> {
        self.prepare()?;
        self.board.write32(RESET, RESET_ALL);
        self.board.pause(RESET_TIME);
        self.power_up()
    }

    pub fn step(&self) -> Result<u32, Fault> {
        let revision = self.board.read32(REVISION);
        if revision == LOST {
            return Err(Fault::Unresponsive);
        }
        let mark = self.awake(|chip| {
            chip.put_periphery(POWER_MANAGER, chip.periphery(POWER_MANAGER) | POWER_MANAGER_ENABLE);
            chip.periphery(HARDWARE_STEP) >> HARDWARE_STEP_SHIFT & 0xf
        })?;
        Ok(if mark == STEP_C_MARK { STEP_C } else { revision & 3 })
    }

    pub fn is_radio_allowed(&self) -> bool {
        self.board.read32(CONTROL) & CONTROL_RADIO_ALLOWED != 0
    }

    fn stop_receiving(&self) {
        self.board.write32(RECEIVE_CONFIGURATION, 0);
        self.waits(RECEIVE_STATUS, RECEIVE_IDLE, RECEIVE_IDLE, 1000);
    }

    pub fn stop(&self) {
        self.board.write32(CAUSE_MASK, 0);
        let _ = self.awake(|chip| {
            chip.put_periphery(SCHEDULER_ACTIVE_FIFOS, 0);
            for channel in 0..CHANNELS {
                let idle = 1 << channel << 16;
                chip.board.write32(TRANSMIT_CONFIGURATION + channel * CHANNEL_STRIDE, 0);
                chip.waits(TRANSMIT_STATUS, idle, idle, 400);
            }
            chip.stop_receiving();
        });
        self.set(LINK_POWER, LINK_POWER_DISABLED);
        self.set(CONFIGURATION, CONFIGURATION_PREPARE | CONFIGURATION_WAKE_EVENTS);
        self.board.pause(1000);
        self.clear(LINK_POWER, LINK_POWER_DISABLED);
        self.board.pause(RESET_TIME);
        self.set(RESET, RESET_STOP_MASTER);
        self.waits(RESET, RESET_MASTER_IDLE, RESET_MASTER_IDLE, 10);
        self.clear(CONTROL, CONTROL_INITIALIZED);
        self.board.write32(RESET, RESET_ALL);
        self.board.pause(RESET_TIME);
    }

    pub fn configure(&self, step: u32, radio: RadioShape) -> Result<(), Fault> {
        self.board.write32(CAUSES, LOST);
        self.power_up()?;
        let shape = step << 2 | radio.kind << 10 | radio.dash << 12 | radio.step << 14;
        self.board.change32(CONFIGURATION, CONFIGURATION_STEP, shape);
        Ok(())
    }

    pub fn attach_receiver(&self, entries: u64, status: u64) -> Result<(), Fault> {
        let entries = dma_address(entries)?;
        let status = dma_address(status)?;
        self.awake(|chip| {
            chip.stop_receiving();
            for register in [RECEIVE_CHANNEL_WRITE, RECEIVE_FLUSH, RECEIVE_READ, RECEIVE_WRITE] {
                chip.board.write32(register, 0);
            }
            chip.board.write32(RECEIVE_BASE, (entries >> 8) as u32);
            chip.board.write32(RECEIVE_STATUS_BASE, (status >> 4) as u32);
            let mode = RECEIVE_ENABLE | RECEIVE_KEEP_WHEN_EMPTY | RECEIVE_NOTIFY_HOST;
            chip.board
                .write32(RECEIVE_CONFIGURATION, mode | RECEIVE_TIMEOUT | RECEIVE_ENTRIES_LOG);
            chip.board.write8(COALESCING, COALESCING_TIME);
        })?;
        self.board.write32(RECEIVE_WRITE, RECEIVE_FIRST_WRITE);
        Ok(())
    }

    pub fn attach_transmitter(&self, keep_warm: u64, queues: &[(usize, u64)]) -> Result<(), Fault> {
        let keep_warm = dma_address(keep_warm)?;
        self.awake(|chip| {
            chip.put_periphery(SCHEDULER_ACTIVE_FIFOS, 0);
            chip.board.write32(KEEP_WARM, (keep_warm >> 4) as u32);
            for &(queue, ring) in queues {
                chip.board.write32(QUEUE_BASES + queue * 4, (ring >> 8) as u32);
            }
            chip.put_periphery(
                SCHEDULER_CONTROL,
                chip.periphery(SCHEDULER_CONTROL) | SCHEDULER_CONTROL_BITS,
            );
        })?;
        self.set(SHADOW_REGISTERS, SHADOW_ALL);
        Ok(())
    }

    pub fn allow_loading(&self) -> Result<(), Fault> {
        self.board
            .write32(DRIVER_FLAGS_CLEAR, FLAG_RADIO_KILLED | FLAG_COMMANDS_BLOCKED);
        self.board.write32(CAUSES, LOST);
        self.board.write32(TRANSFER_CAUSES, LOST);
        self.board.write32(CAUSE_MASK, CAUSES_WHILE_STARTING);
        self.awake(|chip| chip.put_periphery(RELEASE_PROCESSOR, RELEASE_PROCESSOR_BIT))
    }

    fn change_periphery(&self, address: u32, clear: u32, set: u32) -> Result<(), Fault> {
        self.awake(|chip| chip.put_periphery(address, chip.periphery(address) & !clear | set))
    }

    pub fn load(&self, target: u32, source: u64, length: usize) -> Result<(), Fault> {
        let source = dma_address(source)?;
        let is_large = LARGE_ADDRESS_RANGE.contains(&target);
        if is_large {
            self.change_periphery(LARGE_ADDRESSES, 0, LARGE_ADDRESSES_BIT)?;
        }
        let configuration = TRANSMIT_CONFIGURATION + LOAD_CHANNEL * CHANNEL_STRIDE;
        self.awake(|chip| {
            chip.board.write32(configuration, 0);
            chip.board.write32(LOAD_TARGET, target);
            chip.board.write32(LOAD_DESCRIPTOR, source as u32);
            chip.board
                .write32(LOAD_DESCRIPTOR + 4, (source >> 32) as u32 & 0xf | (length as u32) << 4);
            chip.board
                .write32(TRANSMIT_BUFFER_STATUS + LOAD_CHANNEL * CHANNEL_STRIDE, LOAD_VALID);
            chip.board
                .write32(configuration, CHANNEL_ENABLE | CHANNEL_NOTIFY_AT_END);
        })?;
        let is_loaded = self.board.settles(100_000, POLL, |board| {
            board.read32(CAUSES) & CAUSE_TRANSFERRED != 0 || board.read32(TRANSFER_CAUSES) & TRANSFER_SENT != 0
        });
        self.board.write32(TRANSFER_CAUSES, TRANSFER_SENT);
        self.board.write32(CAUSES, CAUSE_TRANSFERRED);
        if is_large {
            self.change_periphery(LARGE_ADDRESSES, LARGE_ADDRESSES_BIT, 0)?;
        }
        is_loaded.then_some(()).ok_or(Fault::Unresponsive)
    }

    pub fn mark_section(&self, processor: usize, count: usize) -> Result<(), Fault> {
        let loaded = ((1u32 << count.min(16)) - 1) << (16 * processor);
        self.awake(|chip| chip.set(LOADED_SECTIONS, loaded))
    }

    pub fn finish_processor(&self, processor: usize) -> Result<(), Fault> {
        let done = if processor == 0 { 0xffff } else { 0xffff_ffff };
        self.awake(|chip| chip.board.write32(LOADED_SECTIONS, done))
    }

    pub fn start_scheduler(&self, base: u32, table: u64, command_queue: u32) -> Result<(), Fault> {
        let table = dma_address(table)?;
        self.awake(|chip| {
            let _ = chip.periphery(SCHEDULER_MEMORY);
            let words = (SCHEDULER_MEMORY_END - SCHEDULER_CONTEXTS) / 4;
            chip.put_memory(base + SCHEDULER_CONTEXTS, (0..words).map(|_| 0));
            chip.put_periphery(SCHEDULER_TABLE, (table >> 10) as u32);
            chip.put_periphery(SCHEDULER_CHAIN, 0);
            chip.activate(base, command_queue);
            chip.put_periphery(SCHEDULER_ACTIVE_FIFOS, 0xff);
            for channel in 0..CHANNELS {
                let at = TRANSMIT_CONFIGURATION + channel * CHANNEL_STRIDE;
                chip.board.write32(at, CHANNEL_ENABLE | CHANNEL_CREDIT);
            }
            chip.set(TRANSMIT_WORKAROUNDS, TRANSMIT_AUTOMATIC_RETRY);
        })
    }

    fn activate(&self, base: u32, queue: u32) {
        self.point(queue as usize, 0);
        let status = SCHEDULER_QUEUE_STATUS + queue * 4;
        self.put_periphery(status, QUEUE_STATUS_CHANGE);
        self.put_periphery(
            SCHEDULER_AGGREGATED,
            self.periphery(SCHEDULER_AGGREGATED) & !(1 << queue),
        );
        self.put_periphery(SCHEDULER_READ_POINTERS + queue * 4, 0);
        self.put_memory(base + SCHEDULER_CONTEXTS + queue * 8, [0, QUEUE_WINDOW].into_iter());
        self.put_periphery(status, QUEUE_STATUS_ACTIVE | COMMAND_FIFO);
        self.put_periphery(SCHEDULER_ENABLED, self.periphery(SCHEDULER_ENABLED) | 1 << queue);
    }

    pub fn point(&self, queue: usize, index: usize) {
        B::Memory::settle();
        self.board.write32(QUEUE_POINTER, (queue << 8 | index) as u32);
    }

    pub fn return_buffers(&self, closed: usize, entries: usize) {
        let last = (closed + entries - 1) % entries;
        self.board.write32(RECEIVE_WRITE, last as u32 & !7);
    }

    pub fn causes(&self) -> u32 {
        self.board.read32(CAUSES)
    }

    pub fn has_failed(&self) -> bool {
        let causes = self.causes();
        causes == LOST || causes & (CAUSE_HARDWARE | CAUSE_SOFTWARE) != 0
    }

    pub fn listen(&self) {
        self.board
            .write32(CAUSE_MASK, CAUSE_RECEIVED | CAUSE_HARDWARE | CAUSE_SOFTWARE);
    }

    pub fn acknowledge(&self) {
        self.board.write32(CAUSE_MASK, 0);
        self.board
            .write32(CAUSES, !(CAUSE_HARDWARE | CAUSE_SOFTWARE | CAUSE_TRANSFERRED));
        self.board.write32(TRANSFER_CAUSES, TRANSFER_RECEIVED);
        self.listen();
    }

    pub fn stored_station(&self) -> Result<[u8; 6], Fault> {
        self.awake(|chip| {
            let [d, c, b, a] = chip.periphery(STATION_HIGH).to_le_bytes();
            let [f, e, ..] = chip.periphery(STATION_LOW).to_le_bytes();
            [a, b, c, d, e, f]
        })
    }
}
