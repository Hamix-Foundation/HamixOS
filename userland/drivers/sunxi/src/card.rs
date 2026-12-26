use crate::Soc;

const CONTROL: u32 = 0x00;
const CLOCK: u32 = 0x04;
const TIMEOUT: u32 = 0x08;
const WIDTH: u32 = 0x0c;
const BLOCK_SIZE: u32 = 0x10;
const BYTE_COUNT: u32 = 0x14;
const COMMAND: u32 = 0x18;
const ARGUMENT: u32 = 0x1c;
const RESPONSE: u32 = 0x20;
const INTERRUPT_MASK: u32 = 0x30;
const EVENTS: u32 = 0x38;
const STATUS: u32 = 0x3c;
const FIFO_LEVELS: u32 = 0x40;
const FUNCTIONS: u32 = 0x44;
const DEBUG: u32 = 0x50;
const TIMING: u32 = 0x5c;
const SAMPLE_DELAY: u32 = 0x144;
const FIFO: u32 = 0x200;

const RESET_ALL: u32 = 0b111;
const FIFO_BY_CPU: u32 = 1 << 31;
const CLOCK_MASKS_DATA: u32 = 1 << 31;
const CLOCK_RUNS: u32 = 1 << 16;
const NEW_TIMING: u32 = 1 << 31;
const SOFTWARE_DELAY: u32 = 1 << 7;
const FIFO_LEVEL_DEFAULTS: u32 = 0x2007_0008;
const DEBUG_DEFAULT: u32 = 0xdeb;
const FUNCTION_DEFAULT: u32 = 0xceaa << 16;

const HAS_RESPONSE: u32 = 1 << 6;
const LONG_RESPONSE: u32 = 1 << 7;
const CHECK_RESPONSE: u32 = 1 << 8;
const HAS_DATA: u32 = 1 << 9;
const TO_CARD: u32 = 1 << 10;
const STOP_AFTER: u32 = 1 << 12;
const WAIT_PREVIOUS: u32 = 1 << 13;
const ABORT: u32 = 1 << 14;
const WAKE_CARD: u32 = 1 << 15;
const ONLY_CLOCK: u32 = 1 << 21;
const START: u32 = 1 << 31;

const COMMAND_DONE: u32 = 1 << 2;
const DATA_DONE: u32 = 1 << 3;
const STOP_DONE: u32 = 1 << 14;
const FAILURES: u32 = 1 << 1 | 1 << 6 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 11 | 1 << 12 | 1 << 13 | 1 << 15;

const FIFO_EMPTY: u32 = 1 << 2;
const FIFO_FULL: u32 = 1 << 3;
const CARD_BUSY: u32 = 1 << 9;

const DIVIDER_IDENTIFY: u32 = 63;
const DIVIDER_DEFAULT: u32 = 1;
const DIVIDER_HIGH_SPEED: u32 = 0;

const GO_IDLE: u32 = 0;
const ALL_SEND_ID: u32 = 2;
const SEND_ADDRESS: u32 = 3;
const SWITCH_FUNCTION: u32 = 6;
const APP_SET_WIDTH: u32 = 6;
const SELECT_CARD: u32 = 7;
const SEND_CONDITION: u32 = 8;
const SEND_CARD_DATA: u32 = 9;
const STOP_TRANSMISSION: u32 = 12;
const SEND_STATUS: u32 = 13;
const SET_BLOCK_LENGTH: u32 = 16;
const READ_ONE: u32 = 17;
const READ_MANY: u32 = 18;
const WRITE_ONE: u32 = 24;
const WRITE_MANY: u32 = 25;
const APP_OPERATING_CONDITION: u32 = 41;
const APP_COMMAND: u32 = 55;

const CONDITION_PATTERN: u32 = 0x1aa;
const CONDITION_MASK: u32 = 0xfff;
const VOLTAGES: u32 = 0x00ff_8000;
const HIGH_CAPACITY: u32 = 1 << 30;
const POWERED_UP: u32 = 1 << 31;
const FOUR_LINES: u32 = 2;
const WIDTH_FOUR: u32 = 1;
const HIGH_SPEED_SWITCH: u32 = 0x80ff_fff1;
const SWITCH_BYTES: usize = 64;
const SWITCH_RESULT_BYTE: usize = 16;
const SWITCHED_TO_HIGH_SPEED: u8 = 1;
const STATUS_ERRORS: u32 = 0xfdf9_8008;
const READY_FOR_DATA: u32 = 1 << 8;
const WRITE_PROTECTED: u32 = 0b11 << 12;

