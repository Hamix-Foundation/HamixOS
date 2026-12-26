mod eeprom;
mod radio;
mod receive;
mod tables;
mod transmit;

use alloc::vec::Vec;

use crate::board::{Board, Fault};
use crate::wireless::Antenna;
use crate::{Station, is_station, station_words};
use eeprom::Eeprom;
use radio::Tuning;
use receive::Receiver;
use transmit::Transmitter;

pub use eeprom::{Detector, WORDS as EEPROM_WORDS};

pub const VENDOR: u16 = 0x168c;
pub const REGISTER_BYTES: usize = 0x10000;

const AR9285: u16 = 0x002b;
const VERSION_9285: u32 = 0xc0;
const FIRST_REVISION: u32 = 2;

const COMMAND: usize = 0x0008;
const COMMAND_RECEIVE: u32 = 1 << 2;
const COMMAND_STOP_RECEIVE: u32 = 1 << 5;
const CONFIGURATION: usize = 0x0014;
const INTERRUPTS_ON: usize = 0x0024;
const TRANSMIT_CONFIGURATION: usize = 0x0030;
const RECEIVE_CONFIGURATION: usize = 0x0034;
const BURST_MASK: u32 = 7;
const BURST_128: u32 = 5;
const TRIGGER_MASK: u32 = 0x3f0;
const TRIGGER_256: u32 = 0x40;
const TRANSMIT_TIMEOUT: usize = 0x0064;
const CARRIER_TIMEOUT: usize = 0x006c;
const INTERRUPT_STATUS: usize = 0x0080;
const INTERRUPT_MASK: usize = 0x00a0;
const QUEUE_OPTIONS: usize = 0x09c0;
const QUEUE_EARLY_STOP: u32 = 0x800;
const QUEUE_MASK: usize = 0x1000;
const QUEUES: usize = 10;
const CONTENTION: usize = 0x1040;
const CONTENTION_NORMAL: u32 = 15 | 1023 << 10 | 2 << 20;
const RETRIES: usize = 0x1080;
const RETRIES_NORMAL: u32 = 10 | 32 << 8 | 32 << 14;
const CHANNEL_TIME: usize = 0x10c0;
const CONTENTION_OPTIONS: usize = 0x1100;
const CONTENTION_BACKOFF: u32 = 0x1000 | 0x100 | 0x2;
const LIGHTS: usize = 0x1f04;
const LIGHTS_KEPT: u32 = 0xc00 | 0x380 | 0x70 | 0x8;
const LIGHTS_SLOW_CLOCK: u32 = 3;
const EEPROM: usize = 0x2000;
const EEPROM_FIRST_WORD: usize = 64;
const EEPROM_MAGIC: u16 = 0xa55a;
const BUS_RESET: usize = 0x4000;
const BUS_RESET_DMA: u32 = 1;
const BUS_RESET_HOST: u32 = 0x100;
const IDENTITY: usize = 0x4020;
const BUS_MODE: usize = 0x4024;
const BUS_PREFETCH: u32 = 4;
const BUS_FAULTS: usize = 0x4028;
const BUS_TIMEOUTS: u32 = 0x3000;
const BUS_FAULTS_ON: usize = 0x402c;
const PINS_ENABLE: usize = 0x4054;
const PINS_NO_DEBUG: u32 = 0x2_0000;
const EEPROM_STATUS: usize = 0x407c;
const EEPROM_BUSY: u32 = 0x1_0000 | 0x4_0000;
const OBSERVE: usize = 0x4080;
const OBSERVE_NORMAL: u32 = 8;
const CLOCK_RESET: usize = 0x7000;
const CLOCK_RESET_WARM: u32 = 1;
const CLOCK_RESET_COLD: u32 = 2;
const CLOCK_PLL: usize = 0x7014;
const CLOCK_PLL_40: u32 = 5 << 10 | 0x2c;
const CLOCK_POWER: usize = 0x7040;
const CLOCK_STATUS: usize = 0x7044;
const CLOCK_STATUS_MASK: u32 = 0xf;
const CLOCK_ON: u32 = 2;
const CLOCK_SLEEP: usize = 0x7048;
const CLOCK_DERIVED: u32 = 2;
const CLOCK_WAKE: usize = 0x704c;
const CLOCK_WAKE_ALWAYS: u32 = 3;
const ANALOG_IDENTITY: usize = 0x7868;
const STATION_LOW: usize = 0x8000;
const STATION_HIGH: usize = 0x8004;
const STATION_OPTIONS: u32 = 0x0080_0000 | 0x0800_0000 | 0x1000_0000 | 0x2000_0000;
const NETWORK_LOW: usize = 0x8008;
const NETWORK_HIGH: usize = 0x800c;
const SIGNAL_THRESHOLD: usize = 0x8018;
const SIGNAL_THRESHOLD_NORMAL: u32 = 0x700;
const FILTER: usize = 0x803c;
const FILTER_STATION: u32 = 1 | 1 << 1 | 1 << 2 | 1 << 4;
const DIAGNOSTICS: usize = 0x8048;
const NO_HARDWARE_CIPHER: u32 = 0x18;
const NO_RECEPTION: u32 = 0x0200_0020;
const DEFAULT_ANTENNA: usize = 0x8058;
const NETWORK_MASK_LOW: usize = 0x80e0;
const NETWORK_MASK_HIGH: usize = 0x80e4;
const NO_ANSWER: usize = 0x8108;
const NO_ANSWER_NORMAL: u32 = 2 | 5 << 3;
const RECEIVE_ERRORS: usize = 0x810c;
const RECEIVE_THRESHOLD: usize = 0x8114;
const RECEIVE_THRESHOLD_NORMAL: u32 = 0x200;
const SERVICE_CONTROL: usize = 0x8118;
const SERVICE_SELECT: usize = 0x811c;
const BURST_TIME: usize = 0x81ec;
const BURST_LIMITS: usize = 0x81f0;
const CHANNEL_WIDTH: usize = 0x8318;
const ANSWER_CHAINS: usize = 0x832c;
const TRANSMIT_BUFFER: usize = 0x8340;
const TRANSMIT_BUFFER_9285: u32 = 0x380;
const MAC_OPTIONS: usize = 0x8344;
const MAC_OPTIONS_CLEAR: u32 = 0x40 | 0x10_0000;
const MAC_OPTIONS_SET: u32 = 0x80;
const KEYS: usize = 0x8800;
const KEY_ENTRIES: usize = 128;
const KEY_BYTES: usize = 32;
const KEY_TYPE: usize = 20;
const KEY_NONE: u32 = 7;

