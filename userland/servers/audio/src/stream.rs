use alloc::collections::VecDeque;
use alloc::vec::Vec;

use hxproto::Bytes;
use hxproto::Deferred;
use hxproto::audio::{
    CHANNELS_MAX, FORMAT_F32, FORMAT_S16, FORMAT_S32, FORMAT_U8, Format, RATE_MAX, RATE_MIN, VOLUME_MAX, frame_bytes,
    msg,
};
use hxproto::vfs::IO_BYTES;
use hxproto::waiters::{Waiters, Waiting};
use hxproto::watchers::Watchers;

use crate::resample::{Frame, Resampler};

const BUFFER_PER_SECOND: u32 = 8;
const DEFAULT_RATE: u32 = 8000;

pub struct Writer {
    pub reply: Deferred,
    pub data: Bytes<IO_BYTES>,
    pub taken: usize,
}

impl Waiting for Writer {
    fn is_awaited(&self) -> bool {
        self.reply.is_awaited()
    }
}

pub struct Stream {
    pub owner: Option<usize>,
    pub format: Format,
    pub volume: u16,
    pub gain: f32,
    pub refs: u32,
    pub running: bool,
    pub draining: bool,
    pub drained_after: Option<u64>,
    queue: VecDeque<Frame>,
    partial: Vec<u8>,
    resampler: Option<Resampler>,
    pub writers: Waiters<Writer>,
    pub drainers: Vec<Deferred>,
    pub watchers: Watchers,
}

fn sample(format: u8, bytes: &[u8]) -> f32 {
    match (format, bytes) {
        (FORMAT_U8, &[b, ..]) => (f32::from(b) - 128.0) / 128.0,
        (FORMAT_S16, &[a, b, ..]) => f32::from(i16::from_le_bytes([a, b])) / 32768.0,
        (FORMAT_S32, &[a, b, c, d, ..]) => i32::from_le_bytes([a, b, c, d]) as f32 / 2_147_483_648.0,
        (FORMAT_F32, &[a, b, c, d, ..]) => {
            let value = f32::from_le_bytes([a, b, c, d]);
            if value.is_finite() { value.clamp(-1.0, 1.0) } else { 0.0 }
        }
        _ => 0.0,
    }
}

fn decode(format: Format, frame: &[u8]) -> Frame {
    let width = frame_bytes(format.format, 1);
    let left = sample(format.format, frame);
    match format.channels {
        1 => [left, left],
        _ => [left, sample(format.format, frame.get(width..).unwrap_or(&[]))],
    }
}

pub fn accepted(wanted: Format, current: Format) -> Format {
    let format = match wanted.format {
        0 => current.format,
        FORMAT_U8 | FORMAT_S16 | FORMAT_S32 | FORMAT_F32 => wanted.format,
        _ => FORMAT_S16,
    };
    let channels = match wanted.channels {
        0 => current.channels,
        given => given.clamp(1, CHANNELS_MAX),
    };
    let rate = match wanted.rate {
        0 => current.rate,
        given => given.clamp(RATE_MIN, RATE_MAX),
    };
    Format { format, channels, rate }
}

impl Stream {
    pub fn new(device_rate: u32, owner: Option<usize>) -> Self {
        let format = Format {
            format: FORMAT_U8,
            channels: 1,
            rate: DEFAULT_RATE,
        };
        Self {
            owner,
            format,
            volume: VOLUME_MAX,
            gain: 1.0,
            refs: 0,
            running: false,
            draining: false,
            drained_after: None,
            queue: VecDeque::new(),
            partial: Vec::new(),
            resampler: Resampler::new(format.rate, device_rate),
            writers: Waiters::new(),
            drainers: Vec::new(),
            watchers: Watchers::new(),
        }
    }

    pub fn configure(&mut self, wanted: Format, device_rate: u32) -> Format {
        let format = accepted(wanted, self.format);
        if format != self.format {
            self.reset();
            self.format = format;
            self.resampler = Resampler::new(format.rate, device_rate);
        }
        format
    }

    pub fn reset(&mut self) {
        self.queue.clear();
        self.partial.clear();
        self.running = false;
        self.draining = false;
        self.drained_after = None;
    }

    fn capacity(&self) -> usize {
        (self.format.rate / BUFFER_PER_SECOND) as usize
    }

    pub fn frame_bytes(&self) -> usize {
        frame_bytes(self.format.format, self.format.channels)
    }

    pub fn space_bytes(&self) -> usize {
        let frames = self.capacity().saturating_sub(self.queue.len());
        (frames * self.frame_bytes()).saturating_sub(self.partial.len())
    }

    pub fn writable(&self) -> bool {
        self.space_bytes() >= IO_BYTES.min(self.capacity() * self.frame_bytes())
    }

    pub fn delay_bytes(&self, device_frames: usize, device_rate: u32) -> usize {
        let resampled = match self.running {
            true => self.resampler.as_ref().map_or(0, Resampler::buffered),
            false => 0,
        };
        let device = device_frames as u64 * u64::from(self.format.rate) / u64::from(device_rate.max(1));
        (self.queue.len() + resampled + device as usize) * self.frame_bytes() + self.partial.len()
    }

    pub fn take(&mut self, data: &[u8]) -> usize {
        let width = self.frame_bytes();
        let room = self.space_bytes();
        let taken = data.len().min(room);
        let mut rest = &data[..taken];
        if !self.partial.is_empty() {
            let missing = (width - self.partial.len()).min(rest.len());
            self.partial.extend_from_slice(&rest[..missing]);
            rest = &rest[missing..];
            if self.partial.len() == width {
                let frame = decode(self.format, &self.partial);
                self.queue.push_back(frame);
                self.partial.clear();
            }
        }
        let mut frames = rest.chunks_exact(width);
        for frame in frames.by_ref() {
            self.queue.push_back(decode(self.format, frame));
        }
        self.partial.extend_from_slice(frames.remainder());
        if taken > 0 {
            self.running = true;
            self.draining = false;
            self.drained_after = None;
        }
        taken
    }

    pub fn pump_writers(&mut self) {
        while let Some(mut writer) = self.writers.pop_front() {
            writer.taken += self.take(&writer.data.as_slice()[writer.taken..]);
            if writer.taken < writer.data.as_slice().len() {
                self.writers.push_front(writer);
                return;
            }
            writer.reply.reply::<msg::write>(Ok(writer.taken as u32));
        }
    }

    pub fn start_drain(&mut self) {
        if self.draining {
            return;
        }
        self.draining = true;
        if let Some(resampler) = &self.resampler {
            self.queue.extend(core::iter::repeat_n([0.0; 2], resampler.latency()));
        }
    }

    pub fn produce(&mut self, output: &mut [Frame]) -> usize {
        match &mut self.resampler {
            Some(resampler) => resampler.produce(&mut self.queue, output),
            None => {
                let made = output.len().min(self.queue.len());
                for (slot, frame) in output.iter_mut().zip(self.queue.drain(..made)) {
                    *slot = frame;
                }
                made
            }
        }
    }
}