const POLL_MICROSECONDS: u32 = 10;
const COMMAND_POLLS: u32 = 25_000;
const BUSY_POLLS: u32 = 100_000;
const POWER_UP_TRIES: u32 = 200;
const POWER_UP_MICROSECONDS: u32 = 10_000;
const FIFO_SPINS: u32 = 50_000_000;
const ATTEMPTS: u32 = 3;

pub const SECTOR: usize = 512;
const WORD: usize = size_of::<u32>();
const MOST_SECTORS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardError {
    Unresponsive,
    Absent,
    Unsupported,
    Transfer,
    OutOfRange,
}

#[derive(Clone, Copy)]
enum Reply {
    None,
    Short,
    Unchecked,
    Long,
}

impl Reply {
    const fn flags(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Short => HAS_RESPONSE | CHECK_RESPONSE,
            Self::Unchecked => HAS_RESPONSE,
            Self::Long => HAS_RESPONSE | LONG_RESPONSE | CHECK_RESPONSE,
        }
    }
}

enum Data<'a> {
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

impl Data<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Read(bytes) => bytes.len(),
            Self::Write(bytes) => bytes.len(),
        }
    }
}

struct Host<S> {
    soc: S,
    base: u32,
    divider: u32,
    width: u32,
}

impl<S: Soc> Host<S> {
    fn read(&self, register: u32) -> u32 {
        self.soc.read(self.base + register)
    }

    fn write(&self, register: u32, value: u32) {
        self.soc.write(self.base + register, value);
    }

    fn settles(&self, polls: u32, mut settled: impl FnMut(&Self) -> bool) -> bool {
        (0..polls).any(|_| {
            settled(self) || {
                self.soc.pause(POLL_MICROSECONDS);
                false
            }
        })
    }

    fn reset(&self) -> Result<(), CardError> {
        self.write(CONTROL, RESET_ALL);
        if !self.settles(COMMAND_POLLS, |h| h.read(CONTROL) & RESET_ALL == 0) {
            return Err(CardError::Unresponsive);
        }
        self.write(FIFO_LEVELS, FIFO_LEVEL_DEFAULTS);
        self.write(TIMEOUT, u32::MAX);
        self.write(INTERRUPT_MASK, 0);
        self.write(EVENTS, u32::MAX);
        self.write(DEBUG, DEBUG_DEFAULT);
        self.write(FUNCTIONS, FUNCTION_DEFAULT);
        self.write(CONTROL, FIFO_BY_CPU);
        self.write(WIDTH, self.width);
        self.start_clock()
    }

    fn latch_clock(&self, clock: u32) -> Result<(), CardError> {
        self.write(CLOCK, clock | CLOCK_MASKS_DATA);
        self.write(COMMAND, START | ONLY_CLOCK | WAIT_PREVIOUS);
        if !self.settles(COMMAND_POLLS, |h| h.read(COMMAND) & START == 0) {
            return Err(CardError::Unresponsive);
        }
        self.write(EVENTS, u32::MAX);
        self.write(CLOCK, clock);
        Ok(())
    }

    fn start_clock(&self) -> Result<(), CardError> {
        self.latch_clock(self.divider)?;
        self.write(TIMING, self.read(TIMING) | NEW_TIMING);
        self.write(SAMPLE_DELAY, SOFTWARE_DELAY);
        self.latch_clock(self.divider | CLOCK_RUNS)
    }

    fn wait_event(&self, event: u32) -> Result<(), CardError> {
        let mut seen = 0;
        self.settles(COMMAND_POLLS, |h| {
            seen = h.read(EVENTS);
            seen & (event | FAILURES) != 0
        });
        match seen & FAILURES == 0 && seen & event != 0 {
            true => Ok(()),
            false => Err(CardError::Transfer),
        }
    }

    fn wait_fifo(&self, blocked: u32) -> Result<(), CardError> {
        for _ in 0..FIFO_SPINS {
            if self.read(STATUS) & blocked == 0 {
                return Ok(());
            }
            if self.read(EVENTS) & FAILURES != 0 {
                break;
            }
            core::hint::spin_loop();
        }
        Err(CardError::Transfer)
    }

    fn command(&self, index: u32, argument: u32, reply: Reply, extra: u32) -> Result<u32, CardError> {
        self.write(EVENTS, u32::MAX);
        self.write(ARGUMENT, argument);
        self.write(COMMAND, START | index | reply.flags() | extra);
        self.wait_event(COMMAND_DONE)?;
        Ok(self.read(RESPONSE))
    }