const WAIT_POLLS: u32 = 1000;
const WAIT_INTERVAL: u32 = 100;
const FIRST_CHANNEL: u8 = 1;
const LAST_CHANNEL: u8 = 13;

pub const fn is_supported(device: u16) -> bool {
    device == AR9285
}

pub fn detector(words: &[u16; EEPROM_WORDS], channel: u8, overlap: u8) -> Option<Detector> {
    Some(Eeprom::parse(words)?.detector(radio::frequency(channel), overlap))
}

fn reach(board: &impl Board, register: usize, mask: u32, value: u32) -> Result<(), Fault> {
    match board.settles(WAIT_POLLS, WAIT_INTERVAL, |b| b.read32(register) & mask == value) {
        true => Ok(()),
        false => Err(Fault::Unresponsive),
    }
}

fn reset_mac(board: &impl Board, kind: u32) -> Result<(), Fault> {
    board.write32(CLOCK_WAKE, CLOCK_WAKE_ALWAYS);
    let has_timed_out = board.read32(BUS_FAULTS) & BUS_TIMEOUTS != 0;
    if has_timed_out {
        board.write32(BUS_FAULTS_ON, 0);
    }
    let host = if has_timed_out { BUS_RESET_HOST } else { 0 };
    board.write32(BUS_RESET, BUS_RESET_DMA | host);
    board.write32(CLOCK_RESET, kind);
    board.pause(100);
    board.write32(CLOCK_RESET, 0);
    reach(board, CLOCK_RESET, CLOCK_RESET_WARM | CLOCK_RESET_COLD, 0)?;
    board.write32(BUS_RESET, 0);
    Ok(())
}

fn power_on(board: &impl Board) -> Result<(), Fault> {
    board.write32(CLOCK_WAKE, CLOCK_WAKE_ALWAYS);
    board.write32(BUS_RESET, BUS_RESET_DMA);
    board.write32(CLOCK_POWER, 0);
    board.pause(2);
    board.write32(BUS_RESET, 0);
    board.write32(CLOCK_POWER, 1);
    wake(board)?;
    reset_mac(board, CLOCK_RESET_WARM)?;
    wake(board)
}

fn wake(board: &impl Board) -> Result<(), Fault> {
    board.change32(CLOCK_WAKE, 0, CLOCK_WAKE_ALWAYS);
    reach(board, CLOCK_STATUS, CLOCK_STATUS_MASK, CLOCK_ON)
}

