use crate::vfs::{IO_BYTES, KIND_CHARACTER, Stat, Status};
use crate::{Bytes, Cap};

pub const SERVICE: &str = "/svc/audio";
pub const AUDIO_DEVICE: u64 = 0x6175_6400;
pub const MIXER_INODE: u64 = 1;
pub const FIRST_STREAM_INODE: u64 = 2;
const DEVICE_MODE: u16 = 0o666;

pub const fn device_stat(inode: u64) -> Stat {
    Stat {
        device: AUDIO_DEVICE,
        inode,
        kind: KIND_CHARACTER,
        mode: DEVICE_MODE,
        links: 1,
        size: 0,
        blocks: 0,
    }
}
pub const DEVICE_PLAYBACK: u8 = 1;
pub const DEVICE_MIXER: u8 = 2;
pub const FORMAT_U8: u8 = 1;
pub const FORMAT_S16: u8 = 2;
pub const FORMAT_S32: u8 = 3;
pub const FORMAT_F32: u8 = 4;
pub const CHANNELS_MAX: u8 = 2;
pub const RATE_MIN: u32 = 8000;
pub const RATE_MAX: u32 = 192_000;
pub const VOLUME_MAX: u16 = 100;
pub const NAME_BYTES: usize = 32;

pub const fn frame_bytes(format: u8, channels: u8) -> usize {
    let sample = match format {
        FORMAT_U8 => 1,
        FORMAT_S16 => 2,
        FORMAT_S32 | FORMAT_F32 => 4,
        _ => 0,
    };
    sample * channels as usize
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Format {
        pub format: u8,
        pub channels: u8,
        pub rate: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Output {
        pub name: Bytes<NAME_BYTES>,
        pub present: bool,
        pub rate: u32,
        pub channels: u8,
        pub volume: u16,
        pub muted: bool,
        pub streams: u32,
        pub underruns: u64,
    }
}

crate::protocol! {
    name "hxaudio";
    version (1, 1);
    errors {
        NotFound = 1,
        BadHandle = 7,
        Invalid = 11,
        Busy = 13,
        TooManyHandles = 14,
        Io = 15,
        NoMemory = 16,
        WouldBlock = 22,
        BeyondEnd = 24,
        Unsupported = 36,
    }
    messages {
        18 duplicate() -> Cap;
        19 close() -> ();
        22 write(data: Bytes<IO_BYTES>) -> u32;
        25 stat() -> Stat;
        44 status() -> Status;
        50 poll(events: u16, signal: Option<Cap>) -> u16;
        52 write_now(data: Bytes<IO_BYTES>) -> u32;
        100 device(kind: u8) -> Cap;
        101 configure(format: Format) -> Format;
        102 drain() -> ();
        103 reset() -> ();
        104 delay() -> u32;
        105 space() -> u32;
        106 set_stream_volume(volume: u16) -> ();
        107 output() -> Output;
        108 set_volume(volume: u16) -> ();
        109 set_muted(muted: bool) -> ();
        110 watch(signal: Cap) -> ();
    }
}