    fn app_command(&self, address: u32, index: u32, argument: u32, reply: Reply) -> Result<u32, CardError> {
        self.command(APP_COMMAND, address, Reply::Short, 0)?;
        self.command(index, argument, reply, 0)
    }

    fn data_command(&self, index: u32, argument: u32, mut data: Data, block: usize) -> Result<(), CardError> {
        let length = data.len();
        let many = length > block;
        self.write(BLOCK_SIZE, block as u32);
        self.write(BYTE_COUNT, length as u32);
        self.write(EVENTS, u32::MAX);
        self.write(ARGUMENT, argument);
        let direction = match data {
            Data::Read(_) => 0,
            Data::Write(_) => TO_CARD,
        };
        let stop = if many { STOP_AFTER } else { 0 };
        self.write(
            COMMAND,
            START | index | Reply::Short.flags() | HAS_DATA | WAIT_PREVIOUS | direction | stop,
        );
        match &mut data {
            Data::Read(bytes) => {
                for word in bytes.as_chunks_mut::<WORD>().0 {
                    self.wait_fifo(FIFO_EMPTY)?;
                    word.copy_from_slice(&self.read(FIFO).to_le_bytes());
                }
            }
            Data::Write(bytes) => {
                for word in bytes.as_chunks::<WORD>().0 {
                    self.wait_fifo(FIFO_FULL)?;
                    self.write(FIFO, u32::from_le_bytes(*word));
                }
            }
        }
        self.wait_event(DATA_DONE)?;
        if many {
            self.wait_event(STOP_DONE)?;
        }
        match self.settles(BUSY_POLLS, |h| h.read(STATUS) & CARD_BUSY == 0) {
            true => Ok(()),
            false => Err(CardError::Transfer),
        }
    }

    fn long_response(&self) -> u128 {
        (0..4).fold(0, |all, word| {
            all | u128::from(self.read(RESPONSE + word * 4)) << (word * 32)
        })
    }
}

fn field(register: u128, low: u32, bits: u32) -> u64 {
    (register >> low) as u64 & ((1 << bits) - 1)
}

fn sectors_of(card_data: u128) -> Option<u64> {
    match field(card_data, 126, 2) {
        0 => {
            let blocks = (field(card_data, 62, 12) + 1) << (field(card_data, 47, 3) + 2);
            Some(blocks << field(card_data, 80, 4) >> SECTOR.trailing_zeros())
        }
        1 => Some((field(card_data, 48, 22) + 1) << 10),
        _ => None,
    }
}

pub struct Card<S> {
    host: Host<S>,
    address: u32,
    by_sector: bool,
    sectors: u64,
    read_only: bool,
}

impl<S: Soc> Card<S> {
    pub fn open(soc: S, base: u32) -> Result<Self, CardError> {
        let host = Host {
            soc,
            base,
            divider: DIVIDER_IDENTIFY,
            width: 0,
        };
        host.reset()?;
        host.command(GO_IDLE, 0, Reply::None, WAKE_CARD)?;
        let is_modern = match host.command(SEND_CONDITION, CONDITION_PATTERN, Reply::Short, 0) {
            Ok(echo) if echo & CONDITION_MASK == CONDITION_PATTERN => true,
            Ok(_) => return Err(CardError::Unsupported),
            Err(_) => {
                host.reset()?;
                host.command(GO_IDLE, 0, Reply::None, WAKE_CARD)?;
                false
            }
        };
        let by_sector = power_up(&host, is_modern)?;
        host.command(ALL_SEND_ID, 0, Reply::Long, 0)?;
        let address = host.command(SEND_ADDRESS, 0, Reply::Short, 0)? & 0xffff_0000;
        host.command(SEND_CARD_DATA, address, Reply::Long, 0)?;
        let card_data = host.long_response();
        let sectors = sectors_of(card_data).ok_or(CardError::Unsupported)?;
        let mut card = Self {
            host,
            address,
            by_sector,
            sectors,
            read_only: card_data as u32 & WRITE_PROTECTED != 0,
        };
        card.speed_up()?;
        Ok(card)
    }