fn read_word(board: &impl Board, word: usize) -> Result<u16, Fault> {
    board.read32(EEPROM + 4 * word);
    reach(board, EEPROM_STATUS, EEPROM_BUSY, 0)?;
    Ok(board.read32(EEPROM_STATUS) as u16)
}

fn read_eeprom(board: &impl Board) -> Result<Eeprom, Fault> {
    if read_word(board, 0)? != EEPROM_MAGIC {
        return Err(Fault::Unsupported);
    }
    let mut words = [0; EEPROM_WORDS];
    for (i, word) in words.iter_mut().enumerate() {
        *word = read_word(board, EEPROM_FIRST_WORD + i)?;
    }
    Eeprom::parse(&words).ok_or(Fault::Unsupported)
}

fn write_station(board: &impl Board, [low, high]: [usize; 2], station: Station, options: u32) {
    let (first, last) = station_words(station);
    board.write32(low, first);
    board.write32(high, last | options);
}

pub struct Atheros<B: Board> {
    board: B,
    eeprom: Eeprom,
    station: Station,
    is_xe: bool,
    channel: u8,
    receiver: Receiver<B::Memory>,
    transmitter: Transmitter<B::Memory>,
}

impl<B: Board> Atheros<B> {
    pub fn open(board: B, fallback: Station) -> Result<Self, Fault> {
        power_on(&board)?;
        let identity = board.read32(IDENTITY);
        let (version, revision) = (identity >> 12 & 0xf_ffc0, identity >> 8 & 0xf);
        if version != VERSION_9285 || revision < FIRST_REVISION {
            return Err(Fault::Unsupported);
        }
        let eeprom = read_eeprom(&board)?;
        let station = Some(eeprom.station()).filter(is_station).unwrap_or(fallback);
        let card = Self {
            is_xe: board.read32(ANALOG_IDENTITY) & 7 == 1,
            receiver: Receiver::new(&board)?,
            transmitter: Transmitter::new(&board)?,
            board,
            eeprom,
            station,
            channel: FIRST_CHANNEL,
        };
        card.start()?;
        Ok(card)
    }

    fn start(&self) -> Result<(), Fault> {
        let board = &self.board;
        let tuning = Tuning {
            eeprom: &self.eeprom,
            is_xe: self.is_xe,
        };
        board.write32(INTERRUPTS_ON, 0);
        let lights = board.read32(LIGHTS) & LIGHTS_KEPT;
        radio::silence(board);
        reset_mac(board, CLOCK_RESET_WARM | CLOCK_RESET_COLD)?;
        wake(board)?;
        board.write32(CLOCK_PLL, CLOCK_PLL_40);
        board.pause(1000);
        board.write32(CLOCK_SLEEP, CLOCK_DERIVED);
        board.change32(PINS_ENABLE, 0, PINS_NO_DEBUG);
        radio::load(board, &tuning);
        board.change32(DIAGNOSTICS, 0, NO_RECEPTION | NO_HARDWARE_CIPHER);
        board.change32(MAC_OPTIONS, MAC_OPTIONS_CLEAR, MAC_OPTIONS_SET);
        board.write32(CHANNEL_WIDTH, 0);
        board.write32(TRANSMIT_TIMEOUT, 25 << 16);
        board.write32(CARRIER_TIMEOUT, 0xf << 16);
        board.write32(ANSWER_CHAINS, 1);
        radio::prepare(board, &tuning, self.channel);
        self.identify();
        radio::set_channel(board, self.channel);
        self.set_queues();
        self.set_transfers();
        radio::activate(board, &tuning)?;
        board.write32(LIGHTS, lights | LIGHTS_SLOW_CLOCK);
        self.receiver.start(board);
        Ok(())
    }

    fn identify(&self) {
        let board = &self.board;
        write_station(board, [STATION_LOW, STATION_HIGH], self.station, STATION_OPTIONS);
        write_station(board, [NETWORK_LOW, NETWORK_HIGH], [0; 6], 0);
        write_station(board, [NETWORK_MASK_LOW, NETWORK_MASK_HIGH], [0xff; 6], 0);
        board.write32(DEFAULT_ANTENNA, 1);
        board.write32(INTERRUPT_STATUS, u32::MAX);
        board.write32(SIGNAL_THRESHOLD, SIGNAL_THRESHOLD_NORMAL);
        for entry in 0..KEY_ENTRIES {
            let key = KEYS + entry * KEY_BYTES;
            for at in (0..KEY_BYTES).step_by(4) {
                board.write32(key + at, if at == KEY_TYPE { KEY_NONE } else { 0 });
            }
        }
        board.write32(FILTER, FILTER_STATION);
        board.write32(RECEIVE_ERRORS, 0);
    }

