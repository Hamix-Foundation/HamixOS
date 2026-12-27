use std::ffi::{c_int, c_void};
use std::ptr::{NonNull, null, null_mut};

#[repr(C)]
struct RawPacketInfo {
    kind: i32,
    is_key: i32,
    bytes: i32,
    pts: i64,
    dts: i64,
    duration: i64,
}

#[repr(C)]
struct RawFrameInfo {
    pts: i64,
    width: i32,
    height: i32,
    samples: i32,
    is_hard: i32,
}

type ReadFn = extern "C" fn(*mut c_void, *mut u8, c_int) -> c_int;
type SeekFn = extern "C" fn(*mut c_void, i64, c_int) -> i64;

unsafe extern "C" {
    fn film_hardware(h264: &mut c_int, vp9: &mut c_int, av1: &mut c_int) -> c_int;
    fn film_source_open(owner: *mut c_void, read: ReadFn, seek: Option<SeekFn>, length: &mut i64) -> *mut c_void;
    fn film_source_free(source: *mut c_void);
    fn film_source_params(source: *mut c_void, kind: c_int) -> *mut c_void;
    fn film_source_seek(source: *mut c_void, to: i64) -> c_int;
    fn film_source_next(source: *mut c_void, info: *mut RawPacketInfo) -> *mut c_void;
    fn film_params_size(params: *const c_void, width: &mut c_int, height: &mut c_int);
    fn film_params_free(params: *mut c_void);
    fn film_packet_free(packet: *mut c_void);
    fn film_decoder_new(params: *const c_void, threads: c_int) -> *mut c_void;
    fn film_decoder_free(decoder: *mut c_void);
    fn film_decoder_send(decoder: *mut c_void, packet: *const c_void) -> c_int;
    fn film_decoder_receive(decoder: *mut c_void, info: *mut RawFrameInfo) -> c_int;
    fn film_decoder_flush(decoder: *mut c_void);
    fn film_decoder_picture(decoder: *mut c_void, into: *mut u32, width: c_int, height: c_int) -> c_int;
    fn film_decoder_samples(decoder: *mut c_void, into: *mut i16, room: c_int, rate: c_int, speed: c_int) -> c_int;
    fn film_speaker_prepare();
    fn film_speaker_open(rate: c_int) -> *mut c_void;
    fn film_speaker_write(speaker: *mut c_void, samples: *const i16, frames: c_int) -> c_int;
    fn film_speaker_delay(speaker: *mut c_void) -> i64;
    fn film_speaker_drop(speaker: *mut c_void);
    fn film_speaker_close(speaker: *mut c_void);
}

const END_OF_FILE: c_int = -0x2046_4f45;
const FAILED: i64 = -1;
const SIZE_REQUEST: c_int = 0x10000;
const FORCED: c_int = 0x20000;

pub const VIDEO: usize = 0;
pub const AUDIO: usize = 1;
pub const CHANNELS: usize = 2;

pub trait Bytes: Send {
    fn read(&mut self, into: &mut [u8]) -> usize;
    fn length(&self) -> Option<u64>;
    fn position(&self) -> u64;
    fn move_to(&mut self, to: u64);
}

pub fn hardware() -> hxweb_wire::Hardware {
    let (mut h264, mut vp9, mut av1) = (0, 0, 0);
    unsafe { film_hardware(&mut h264, &mut vp9, &mut av1) };
    hxweb_wire::Hardware {
        h264: h264 != 0,
        vp9: vp9 != 0,
        av1: av1 != 0,
    }
}

pub fn prepare_sound() {
    unsafe { film_speaker_prepare() }
}

extern "C" fn read_bytes<B: Bytes>(owner: *mut c_void, into: *mut u8, size: c_int) -> c_int {
    let source = unsafe { &mut *owner.cast::<B>() };
    let room = unsafe { std::slice::from_raw_parts_mut(into, size.max(0) as usize) };
    match source.read(room) {
        0 => END_OF_FILE,
        count => count as c_int,
    }
}

extern "C" fn seek_bytes<B: Bytes>(owner: *mut c_void, offset: i64, whence: c_int) -> i64 {
    let source = unsafe { &mut *owner.cast::<B>() };
    let length = source.length().map_or(FAILED, |l| l as i64);
    let to = match whence & !FORCED {
        SIZE_REQUEST => return length,
        libc_seek::SET => offset,
        libc_seek::CUR => source.position() as i64 + offset,
        libc_seek::END if length >= 0 => length + offset,
        _ => return FAILED,
    };
    if to < 0 {
        return FAILED;
    }
    source.move_to(to as u64);
    to
}

mod libc_seek {
    use std::ffi::c_int;
    pub const SET: c_int = 0;
    pub const CUR: c_int = 1;
    pub const END: c_int = 2;
}

pub struct Params(NonNull<c_void>);

unsafe impl Send for Params {}
unsafe impl Sync for Params {}

impl Params {
    pub fn size(&self) -> (u32, u32) {
        let (mut width, mut height) = (0, 0);
        unsafe { film_params_size(self.0.as_ptr(), &mut width, &mut height) };
        (width.max(0) as u32, height.max(0) as u32)
    }
}

impl Drop for Params {
    fn drop(&mut self) {
        unsafe { film_params_free(self.0.as_ptr()) }
    }
}

struct RawPacket(NonNull<c_void>);

unsafe impl Send for RawPacket {}
unsafe impl Sync for RawPacket {}