    pub fn sectors(&self) -> u64 {
        self.sectors
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn speed_up(&mut self) -> Result<(), CardError> {
        let host = &mut self.host;
        host.command(SELECT_CARD, self.address, Reply::Short, 0)?;
        if !host.settles(BUSY_POLLS, |h| h.read(STATUS) & CARD_BUSY == 0) {
            return Err(CardError::Unresponsive);
        }
        host.command(SET_BLOCK_LENGTH, SECTOR as u32, Reply::Short, 0)?;
        host.app_command(self.address, APP_SET_WIDTH, FOUR_LINES, Reply::Short)?;
        host.width = WIDTH_FOUR;
        host.write(WIDTH, WIDTH_FOUR);
        host.divider = DIVIDER_DEFAULT;
        host.start_clock()?;
        let mut switched = [0; SWITCH_BYTES];
        let answer = host.data_command(
            SWITCH_FUNCTION,
            HIGH_SPEED_SWITCH,
            Data::Read(&mut switched),
            SWITCH_BYTES,
        );
        match answer {
            Ok(()) if switched[SWITCH_RESULT_BYTE] & 0xf == SWITCHED_TO_HIGH_SPEED => {
                host.divider = DIVIDER_HIGH_SPEED;
                host.start_clock()
            }
            Ok(()) => Ok(()),
            Err(_) => self.recover(),
        }
    }

    fn recover(&self) -> Result<(), CardError> {
        self.host.reset()?;
        let _ = self.host.command(STOP_TRANSMISSION, 0, Reply::Short, ABORT);
        self.wait_ready()
    }

    fn wait_ready(&self) -> Result<(), CardError> {
        for _ in 0..COMMAND_POLLS {
            let status = self.host.command(SEND_STATUS, self.address, Reply::Short, 0)?;
            if status & STATUS_ERRORS != 0 {
                return Err(CardError::Transfer);
            }
            if status & READY_FOR_DATA != 0 {
                return Ok(());
            }
            self.host.soc.pause(POLL_MICROSECONDS);
        }
        Err(CardError::Unresponsive)
    }

    fn place(&self, first: u64, bytes: usize) -> Result<u32, CardError> {
        let end = first
            .checked_add((bytes / SECTOR) as u64)
            .ok_or(CardError::OutOfRange)?;
        if end > self.sectors || !bytes.is_multiple_of(SECTOR) {
            return Err(CardError::OutOfRange);
        }
        let place = if self.by_sector { first } else { first * SECTOR as u64 };
        u32::try_from(place).map_err(|_| CardError::OutOfRange)
    }

    fn persist(&self, mut attempt: impl FnMut() -> Result<(), CardError>) -> Result<(), CardError> {
        let mut outcome = attempt();
        for _ in 1..ATTEMPTS {
            if outcome.is_ok() {
                break;
            }
            let _ = self.recover();
            outcome = attempt();
        }
        outcome
    }

    pub fn read(&self, first: u64, out: &mut [u8]) -> Result<(), CardError> {
        self.place(first, out.len())?;
        for (i, part) in out.chunks_mut(MOST_SECTORS * SECTOR).enumerate() {
            let place = self.place(first + (i * MOST_SECTORS) as u64, part.len())?;
            let index = if part.len() > SECTOR { READ_MANY } else { READ_ONE };
            self.persist(|| self.host.data_command(index, place, Data::Read(part), SECTOR))?;
        }
        Ok(())
    }

    pub fn write(&self, first: u64, data: &[u8]) -> Result<(), CardError> {
        self.place(first, data.len())?;
        for (i, part) in data.chunks(MOST_SECTORS * SECTOR).enumerate() {
            let place = self.place(first + (i * MOST_SECTORS) as u64, part.len())?;
            let index = if part.len() > SECTOR { WRITE_MANY } else { WRITE_ONE };
            self.persist(|| {
                self.host.data_command(index, place, Data::Write(part), SECTOR)?;
                self.wait_ready()
            })?;
        }
        Ok(())
    }

    pub fn flush(&self) -> Result<(), CardError> {
        self.wait_ready()
    }
}

fn power_up<S: Soc>(host: &Host<S>, is_modern: bool) -> Result<bool, CardError> {
    let wanted = VOLTAGES | if is_modern { HIGH_CAPACITY } else { 0 };
    for _ in 0..POWER_UP_TRIES {
        let conditions = host
            .app_command(0, APP_OPERATING_CONDITION, wanted, Reply::Unchecked)
            .map_err(|_| CardError::Absent)?;
        if conditions & POWERED_UP != 0 {
            return Ok(conditions & HIGH_CAPACITY != 0);
        }
        host.soc.pause(POWER_UP_MICROSECONDS);
    }
    Err(CardError::Unresponsive)
}
