use alloc::vec::Vec;

use hxdriver::DeviceError;
use hxdriver::dma::Page;
use hxdriver::pci::Function;
use hxdriver::virtio::{DESC_NEXT, DESC_WRITE, Queue, Transport};
use hxproto::device::Client;
use hxrt::time::{monotonic_ns, sleep_ns};

pub use hxdriver::virtio::{NO_VECTOR, VENDOR};

pub const SOUND: u16 = 0x1059;

const CONFIG_BYTES: usize = 12;
const CONFIG_STREAMS: usize = 4;
const CONTROL_QUEUE: u16 = 0;
const TRANSMIT_QUEUE: u16 = 2;

const PCM_INFO: u32 = 0x0100;
const PCM_SET_PARAMS: u32 = 0x0101;
const PCM_PREPARE: u32 = 0x0102;
const PCM_START: u32 = 0x0104;
const STATUS_OK: u32 = 0x8000;

const DIRECTION_OUTPUT: u8 = 0;
const FORMAT_S16: u8 = 5;
const INFO_BYTES: usize = 32;
const INFO_FORMATS: usize = 8;
const INFO_RATES: usize = 16;
const INFO_DIRECTION: usize = 24;
const INFO_CHANNELS_MIN: usize = 25;
const INFO_CHANNELS_MAX: usize = 26;
const STREAMS_MAX: u32 = 16;

const REQUEST_AT: usize = 0;
const RESPONSE_AT: usize = 256;
const RESPONSE_BYTES: usize = 4 + INFO_BYTES * STREAMS_MAX as usize;
const CONTROL_PATIENCE_NS: u64 = 10_000_000_000;
const CONTROL_PAUSE_NS: u64 = 100_000;

const XFER_AT: usize = 0;
const STATUS_AT: usize = 32;
const STATUS_BYTES: u32 = 8;
const SAMPLES_AT: usize = 64;
const SAMPLE_BYTES: usize = 2;
const DESCRIPTORS_PER_PERIOD: u16 = 3;

pub const CHANNELS: usize = 2;
pub const PERIODS: usize = 4;
pub const PERIODS_PER_SECOND: u32 = 100;
pub const FRAME_BYTES: usize = CHANNELS * SAMPLE_BYTES;

const RATES: [(u32, u8); 6] = [
    (48_000, 7),
    (44_100, 6),
    (96_000, 10),
    (32_000, 5),
    (22_050, 4),
    (16_000, 3),
];

pub struct Pcm {
    pub stream: u32,
    pub rate: u32,
    rate_code: u8,
}

pub struct VirtioSound {
    transport: Transport,
    control: Queue,
    transmit: Queue,
    request: Page,
    periods: Vec<Page>,
    pub pcm: Pcm,
    pub frames_per_period: usize,
}

fn choose(info: &[u8]) -> Option<(u32, u8)> {
    let field = |at: usize| Some(u64::from_le_bytes(info.get(at..at + 8)?.try_into().ok()?));
    let formats = field(INFO_FORMATS)?;
    let rates = field(INFO_RATES)?;
    let channels = info.get(INFO_CHANNELS_MIN)?..=info.get(INFO_CHANNELS_MAX)?;
    let usable = info.get(INFO_DIRECTION) == Some(&DIRECTION_OUTPUT)
        && formats & (1 << FORMAT_S16) != 0
        && channels.contains(&&(CHANNELS as u8));
    if !usable {
        return None;
    }
    RATES.into_iter().find(|&(_, code)| rates & (1 << code) != 0)
}

impl VirtioSound {
    pub fn open(devices: &Client, function: &Function, vector: u16) -> Result<Self, DeviceError> {
        let transport = Transport::open(devices, function, CONFIG_BYTES)?;
        let control = transport.queue(CONTROL_QUEUE, vector)?;
        let transmit = transport.queue(TRANSMIT_QUEUE, vector)?;
        if usize::from(transmit.entries()) < PERIODS * usize::from(DESCRIPTORS_PER_PERIOD) {
            return Err(DeviceError::Malformed);
        }
        transport.enable(&control);
        transport.enable(&transmit);
        transport.start();
        let streams = transport.device.read::<u32>(CONFIG_STREAMS).min(STREAMS_MAX);
        let mut sound = Self {
            transport,
            control,
            transmit,
            request: Page::new()?,
            periods: Vec::new(),
            pcm: Pcm {
                stream: 0,
                rate: 0,
                rate_code: 0,
            },
            frames_per_period: 0,
        };
        sound.pcm = sound.find_output(streams)?;
        sound.frames_per_period = (sound.pcm.rate / PERIODS_PER_SECOND) as usize;
        for _ in 0..PERIODS {
            let page = Page::new()?;
            page.write(XFER_AT, sound.pcm.stream);
            sound.periods.push(page);
        }
        sound.configure()?;
        Ok(sound)
    }