    fn set_queues(&self) {
        let board = &self.board;
        for queue in 0..QUEUES {
            board.write32(QUEUE_MASK + 4 * queue, 1 << queue);
        }
        board.write32(CONTENTION, CONTENTION_NORMAL);
        board.write32(RETRIES, RETRIES_NORMAL);
        board.write32(QUEUE_OPTIONS, QUEUE_EARLY_STOP);
        board.write32(CONTENTION_OPTIONS, CONTENTION_BACKOFF);
        board.write32(CHANNEL_TIME, 0);
        board.write32(INTERRUPT_MASK, 0);
        board.write32(SERVICE_CONTROL, 0x100aa);
        board.write32(SERVICE_SELECT, 0x3210);
        board.write32(NO_ANSWER, NO_ANSWER_NORMAL);
        board.write32(BURST_TIME, 0xff);
        for limit in 0..4 {
            board.write32(BURST_LIMITS + 4 * limit, u32::MAX);
        }
    }

    fn set_transfers(&self) {
        let board = &self.board;
        board.change32(CONFIGURATION, 0x20, 0);
        board.change32(BUS_MODE, 0, BUS_PREFETCH);
        board.change32(
            TRANSMIT_CONFIGURATION,
            BURST_MASK | TRIGGER_MASK,
            BURST_128 | TRIGGER_256,
        );
        board.change32(RECEIVE_CONFIGURATION, BURST_MASK, BURST_128);
        board.write32(RECEIVE_THRESHOLD, RECEIVE_THRESHOLD_NORMAL);
        board.write32(TRANSMIT_BUFFER, TRANSMIT_BUFFER_9285);
        board.write32(OBSERVE, OBSERVE_NORMAL);
    }

    fn move_to(&mut self, channel: u8) -> Result<(), Fault> {
        self.transmitter.drain(&self.board)?;
        self.board.change32(DIAGNOSTICS, 0, NO_RECEPTION);
        self.board.write32(COMMAND, COMMAND_STOP_RECEIVE);
        reach(&self.board, COMMAND, COMMAND_RECEIVE, 0)?;
        radio::retune(&self.board, &self.eeprom, channel)
    }
}

impl<B: Board> Antenna for Atheros<B> {
    fn name(&self) -> &'static str {
        "atheros ar9285"
    }

    fn station(&self) -> Station {
        self.station
    }

    fn tune(&mut self, channel: u8) {
        if channel == self.channel || !(FIRST_CHANNEL..=LAST_CHANNEL).contains(&channel) {
            return;
        }
        let moved = self.move_to(channel);
        self.channel = channel;
        self.receiver.rewind();
        match moved {
            Ok(()) => self.receiver.start(&self.board),
            Err(_) => {
                self.transmitter.rewind();
                let _ = self.start();
            }
        }
    }

    fn follow(&mut self, network: Option<Station>) {
        let network = network.unwrap_or_default();
        write_station(&self.board, [NETWORK_LOW, NETWORK_HIGH], network, 0);
    }

    fn can_transmit(&mut self) -> bool {
        self.transmitter.has_room()
    }

    fn transmit(&mut self, frame: &[u8]) -> bool {
        self.transmitter.send(&self.board, frame)
    }

    fn receive(&mut self) -> Option<(Vec<u8>, i8)> {
        self.receiver.take(&self.board)
    }

    fn acknowledge(&mut self) {}
}

fn header_bytes(control: &[u8; 2]) -> usize {
    const DATA: u8 = 2;
    const SERVICE: u8 = 0x80;
    const RELAYED: u8 = 3;
    let is_data = control[0] >> 2 & 3 == DATA;
    let relay = if control[1] & RELAYED == RELAYED { 6 } else { 0 };
    let service = if control[0] & SERVICE != 0 { 2 } else { 0 };
    match is_data {
        true => 24 + relay + service,
        false => 24,
    }
}

fn padding(header: usize) -> usize {
    header.next_multiple_of(4) - header
}

fn low_address(address: u64) -> Result<u32, Fault> {
    u32::try_from(address).map_err(|_| Fault::Unsupported)
}