impl Drop for RawPacket {
    fn drop(&mut self) {
        unsafe { film_packet_free(self.0.as_ptr()) }
    }
}

pub struct Packet {
    raw: RawPacket,
    pub kind: usize,
    pub is_key: bool,
    pub bytes: usize,
    pub pts: i64,
    pub dts: i64,
    pub duration: i64,
}

pub struct Source<B: Bytes> {
    raw: NonNull<c_void>,
    pub length: Option<i64>,
    _owner: Box<B>,
}

unsafe impl<B: Bytes> Send for Source<B> {}

impl<B: Bytes> Source<B> {
    pub fn open(bytes: B, can_seek: bool) -> Option<Self> {
        let mut owner = Box::new(bytes);
        let mut length = 0;
        let seek = can_seek.then_some(seek_bytes::<B> as SeekFn);
        let pointer = (&raw mut *owner).cast();
        let raw = NonNull::new(unsafe { film_source_open(pointer, read_bytes::<B>, seek, &mut length) })?;
        Some(Self {
            raw,
            length: (length >= 0).then_some(length),
            _owner: owner,
        })
    }

    pub fn params(&self, kind: usize) -> Option<Params> {
        NonNull::new(unsafe { film_source_params(self.raw.as_ptr(), kind as c_int) }).map(Params)
    }

    pub fn seek(&mut self, to: i64) {
        unsafe { film_source_seek(self.raw.as_ptr(), to) };
    }
}

impl<B: Bytes> Iterator for Source<B> {
    type Item = Packet;

    fn next(&mut self) -> Option<Packet> {
        let mut info = RawPacketInfo {
            kind: 0,
            is_key: 0,
            bytes: 0,
            pts: 0,
            dts: 0,
            duration: 0,
        };
        let raw = NonNull::new(unsafe { film_source_next(self.raw.as_ptr(), &raw mut info) })?;
        Some(Packet {
            raw: RawPacket(raw),
            kind: info.kind as usize,
            is_key: info.is_key != 0,
            bytes: info.bytes.max(0) as usize,
            pts: info.pts,
            dts: info.dts,
            duration: info.duration.max(0),
        })
    }
}

impl<B: Bytes> Drop for Source<B> {
    fn drop(&mut self) {
        unsafe { film_source_free(self.raw.as_ptr()) }
    }
}

pub struct Frame {
    pub pts: Option<i64>,
    pub samples: usize,
}

pub struct Decoder(NonNull<c_void>);

impl Decoder {
    pub fn new(params: &Params, threads: usize) -> Option<Self> {
        NonNull::new(unsafe { film_decoder_new(params.0.as_ptr(), threads as c_int) }).map(Self)
    }

    pub fn send(&mut self, packet: Option<&Packet>) -> bool {
        let raw = packet.map_or(null(), |p| p.raw.0.as_ptr().cast_const());
        unsafe { film_decoder_send(self.0.as_ptr(), raw) != 0 }
    }

    pub fn receive(&mut self) -> Option<Frame> {
        let mut info = RawFrameInfo {
            pts: 0,
            width: 0,
            height: 0,
            samples: 0,
            is_hard: 0,
        };
        let got = unsafe { film_decoder_receive(self.0.as_ptr(), &raw mut info) };
        (got == 1).then_some(Frame {
            pts: (info.pts != i64::MIN).then_some(info.pts),
            samples: info.samples.max(0) as usize,
        })
    }

    pub fn flush(&mut self) {
        unsafe { film_decoder_flush(self.0.as_ptr()) }
    }

    pub fn picture(&mut self, width: u32, height: u32) -> Option<Vec<u32>> {
        let mut pixels = vec![0u32; width as usize * height as usize];
        let into = pixels.as_mut_ptr();
        let done = unsafe { film_decoder_picture(self.0.as_ptr(), into, width as c_int, height as c_int) };
        (done == 0).then_some(pixels)
    }

    pub fn samples(&mut self, frame: &Frame, rate: u32, speed: u32) -> Vec<i16> {
        const SPARE: usize = 4096;
        const SLOWEST_RATE: usize = 2000;
        let room = frame.samples * (rate as usize / SLOWEST_RATE).max(1) + SPARE;
        let mut samples = vec![0i16; room * CHANNELS];
        let into = samples.as_mut_ptr();
        let count =
            unsafe { film_decoder_samples(self.0.as_ptr(), into, room as c_int, rate as c_int, speed as c_int) };
        samples.truncate(count.max(0) as usize * CHANNELS);
        samples
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { film_decoder_free(self.0.as_ptr()) }
    }
}

pub struct Speaker(*mut c_void);

unsafe impl Send for Speaker {}

impl Speaker {
    pub fn open(rate: u32) -> Option<Self> {
        let raw = unsafe { film_speaker_open(rate as c_int) };
        (raw != null_mut()).then_some(Self(raw))
    }

    pub fn write(&mut self, samples: &[i16]) -> bool {
        unsafe { film_speaker_write(self.0, samples.as_ptr(), (samples.len() / CHANNELS) as c_int) >= 0 }
    }

    pub fn delay(&mut self) -> i64 {
        unsafe { film_speaker_delay(self.0) }.max(0)
    }

    pub fn silence(&mut self) {
        unsafe { film_speaker_drop(self.0) }
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        unsafe { film_speaker_close(self.0) }
    }
}
