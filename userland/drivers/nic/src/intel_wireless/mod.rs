mod chip;
pub mod firmware;
mod news;
mod orders;
mod pace;
mod queues;

use alloc::vec::Vec;

use crate::Station;
use crate::board::{Board, Fault, Memory, Signal};
use crate::wireless::{Antenna, header_bytes, padding};
use chip::{Chip, LOAD_BYTES, RadioShape};
use firmware::{Firmware, Kind, PAGE_BYTES, PAGES_IN_BLOCK};
use news::{Followed, News};
use orders::{Action, Chains, Outgoing};
use pace::Pace;
use queues::{Lengths, Queue, Receiver, SLOT_BYTES, packets};

pub use chip::REGISTER_BYTES;

const CARDS: [(u16, &str); 4] = [
    (0x24f3, "lib/firmware/iwlwifi-8000C-36.ucode"),
    (0x24f4, "lib/firmware/iwlwifi-8000C-36.ucode"),
    (0x24fd, "lib/firmware/iwlwifi-8265-36.ucode"),
    (0x24f5, "lib/firmware/iwlwifi-8000C-36.ucode"),
];
const CHANNELS: core::ops::RangeInclusive<u8> = 1..=13;
const LAST_ACTIVE_CHANNEL: u8 = 11;
const FIRST_CHANNEL: u8 = 1;
const CHANNEL_CONTEXTS: u32 = 3;
const POLL_US: u32 = 50;
const ANSWER_POLLS: u32 = 20_000;
const START_POLLS: u32 = 40_000;
const SCAN_POLLS: u32 = 1_200;
const DRAIN_POLLS: u32 = 1_000;
const COMMAND_BLOCKS: usize = 1;
const FRAME_BLOCKS: usize = 4;
const COMMAND_BYTES_MAX: usize = 4000;
const SHORT_HEADER_BYTES: usize = 4;
const FIRST_PIECE_BYTES: usize = 16;
const FRAME_BYTES_MAX: usize = 2400;
const PROTECTION_TU: u32 = 500;
const PROTECTION_DELAY_TU: u32 = 50;
const SECTION_REGULATORY: u16 = 3;
const SECTION_STATION: u16 = 11;
const SECTION_RADIO: u16 = 12;
const SECTION_SOFTWARE: u16 = 1;
const STORED_CHUNK: u16 = 2048;
const STORED_MAX: usize = 32_768;
const STORED_STATION_AT: usize = 2;
const COUNTRY_RULES_SINCE: u16 = 0xe39;
const COUNTRY_RULES_AT: [usize; 2] = [0x507 * 2, 0x4c7 * 2];
const COUNTRY_RULES_MASK: u8 = 0x7;
const PLACEHOLDER_STATION: Station = [0x02, 0xcc, 0xaa, 0xff, 0xee, 0x00];
const DATA_KIND: u8 = 0x08;
const KIND_MASK: u8 = 0x0c;
const REQUEST_KINDS: [u8; 2] = [0x00, 0x20];

pub const VENDOR: u16 = 0x8086;

