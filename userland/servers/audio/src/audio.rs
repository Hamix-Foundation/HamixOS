use alloc::vec::Vec;

use hxproto::audio::{
    DEVICE_MIXER, DEVICE_PLAYBACK, Error, FIRST_STREAM_INODE, Format, MIXER_INODE, NAME_BYTES, Output, VOLUME_MAX,
    device_stat, msg,
};
use hxproto::holder::Holder;
use hxproto::role;
use hxproto::vfs::{IO_BYTES, READY_ERROR, READY_READ, READY_WRITE, Stat};
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Bytes, Caller, Cap};
use hxrt::ipc::Endpoint;
use hxrt::space;
use hxrt::sys::abi::{CPtr, Rights};

use crate::resample::Frame;
use crate::stream::{Stream, Writer};

const HANDLE_BADGE: usize = 1 << 62;
const INDEX_BITS: u32 = 24;
const INDEX_MASK: usize = (1 << INDEX_BITS) - 1;
const CLIENT_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);
const STREAMS_MAX: usize = 32;
const STREAMS_PER_PROCESS: usize = 8;
const PERIODS_BETWEEN_TIDYING: u64 = 64;
const LIMIT_KNEE: f32 = 0.85;
const S16_SCALE: f32 = 32767.0;

#[derive(Clone, Copy)]
enum Target {
    Stream(usize),
    Mixer,
}

struct Handle {
    target: Target,
    holder: Holder,
}

pub struct Audio {
    endpoint: Endpoint,
    name: Bytes<NAME_BYTES>,
    present: bool,
    rate: u32,
    in_flight: usize,
    streams: Vec<Option<Stream>>,
    handles: Vec<Option<Handle>>,
    generations: Vec<u32>,
    volume: u16,
    muted: bool,
    gain: f32,
    watchers: Watchers,
    underruns: u64,
    mixed: u64,
    noise: u32,
    mix: Vec<Frame>,
    scratch: Vec<Frame>,
}

fn discard(cap: CPtr) {
    let _ = space::destroy(cap);
}

fn drop_cap(cap: Cap) {
    if let Cap::Slot(slot) = cap {
        discard(slot);
    }
}

fn loudness(volume: u16) -> f32 {
    let level = f32::from(volume.min(VOLUME_MAX)) / f32::from(VOLUME_MAX);
    level * level * level
}

fn ramp(frames: &mut [Frame], from: f32, to: f32) {
    let step = (to - from) / frames.len().max(1) as f32;
    for (i, frame) in frames.iter_mut().enumerate() {
        let gain = from + step * i as f32;
        frame[0] *= gain;
        frame[1] *= gain;
    }
}

fn limit(x: f32) -> f32 {
    let magnitude = x.abs();
    if magnitude <= LIMIT_KNEE {
        return x;
    }
    let headroom = 1.0 - LIMIT_KNEE;
    let squeezed = LIMIT_KNEE + headroom * hxmath::tanh(f64::from((magnitude - LIMIT_KNEE) / headroom)) as f32;
    squeezed.copysign(x)
}

impl Audio {
    pub fn new(endpoint: Endpoint, name: &[u8], present: bool, rate: u32, in_flight: usize) -> Self {
        Self {
            endpoint,
            name: Bytes::from_slice(&name[..name.len().min(NAME_BYTES)]).unwrap_or_default(),
            present,
            rate,
            in_flight,
            streams: Vec::new(),
            handles: Vec::new(),
            generations: Vec::new(),
            volume: VOLUME_MAX * 3 / 4,
            muted: false,
            gain: 0.0,
            watchers: Watchers::new(),
            underruns: 0,
            mixed: 0,
            noise: 0x9e37_79b9 ^ hxrt::random::u64() as u32 | 1,
            mix: Vec::new(),
            scratch: Vec::new(),
        }
    }

    fn target(&self, badge: usize) -> Result<Target, Error> {
        if badge & HANDLE_BADGE == 0 {
            return Err(Error::BadHandle);
        }
        let index = badge & INDEX_MASK;
        let generation = (badge & !HANDLE_BADGE) >> INDEX_BITS;
        match (self.handles.get(index), self.generations.get(index)) {
            (Some(Some(handle)), Some(&g)) if g as usize == generation => Ok(handle.target),
            _ => Err(Error::BadHandle),
        }
    }

    fn stream_of(&self, badge: usize) -> Result<usize, Error> {
        match self.target(badge)? {
            Target::Stream(id) => Ok(id),
            Target::Mixer => Err(Error::Invalid),
        }
    }

    fn stream(&mut self, id: usize) -> &mut Stream {
        self.streams[id].as_mut().expect("live stream")
    }