    pub fn vectors_match(&self, vector: u16) -> bool {
        self.transport.vector(&self.control) == vector && self.transport.vector(&self.transmit) == vector
    }

    fn period_bytes(&self) -> usize {
        self.frames_per_period * FRAME_BYTES
    }

    fn command(&mut self, request: &[u32], response: usize) -> Result<(), DeviceError> {
        for (i, word) in request.iter().enumerate() {
            self.request.write(REQUEST_AT + i * 4, *word);
        }
        self.request.zero(RESPONSE_AT, RESPONSE_BYTES);
        let base = self.request.phys();
        self.control
            .describe(0, base + REQUEST_AT as u64, (request.len() * 4) as u32, DESC_NEXT, 1);
        self.control
            .describe(1, base + RESPONSE_AT as u64, response as u32, DESC_WRITE, 0);
        self.control.offer(0);
        self.control.publish();
        self.transport.kick(&self.control);
        let deadline = monotonic_ns() + CONTROL_PATIENCE_NS;
        while monotonic_ns() < deadline {
            if self.control.used().is_some() {
                return match self.request.read::<u32>(RESPONSE_AT) {
                    STATUS_OK => Ok(()),
                    _ => Err(DeviceError::Malformed),
                };
            }
            sleep_ns(CONTROL_PAUSE_NS).map_err(|_| DeviceError::Unresponsive)?;
        }
        Err(DeviceError::Unresponsive)
    }

    fn find_output(&mut self, streams: u32) -> Result<Pcm, DeviceError> {
        let size = INFO_BYTES as u32;
        self.command(&[PCM_INFO, 0, streams, size], 4 + INFO_BYTES * streams as usize)?;
        (0..streams)
            .find_map(|stream| {
                let at = RESPONSE_AT + 4 + stream as usize * INFO_BYTES;
                let (rate, rate_code) = choose(self.request.bytes(at, INFO_BYTES))?;
                Some(Pcm {
                    stream,
                    rate,
                    rate_code,
                })
            })
            .ok_or(DeviceError::Unsupported)
    }

    fn configure(&mut self) -> Result<(), DeviceError> {
        let period = self.period_bytes() as u32;
        let shape = u32::from(CHANNELS as u8) | u32::from(FORMAT_S16) << 8 | u32::from(self.pcm.rate_code) << 16;
        let stream = self.pcm.stream;
        self.command(&[PCM_SET_PARAMS, stream, period * PERIODS as u32, period, 0, shape], 4)?;
        self.command(&[PCM_PREPARE, stream], 4)
    }

    pub fn start(&mut self) -> Result<(), DeviceError> {
        self.command(&[PCM_START, self.pcm.stream], 4)
    }

    pub fn samples(&mut self, period: usize) -> &mut [u8] {
        let bytes = self.period_bytes();
        match self.periods.get_mut(period) {
            Some(page) => page.bytes_mut(SAMPLES_AT, bytes),
            None => &mut [],
        }
    }

    pub fn submit(&mut self, period: usize) {
        let Some(page) = self.periods.get(period) else {
            return;
        };
        let base = page.phys();
        let head = period as u16 * DESCRIPTORS_PER_PERIOD;
        let bytes = self.period_bytes() as u32;
        self.transmit
            .describe(head, base + XFER_AT as u64, 4, DESC_NEXT, head + 1);
        self.transmit
            .describe(head + 1, base + SAMPLES_AT as u64, bytes, DESC_NEXT, head + 2);
        self.transmit
            .describe(head + 2, base + STATUS_AT as u64, STATUS_BYTES, DESC_WRITE, 0);
        self.transmit.offer(head);
        self.transmit.publish();
        self.transport.kick(&self.transmit);
    }

    pub fn played(&mut self) -> Option<usize> {
        let (head, _) = self.transmit.used()?;
        Some(usize::from(head / DESCRIPTORS_PER_PERIOD))
    }
}