pub fn firmware_path(device: u16) -> Option<&'static str> {
    CARDS.iter().find(|(id, _)| *id == device).map(|(_, path)| *path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Firmware,
    Waking,
    Memory,
    Attaching,
    Loading { processor: usize, section: usize },
    Starting,
    Paging,
    Calibrating,
    Configuring,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trouble {
    pub fault: Fault,
    pub stage: Stage,
    pub order: u16,
    pub causes: u32,
}

impl Trouble {
    const fn early(stage: Stage, fault: Fault) -> Self {
        Self {
            fault,
            stage,
            order: 0,
            causes: 0,
        }
    }
}

struct Paged<M> {
    blocks: Vec<M>,
    pages_in_last: usize,
}

pub struct IntelWireless<B: Board> {
    chip: Chip<B>,
    firmware: Firmware,
    is_announced: bool,
    commands: Queue<B::Memory>,
    scans: Queue<B::Memory>,
    frames: Queue<B::Memory>,
    lengths: Lengths<B::Memory>,
    receiver: Receiver<B::Memory>,
    keep_warm: B::Memory,
    load: B::Memory,
    paged: Option<Paged<B::Memory>>,
    news: News,
    pace: Pace,
    station: Station,
    chains: Chains,
    follows_country: bool,
    step: u32,
    channel: u8,
    is_up: bool,
    stage: Stage,
    order: u16,
    trouble: Option<Trouble>,
}

fn is_usable(station: Station) -> bool {
    station != Station::default() && station != PLACEHOLDER_STATION && station[0] & 1 == 0
}

fn paged<B: Board>(board: &B, firmware: &Firmware) -> Result<Option<Paged<B::Memory>>, Fault> {
    let Some(paging) = firmware.paging() else {
        return Ok(None);
    };
    let block_bytes = PAGES_IN_BLOCK * PAGE_BYTES;
    let mut blocks = Vec::new();
    let signature = core::iter::once((paging.signature, PAGE_BYTES));
    for (part, room) in signature.chain(paging.code.chunks(block_bytes).map(|part| (part, block_bytes))) {
        let mut block = board.contiguous(room)?;
        chip::dma_address(block.address())?;
        block.bytes_mut(0, part.len()).copy_from_slice(part);
        blocks.push(block);
    }
    let pages = paging.code.len() / PAGE_BYTES;
    Ok(Some(Paged {
        blocks,
        pages_in_last: (pages - 1) % PAGES_IN_BLOCK + 1,
    }))
}

impl<B: Board> IntelWireless<B> {
    pub fn open(board: B, signal: Signal, firmware: Vec<u8>, fallback: Station) -> Result<Self, Trouble> {
        let firmware = Firmware::parse(firmware).map_err(|_| Trouble::early(Stage::Firmware, Fault::Unsupported))?;
        let chip = Chip { board };
        let step = chip.reset().and_then(|()| chip.step());
        let step = step.map_err(|fault| Trouble::early(Stage::Waking, fault))?;
        let mut card =
            Self::with(chip, step, signal, firmware, fallback).map_err(|fault| Trouble::early(Stage::Memory, fault))?;
        let started = card.run(Kind::Start).and_then(|()| card.read_stored(fallback));
        started.map_err(|fault| card.describe(fault))?;
        card.bring_up();
        Ok(card)
    }

    fn with(chip: Chip<B>, step: u32, signal: Signal, firmware: Firmware, fallback: Station) -> Result<Self, Fault> {
        let board = &chip.board;
        Ok(Self {
            is_announced: signal != Signal::Polled,
            commands: Queue::new(board, orders::COMMAND_QUEUE, COMMAND_BLOCKS)?,
            scans: Queue::new(board, orders::SCAN_QUEUE, COMMAND_BLOCKS)?,
            frames: Queue::new(board, orders::FRAME_QUEUE, FRAME_BLOCKS)?,
            lengths: Lengths::new(board, firmware.has_short_lengths)?,
            receiver: Receiver::new(board)?,
            keep_warm: board.contiguous(PAGE_BYTES)?,
            load: board.contiguous(LOAD_BYTES)?,
            paged: paged(board, &firmware)?,
            news: News::default(),
            pace: Pace::new(),
            station: fallback,
            chains: Chains {
                transmitters: firmware.transmitters(),
                receivers: firmware.receivers(),
            },
            follows_country: false,
            step,
            channel: FIRST_CHANNEL,
            is_up: false,
            stage: Stage::Attaching,
            order: 0,
            trouble: None,
            firmware,
            chip,
        })
    }

    fn describe(&self, fault: Fault) -> Trouble {
        Trouble {
            fault,
            stage: self.stage,
            order: self.order,
            causes: self.chip.causes(),
        }
    }

    pub const fn trouble(&self) -> Option<Trouble> {
        self.trouble
    }

    pub fn is_radio_allowed(&self) -> bool {
        self.chip.is_radio_allowed()
    }

    fn bring_up(&mut self) {
        let started = self.chip.is_radio_allowed().then(|| self.start());
        self.trouble = match started {
            Some(Err(fault)) => Some(self.describe(fault)),
            _ => None,
        };
        self.is_up = started.is_some_and(|started| started.is_ok());
        match self.is_up {
            true if self.is_announced => self.chip.listen(),
            true => {}
            false => self.chip.stop(),
        }
    }

    fn start(&mut self) -> Result<(), Fault> {
        if self.news.calibration.is_empty() {
            self.calibrate()?;
        }
        self.chip.stop();
        self.chip.reset()?;
        self.run(Kind::Runtime)?;
        self.stage = Stage::Paging;
        self.send_paging()?;
        self.stage = Stage::Configuring;
        self.configure()
    }

    fn calibrate(&mut self) -> Result<(), Fault> {
        self.chip.stop();
        self.chip.reset()?;
        self.run(Kind::Start)?;
        self.stage = Stage::Calibrating;
        self.command(orders::SMART_FIFO, &orders::smart_fifo(false))?;
        self.command(orders::TRANSMITTERS, &orders::word(self.chains.transmitters.into()))?;
        self.configure_radio(Kind::Start)?;
        self.wait_for(START_POLLS, |card| {
            card.news.has_started && !card.news.calibration.is_empty()
        })
    }

    fn configure_radio(&mut self, kind: Kind) -> Result<(), Fault> {
        let order = orders::radio_configuration(self.firmware.radio, self.firmware.trigger(kind));
        self.command(orders::RADIO_CONFIGURATION, &order).map(drop)
    }

    fn run(&mut self, kind: Kind) -> Result<(), Fault> {
        self.stage = Stage::Attaching;
        self.news.restart();
        self.receiver.rewind();
        let radio = self.firmware.radio;
        let shape = RadioShape {
            kind: radio & 3,
            step: radio >> 2 & 3,
            dash: radio >> 4 & 3,
        };
        self.chip.configure(self.step, shape)?;
        let (entries, status) = self.receiver.addresses();
        self.chip.attach_receiver(entries, status)?;
        let queues = [&mut self.commands, &mut self.scans, &mut self.frames].map(|queue| {
            queue.rewind();
            queue.ring()
        });
        self.chip.attach_transmitter(self.keep_warm.address(), &queues)?;
        self.chip.allow_loading()?;
        for (processor, sections) in self.firmware.processors(kind).iter().enumerate() {
            for (index, section) in sections.iter().enumerate() {
                self.stage = Stage::Loading {
                    processor,
                    section: index,
                };
                for (part, bytes) in section.data.chunks(LOAD_BYTES).enumerate() {
                    self.load.bytes_mut(0, bytes.len()).copy_from_slice(bytes);
                    B::Memory::settle();
                    let target = section.address.wrapping_add((part * LOAD_BYTES) as u32);
                    self.chip.load(target, self.load.address(), bytes.len())?;
                }
                self.chip.mark_section(processor, index + 1)?;
            }
            self.chip.finish_processor(processor)?;
        }
        self.stage = Stage::Starting;
        self.wait_for(START_POLLS, |card| card.news.scheduler.is_some())?;
        let base = self.news.scheduler.filter(|_| !self.news.is_refused);
        let base = base.ok_or(Fault::Unresponsive)?;
        self.chip
            .start_scheduler(base, self.lengths.address(), orders::COMMAND_QUEUE as u32)
    }

    fn send_paging(&mut self) -> Result<(), Fault> {
        let Some(paged) = &self.paged else {
            return Ok(());
        };
        let blocks: Vec<u64> = paged.blocks.iter().map(Memory::address).collect();
        let order = orders::paging(&blocks, paged.pages_in_last);
        self.command(orders::PAGING, &order).map(drop)
    }

    fn configure(&mut self) -> Result<(), Fault> {
        self.command(orders::TRANSMITTERS, &orders::word(self.chains.transmitters.into()))?;
        for order in self.news.calibration.orders() {
            self.command(orders::CALIBRATION, &order)?;
        }
        self.configure_radio(Kind::Runtime)?;
        self.command(orders::BLUETOOTH, &orders::bluetooth())?;
        self.command(orders::QUEUES_ON_DEMAND, &orders::word(orders::COMMAND_QUEUE as u32))?;
        self.open_queue(
            orders::SCAN_STATION,
            orders::MANAGEMENT_STREAM,
            orders::SCAN_QUEUE,
            orders::SCAN_FIFO,
        )?;
        self.agree(orders::STATION, &orders::scan_station(), orders::STATION_ACCEPTED)?;
        for id in 0..CHANNEL_CONTEXTS {
            let order = orders::channel_context(id, Action::Add, FIRST_CHANNEL, self.chains);
            self.command(orders::CHANNEL_CONTEXT, &order)?;
        }
        self.command(orders::HEAT_LIMITS, &orders::heat_limits())?;
        self.command(orders::DEVICE_POWER, &orders::device_power())?;
        if self.follows_country {
            self.command(orders::COUNTRY, &orders::country())?;
        }
        let order = orders::scan_configuration(self.station, self.chains, self.firmware.scan_channels);
        self.command(orders::SCAN_CONFIGURATION, &order)?;
        self.open_queue(
            orders::OWN_STATION,
            orders::PLAIN_STREAM,
            orders::FRAME_QUEUE,
            orders::BEST_EFFORT_FIFO,
        )?;
        self.command(orders::BEACON_FILTER, &orders::no_beacon_filter())?;
        self.command(orders::SMART_FIFO, &orders::smart_fifo(false)).map(drop)
    }

    fn open_queue(&mut self, station: u8, stream: u8, queue: usize, fifo: u8) -> Result<(), Fault> {
        self.chip.point(queue, 0);
        self.command(orders::QUEUE, &orders::queue(station, stream, queue, fifo))
            .map(drop)
    }

    fn pump(&mut self) {
        let closed = self.receiver.closed();
        let mut buffer = [0; SLOT_BYTES];
        let mut has_taken = false;
        while self.receiver.take(closed, &mut buffer) {
            has_taken = true;
            for packet in packets(&buffer) {
                self.news.note(&packet, orders::COMMAND_QUEUE);
            }
        }
        if has_taken {
            self.chip.return_buffers(closed, queues::ENTRIES);
        }
    }

    fn wait_for(&mut self, polls: u32, mut is_done: impl FnMut(&mut Self) -> bool) -> Result<(), Fault> {
        for _ in 0..polls {
            self.pump();
            if is_done(self) {
                return Ok(());
            }
            if self.chip.has_failed() {
                return Err(Fault::Unresponsive);
            }
            self.chip.board.pause(POLL_US);
        }
        Err(Fault::Unresponsive)
    }

    fn command(&mut self, code: u16, payload: &[u8]) -> Result<Vec<u8>, Fault> {
        if payload.len() > COMMAND_BYTES_MAX {
            return Err(Fault::Unsupported);
        }
        self.order = code;
        let [opcode, group] = code.to_le_bytes();
        let index = self.commands.next();
        let [low, high] = (payload.len() as u16).to_le_bytes();
        let queue = orders::COMMAND_QUEUE as u8;
        let header = [opcode, group, index as u8, queue, low, high, 0, 0];
        let header = if group == 0 {
            &header[..SHORT_HEADER_BYTES]
        } else {
            &header
        };
        let length = header.len() + payload.len();
        let buffer = self.commands.buffer();
        buffer[..header.len()].copy_from_slice(header);
        buffer[header.len()..length].copy_from_slice(payload);
        self.lengths.set(orders::COMMAND_QUEUE, index, 0, 0);
        self.news.answer = None;
        let next = self.commands.put(&[length]);
        self.chip.point(orders::COMMAND_QUEUE, next);
        self.wait_for(ANSWER_POLLS, |card| {
            let answer = card.news.answer.as_ref();
            answer.is_some_and(|answer| usize::from(answer.index) == index)
        })?;
        self.commands.retire_until(next);
        match self.news.answer.take() {
            Some(answer) if !answer.has_failed => Ok(answer.body),
            _ => Err(Fault::Unresponsive),
        }
    }

    fn agree(&mut self, code: u16, payload: &[u8], wanted: u32) -> Result<(), Fault> {
        let answer = self.command(code, payload)?;
        let status = answer.first_chunk().map(|status| u32::from_le_bytes(*status) & 0xff);
        (status == Some(wanted)).then_some(()).ok_or(Fault::Unresponsive)
    }

    fn stored(&mut self, section: u16) -> Vec<u8> {
        const ANSWER_HEADER: usize = 8;
        let mut stored = Vec::new();
        while stored.len() < STORED_MAX {
            let order = orders::stored(section, stored.len() as u16, STORED_CHUNK);
            let Ok(answer) = self.command(orders::STORED, &order) else {
                break;
            };
            let Some((&[at, over, low, high, _, _, bad, worse], data)) = answer.split_first_chunk::<ANSWER_HEADER>()
            else {
                break;
            };
            let length = usize::from(u16::from_le_bytes([low, high]));
            let is_next = usize::from(u16::from_le_bytes([at, over])) == stored.len();
            let Some(data) = data.get(..length).filter(|_| is_next && [bad, worse] == [0; 2]) else {
                break;
            };
            stored.extend_from_slice(data);
            if length < STORED_CHUNK.into() {
                break;
            }
        }
        stored
    }

    fn read_stored(&mut self, fallback: Station) -> Result<(), Fault> {
        let radio = self.stored(SECTION_RADIO);
        if let Some(&[_, _, _, chains]) = radio.first_chunk() {
            let limit = |chains: u8, stored: u8| match chains & stored {
                0 => chains,
                both => both,
            };
            self.chains.transmitters = limit(self.chains.transmitters, chains & 0xf);
            self.chains.receivers = limit(self.chains.receivers, chains >> 4);
        }
        let software = self.stored(SECTION_SOFTWARE);
        let version = software.first_chunk().map_or(0, |version| u16::from_le_bytes(*version));
        let [new, old] = COUNTRY_RULES_AT;
        let at = if version < COUNTRY_RULES_SINCE { old } else { new };
        let rules = self.stored(SECTION_REGULATORY);
        self.follows_country = rules.get(at).is_some_and(|rules| rules & COUNTRY_RULES_MASK != 0);
        let replaced = self.stored(SECTION_STATION);
        let replaced = replaced.get(STORED_STATION_AT..).and_then(|bytes| bytes.first_chunk());
        let stored = match replaced.copied().filter(|&station| is_usable(station)) {
            Some(station) => station,
            None => self.chip.stored_station()?,
        };
        self.station = if is_usable(stored) { stored } else { fallback };
        Ok(())
    }

    fn antenna(&self) -> u32 {
        const ANTENNA_SHIFT: u32 = 14;
        let transmitters = u32::from(self.chains.transmitters.max(1));
        (1 << transmitters.trailing_zeros()) << ANTENNA_SHIFT
    }

    fn fall_over(&mut self) {
        self.is_up = false;
        self.news.followed = None;
        self.news.is_scanning = false;
        self.frames.rewind();
        self.chip.stop();
    }

    fn attempt(&mut self, work: impl FnOnce(&mut Self) -> Result<(), Fault>) {
        if self.is_up && work(self).is_err() {
            self.fall_over();
        }
    }

    fn finish_scan(&mut self) -> Result<(), Fault> {
        if !self.news.is_scanning || self.wait_for(SCAN_POLLS, |card| !card.news.is_scanning).is_ok() {
            return Ok(());
        }
        self.cancel_scan()
    }

    fn cancel_scan(&mut self) -> Result<(), Fault> {
        if core::mem::take(&mut self.news.is_scanning) {
            self.command(orders::STOP_SCAN, &[0; 8])?;
        }
        Ok(())
    }

    fn scan(&mut self, channel: u8) -> Result<(), Fault> {
        self.finish_scan()?;
        let is_active = channel <= LAST_ACTIVE_CHANNEL;
        let order = orders::scan(self.station, channel, is_active, self.firmware.scan_channels);
        self.news.is_scanning = true;
        self.command(orders::SCAN, &order).map(drop)
    }

    fn approach(&mut self, network: Station) -> Result<(), Fault> {
        self.cancel_scan()?;
        let order = orders::channel_context(0, Action::Modify, self.channel, self.chains);
        self.command(orders::CHANNEL_CONTEXT, &order)?;
        let order = orders::network_context(Action::Add, self.station, network, None);
        self.command(orders::NETWORK_CONTEXT, &order)?;
        self.agree(orders::BINDING, &orders::binding(Action::Add), 0)?;
        let order = orders::station(network, false);
        self.agree(orders::STATION, &order, orders::STATION_ACCEPTED)?;
        self.pace = Pace::new();
        self.send_rates()?;
        self.news.followed = Some(Followed::new(network));
        self.protect()
    }

    fn send_rates(&mut self) -> Result<(), Fault> {
        let order = orders::rates(self.pace.level(), self.antenna());
        self.command(orders::RATES, &order).map(drop)
    }

    fn protect(&mut self) -> Result<(), Fault> {
        let order = orders::protect(PROTECTION_TU, PROTECTION_DELAY_TU);
        let answer = self.command(orders::TIME_EVENT, &order)?;
        let field = |at: usize| answer.get(at..).and_then(|bytes| bytes.first_chunk());
        let is_accepted = field(0).is_some_and(|status| *status == [0; 4]);
        self.news.time_event = field(8).filter(|_| is_accepted).map(|event| u32::from_le_bytes(*event));
        Ok(())
    }

    fn settle(&mut self) -> Result<(), Fault> {
        let Some(followed) = self.news.followed.as_mut().filter(|followed| !followed.is_settled) else {
            return Ok(());
        };
        let Some(membership) = followed.membership() else {
            return Ok(());
        };
        followed.is_settled = true;
        let network = followed.network;
        let order = orders::station(network, true);
        self.agree(orders::STATION, &order, orders::STATION_ACCEPTED)?;
        let order = orders::network_context(Action::Modify, self.station, network, Some(membership));
        self.command(orders::NETWORK_CONTEXT, &order)?;
        self.command(orders::SMART_FIFO, &orders::smart_fifo(true))?;
        self.command(orders::GROUP_FILTER, &orders::group_filter(network))?;
        self.command(orders::NETWORK_POWER, &orders::network_power(membership.beacon))?;
        self.command(orders::QUOTA, &orders::quota(true)).map(drop)
    }

    fn part(&mut self) -> Result<(), Fault> {
        let Some(followed) = self.news.followed.take() else {
            return Ok(());
        };
        let _ = self.wait_for(DRAIN_POLLS, |card| {
            card.collect_transmitted();
            card.frames.is_idle()
        });
        if let Some(event) = self.news.time_event.take() {
            self.command(orders::TIME_EVENT, &orders::unprotect(event))?;
        }
        if followed.is_settled {
            self.command(orders::SMART_FIFO, &orders::smart_fifo(false))?;
            self.command(orders::QUOTA, &orders::quota(false))?;
            let order = orders::network_context(Action::Modify, self.station, followed.network, None);
            self.command(orders::NETWORK_CONTEXT, &order)?;
        }
        self.agree(orders::STATION, &orders::drain(true), orders::STATION_ACCEPTED)?;
        self.command(orders::FLUSH, &orders::flush())?;
        self.wait_for(DRAIN_POLLS, |card| {
            card.collect_transmitted();
            card.frames.is_idle()
        })?;
        self.agree(orders::STATION, &orders::drain(false), orders::STATION_ACCEPTED)?;
        self.command(orders::REMOVE_STATION, &orders::word(orders::OWN_STATION.into()))?;
        self.agree(orders::BINDING, &orders::binding(Action::Remove), 0)?;
        let order = orders::network_context(Action::Remove, self.station, followed.network, None);
        self.command(orders::NETWORK_CONTEXT, &order).map(drop)
    }

    fn collect_transmitted(&mut self) -> bool {
        let mut has_changed = false;
        for transmitted in core::mem::take(&mut self.news.transmitted) {
            if self.frames.retire_until(transmitted.next) > 0 {
                has_changed |= self.pace.note(transmitted.was_hard);
            }
        }
        has_changed
    }

    fn follow_news(&mut self) -> Result<(), Fault> {
        self.pump();
        if self.chip.has_failed() {
            return Err(Fault::Unresponsive);
        }
        self.settle()?;
        match self.collect_transmitted() && self.news.followed.is_some() {
            true => self.send_rates(),
            false => Ok(()),
        }
    }

    fn put_frame(&mut self, frame: &[u8]) -> bool {
        let Some(control) = frame.first_chunk::<2>() else {
            return false;
        };
        let header = header_bytes(control);
        if frame.len() < header || frame.len() > FRAME_BYTES_MAX || !self.frames.has_room() {
            return false;
        }
        let is_data = control[0] & KIND_MASK == DATA_KIND;
        let padding = padding(header);
        let order = orders::transmit(&Outgoing {
            length: frame.len(),
            scratch: self.frames.address() + (SHORT_HEADER_BYTES + orders::SCRATCH_AT) as u64,
            is_group: frame[4] & 1 != 0,
            is_data,
            is_padded: padding != 0,
            patience: match is_data {
                true => 0,
                false if REQUEST_KINDS.contains(&control[0]) => 3,
                false => 2,
            },
            antenna: self.antenna(),
        });
        let index = self.frames.next();
        let queue = orders::FRAME_QUEUE;
        let buffer = self.frames.buffer();
        buffer[..SHORT_HEADER_BYTES].copy_from_slice(&[orders::TRANSMIT as u8, 0, index as u8, queue as u8]);
        let mut at = SHORT_HEADER_BYTES;
        for part in [&order[..], &frame[..header], &[0; 4][..padding], &frame[header..]] {
            buffer[at..at + part.len()].copy_from_slice(part);
            at += part.len();
        }
        let head = SHORT_HEADER_BYTES + order.len() + header + padding - FIRST_PIECE_BYTES;
        self.lengths.set(queue, index, orders::OWN_STATION, frame.len());
        let pieces = [FIRST_PIECE_BYTES, head, frame.len() - header];
        let next = self.frames.put(&pieces);
        self.chip.point(queue, next);
        true
    }
}

impl<B: Board> Antenna for IntelWireless<B> {
    fn name(&self) -> &'static str {
        "intel wireless 8260"
    }

    fn station(&self) -> Station {
        self.station
    }

    fn tune(&mut self, channel: u8) {
        if !CHANNELS.contains(&channel) {
            return;
        }
        self.channel = channel;
        if !self.is_up && channel == FIRST_CHANNEL {
            self.bring_up();
        }
        self.attempt(|card| match card.news.followed {
            Some(_) => card.part(),
            None => card.scan(channel),
        });
    }

    fn follow(&mut self, network: Option<Station>) {
        self.attempt(|card| {
            card.part()?;
            network.map_or(Ok(()), |network| card.approach(network))
        });
    }

    fn can_transmit(&mut self) -> bool {
        self.attempt(Self::follow_news);
        self.is_up && self.frames.has_room()
    }

    fn transmit(&mut self, frame: &[u8]) -> bool {
        self.is_up && self.news.followed.is_some() && self.put_frame(frame)
    }

    fn receive(&mut self) -> Option<(Vec<u8>, i8)> {
        if self.news.heard.is_empty() {
            self.attempt(Self::follow_news);
        }
        self.news.heard.pop_front()
    }

    fn acknowledge(&mut self) {
        if self.is_up && self.is_announced {
            self.chip.acknowledge();
        }
    }
}