    fn mint(&mut self, target: Target) -> Result<Cap, Error> {
        let index = match self.handles.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.handles.push(None);
                self.generations.push(0);
                self.handles.len() - 1
            }
        };
        if index > INDEX_MASK {
            return Err(Error::TooManyHandles);
        }
        let badge = HANDLE_BADGE | (self.generations[index] as usize) << INDEX_BITS | index;
        let cap = self.endpoint.mint(CLIENT_RIGHTS, badge).map_err(|_| Error::NoMemory)?.0;
        self.handles[index] = Some(Handle {
            target,
            holder: Holder::new(cap),
        });
        if let Target::Stream(id) = target {
            self.stream(id).refs += 1;
        }
        Ok(Cap::Slot(cap))
    }

    fn streams_of(&self, owner: Option<usize>) -> usize {
        match owner {
            Some(_) => self.streams.iter().flatten().filter(|s| s.owner == owner).count(),
            None => 0,
        }
    }

    pub fn device(&mut self, badge: usize, kind: u8) -> Result<Cap, Error> {
        match kind {
            DEVICE_MIXER => self.mint(Target::Mixer),
            DEVICE_PLAYBACK => {
                let owner = role::process_of(badge);
                if self.streams_of(owner) >= STREAMS_PER_PROCESS {
                    return Err(Error::Busy);
                }
                let stream = Stream::new(self.rate, owner);
                let id = match self.streams.iter().position(Option::is_none) {
                    Some(free) => free,
                    None if self.streams.len() < STREAMS_MAX => {
                        self.streams.push(None);
                        self.streams.len() - 1
                    }
                    None => return Err(Error::Busy),
                };
                self.streams[id] = Some(stream);
                self.mint(Target::Stream(id)).inspect_err(|_| self.streams[id] = None)
            }
            _ => Err(Error::Unsupported),
        }
    }

    pub fn duplicate(&mut self, badge: usize) -> Result<Cap, Error> {
        let target = self.target(badge)?;
        self.mint(target)
    }

    pub fn close(&mut self, badge: usize) -> Result<(), Error> {
        let target = self.target(badge)?;
        self.close_handle(badge & INDEX_MASK, target);
        Ok(())
    }

    fn reap_abandoned(&mut self) {
        for index in 0..self.handles.len() {
            if let Some(handle) = self.handles[index].as_mut()
                && handle.holder.is_gone()
            {
                let target = handle.target;
                self.close_handle(index, target);
            }
        }
    }

    fn close_handle(&mut self, index: usize, target: Target) {
        if let Some(handle) = self.handles[index].take() {
            self.generations[index] = self.generations[index].wrapping_add(1);
            handle.holder.revoke();
        }
        if let Target::Stream(id) = target {
            let stream = self.stream(id);
            stream.refs -= 1;
            if stream.refs == 0
                && let Some(mut gone) = self.streams[id].take()
            {
                for writer in gone.writers.drain() {
                    writer.reply.reply::<msg::write>(Err(Error::BadHandle));
                }
                for drainer in gone.drainers.drain(..) {
                    drainer.reply::<msg::drain>(Err(Error::BadHandle));
                }
                gone.watchers.wake_all();
            }
        }
    }

    pub fn stat(&self, badge: usize) -> Result<Stat, Error> {
        let inode = match self.target(badge)? {
            Target::Stream(id) => id as u64 + FIRST_STREAM_INODE,
            Target::Mixer => MIXER_INODE,
        };
        Ok(device_stat(inode))
    }

    pub fn configure(&mut self, badge: usize, format: Format) -> Result<Format, Error> {
        let id = self.stream_of(badge)?;
        let rate = self.rate;
        Ok(self.stream(id).configure(format, rate))
    }

    pub fn write(&mut self, caller: &Caller, data: Bytes<IO_BYTES>, wait: bool) -> Result<u32, Error> {
        let id = self.stream_of(caller.badge)?;
        let stream = self.stream(id);
        let taken = match stream.writers.is_empty() {
            true => stream.take(data.as_slice()),
            false => 0,
        };
        if taken == data.as_slice().len() || (!wait && taken > 0) {
            return Ok(taken as u32);
        }
        if !wait {
            return Err(Error::WouldBlock);
        }
        let reply = caller.defer().ok_or(Error::NoMemory)?;
        stream.writers.push_back(Writer { reply, data, taken });
        Ok(0)
    }

    pub fn drain(&mut self, caller: &Caller) -> Result<(), Error> {
        let id = self.stream_of(caller.badge)?;
        let stream = self.stream(id);
        if !stream.running {
            return Ok(());
        }
        stream.start_drain();
        let reply = caller.defer().ok_or(Error::NoMemory)?;
        stream.drainers.push(reply);
        Ok(())
    }

    pub fn reset(&mut self, badge: usize) -> Result<(), Error> {
        let id = self.stream_of(badge)?;
        let stream = self.stream(id);
        stream.reset();
        for drainer in stream.drainers.drain(..) {
            drainer.reply::<msg::drain>(Ok(()));
        }
        Ok(())
    }

    pub fn delay(&mut self, badge: usize) -> Result<u32, Error> {
        let id = self.stream_of(badge)?;
        let (in_flight, rate) = (self.in_flight, self.rate);
        let stream = self.stream(id);
        let device = if stream.running { in_flight } else { 0 };
        Ok(stream.delay_bytes(device, rate) as u32)
    }

    pub fn space(&mut self, badge: usize) -> Result<u32, Error> {
        let id = self.stream_of(badge)?;
        Ok(self.stream(id).space_bytes() as u32)
    }

    pub fn set_stream_volume(&mut self, badge: usize, volume: u16) -> Result<(), Error> {
        let id = self.stream_of(badge)?;
        self.stream(id).volume = volume.min(VOLUME_MAX);
        Ok(())
    }

    pub fn poll(&mut self, badge: usize, events: u16, signal: Option<Cap>) -> Result<u16, Error> {
        let target = match self.target(badge) {
            Ok(t) => t,
            Err(e) => {
                if let Some(cap) = signal {
                    drop_cap(cap);
                }
                return Err(e);
            }
        };
        let ready = match target {
            Target::Mixer => READY_READ | READY_WRITE,
            Target::Stream(id) if self.stream(id).writable() => READY_WRITE,
            Target::Stream(_) => 0,
        } & (events | READY_ERROR);
        match (target, signal) {
            (Target::Stream(id), Some(Cap::Slot(slot))) if ready == 0 => {
                self.stream(id).watchers.add(Watcher {
                    owner: badge,
                    cap: slot,
                });
            }
            (_, Some(cap)) => drop_cap(cap),
            (_, None) => {}
        }
        Ok(ready)
    }

    pub fn output(&self) -> Output {
        Output {
            name: self.name,
            present: self.present,
            rate: self.rate,
            channels: 2,
            volume: self.volume,
            muted: self.muted,
            streams: self.streams.iter().flatten().filter(|s| s.running).count() as u32,
            underruns: self.underruns,
        }
    }

    pub fn set_volume(&mut self, volume: u16) {
        self.volume = volume.min(VOLUME_MAX);
        self.watchers.wake_all();
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.watchers.wake_all();
    }

    pub fn watch(&mut self, owner: usize, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(cap) = signal else {
            return Err(Error::Invalid);
        };
        self.watchers.add(Watcher { owner, cap });
        Ok(())
    }

    fn mix_stream(&mut self, id: usize, frames: usize) {
        let mixed = self.mixed;
        let Some(stream) = self.streams[id].as_mut() else {
            return;
        };
        self.scratch.clear();
        self.scratch.resize(frames, [0.0; 2]);
        let made = stream.produce(&mut self.scratch);
        if made < frames && stream.running && !stream.draining {
            self.underruns += 1;
            stream.running = false;
        }
        let target = loudness(stream.volume);
        ramp(&mut self.scratch[..made], stream.gain, target);
        stream.gain = target;
        for (out, frame) in self.mix.iter_mut().zip(&self.scratch[..made]) {
            out[0] += frame[0];
            out[1] += frame[1];
        }
        if stream.draining && made < frames && stream.drained_after.is_none() {
            stream.drained_after = Some(mixed + self.in_flight as u64 / frames.max(1) as u64);
        }
        if stream.drained_after.is_some_and(|after| mixed >= after) {
            stream.draining = false;
            stream.running = false;
            stream.drained_after = None;
            for drainer in stream.drainers.drain(..) {
                drainer.reply::<msg::drain>(Ok(()));
            }
        }
        stream.pump_writers();
        if stream.writable() {
            stream.watchers.wake_all();
        }
    }

    fn dither(&mut self) -> f32 {
        let mut next = || {
            self.noise ^= self.noise << 13;
            self.noise ^= self.noise >> 17;
            self.noise ^= self.noise << 5;
            self.noise as f32 / u32::MAX as f32
        };
        next() - next()
    }

    pub fn render(&mut self, out: &mut [u8]) {
        if self.mixed.is_multiple_of(PERIODS_BETWEEN_TIDYING) {
            self.reap_abandoned();
        }
        let target = if self.muted { 0.0 } else { loudness(self.volume) };
        if self.streams.iter().all(Option::is_none) {
            out.fill(0);
            self.gain = target;
            self.mixed += 1;
            return;
        }
        let frames = out.len() / 4;
        self.mix.clear();
        self.mix.resize(frames, [0.0; 2]);
        for id in 0..self.streams.len() {
            self.mix_stream(id, frames);
        }
        let mut mix = core::mem::take(&mut self.mix);
        ramp(&mut mix, self.gain, target);
        self.gain = target;
        let silent = mix.iter().all(|frame| *frame == [0.0; 2]);
        for (frame, bytes) in mix.iter().zip(out.as_chunks_mut::<4>().0) {
            for (channel, sample) in frame.iter().zip(bytes.as_chunks_mut::<2>().0) {
                let noise = if silent { 0.0 } else { self.dither() };
                let scaled = limit(*channel) * S16_SCALE + noise;
                let value =
                    hxmath::rint(f64::from(scaled)).clamp(-f64::from(S16_SCALE) - 1.0, f64::from(S16_SCALE)) as i16;
                sample.copy_from_slice(&value.to_le_bytes());
            }
        }
        self.mix = mix;
        self.mixed += 1;
    }
}
