use core::ffi::{CStr, c_char, c_int, c_ulong};
use core::sync::atomic::{AtomicUsize, Ordering};

use hxproto::Cap;
use hxproto::audio::{
    self, AUDIO_DEVICE, DEVICE_MIXER, DEVICE_PLAYBACK, FORMAT_F32, FORMAT_S16, FORMAT_S32, FORMAT_U8, Format,
    VOLUME_MAX,
};
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::CPtr;

use crate::errno::{EFAULT, EINVAL, ENODEV, ENOTTY, Errno};
use crate::state::{self, Fd};

pub const SNDCTL_DSP_RESET: c_ulong = 0x2000_5000;
pub const SNDCTL_DSP_SYNC: c_ulong = 0x2000_5001;
pub const SNDCTL_DSP_SPEED: c_ulong = 0xc004_5002;
pub const SNDCTL_DSP_STEREO: c_ulong = 0xc004_5003;
pub const SNDCTL_DSP_GETBLKSIZE: c_ulong = 0xc004_5004;
pub const SNDCTL_DSP_SETFMT: c_ulong = 0xc004_5005;
pub const SNDCTL_DSP_CHANNELS: c_ulong = 0xc004_5006;
pub const SNDCTL_DSP_SETFRAGMENT: c_ulong = 0xc004_500a;
pub const SNDCTL_DSP_GETFMTS: c_ulong = 0x4004_500b;
pub const SNDCTL_DSP_GETOSPACE: c_ulong = 0x4010_500c;
pub const SNDCTL_DSP_GETODELAY: c_ulong = 0x4004_5017;
pub const SOUND_MIXER_READ_VOLUME: c_ulong = 0x4004_4d00;
pub const SOUND_MIXER_WRITE_VOLUME: c_ulong = 0xc004_4d00;
pub const SOUND_MIXER_READ_DEVMASK: c_ulong = 0x4004_4dfe;

const GROUP_SHIFT: u32 = 8;
const GROUP_MASK: c_ulong = 0xff;
const DSP_GROUP: c_ulong = b'P' as c_ulong;
const MIXER_GROUP: c_ulong = b'M' as c_ulong;
const AFMT_QUERY: c_int = 0;
const AFMT_U8: c_int = 0x8;
const AFMT_S16_LE: c_int = 0x10;
const AFMT_S32_LE: c_int = 0x1000;
const AFMT_FLOAT: c_int = 0x1000_0000;
const VOLUME_DEVICE: c_int = 1;
const RIGHT_SHIFT: c_int = 8;
const LEVEL_MASK: c_int = 0xff;
const BLOCKS_PER_SECOND: u32 = 100;
const NO_SERVICE: usize = usize::MAX;

const PLAYBACK_PATHS: [&[u8]; 3] = [b"/dev/dsp", b"/dev/dsp0", b"/dev/audio"];
const MIXER_PATHS: [&[u8]; 2] = [b"/dev/mixer", b"/dev/mixer0"];

static SERVICE: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
pub struct AudioBufInfo {
    pub fragments: c_int,
    pub fragstotal: c_int,
    pub fragsize: c_int,
    pub bytes: c_int,
}

fn service() -> Result<audio::Client, Errno> {
    match SERVICE.load(Ordering::Acquire) {
        NO_SERVICE => Err(Errno(ENODEV)),
        0 => {
            let Some(cap) = hxrt::lookup(audio::SERVICE) else {
                SERVICE.store(NO_SERVICE, Ordering::Release);
                return Err(Errno(ENODEV));
            };
            let client = audio::Client::connect(Endpoint(cap)).map_err(Errno::from)?;
            SERVICE.store(cap, Ordering::Release);
            Ok(client)
        }
        cap => Ok(audio::Client::adopt(Endpoint(cap))),
    }
}

pub fn device_kind(name: *const c_char) -> Option<u8> {
    if name.is_null() {
        return None;
    }
    let path = unsafe { CStr::from_ptr(name) }.to_bytes();
    if !path.starts_with(b"/dev/") {
        return None;
    }
    match (PLAYBACK_PATHS.contains(&path), MIXER_PATHS.contains(&path)) {
        (true, _) => Some(DEVICE_PLAYBACK),
        (_, true) => Some(DEVICE_MIXER),
        _ => None,
    }
}

pub fn open(kind: u8) -> Result<CPtr, Errno> {
    match service()?.device(kind)? {
        Cap::Slot(cap) => Ok(cap),
        Cap::Badge(_) => Err(Errno(EINVAL)),
    }
}

fn stream_of(fd: c_int) -> Result<audio::Client, Errno> {
    let entry: Fd = state::lock()?.fd(fd)?;
    match state::file(entry.file).stat()?.device {
        AUDIO_DEVICE => Ok(audio::Client::adopt(Endpoint(entry.file))),
        _ => Err(Errno(ENOTTY)),
    }
}

pub const fn handles(request: c_ulong) -> bool {
    let group = (request >> GROUP_SHIFT) & GROUP_MASK;
    group == DSP_GROUP || group == MIXER_GROUP
}

fn wire_format(format: c_int) -> u8 {
    match format {
        AFMT_QUERY => 0,
        AFMT_U8 => FORMAT_U8,
        AFMT_S32_LE => FORMAT_S32,
        AFMT_FLOAT => FORMAT_F32,
        _ => FORMAT_S16,
    }
}

fn oss_format(format: u8) -> c_int {
    match format {
        FORMAT_U8 => AFMT_U8,
        FORMAT_S32 => AFMT_S32_LE,
        FORMAT_F32 => AFMT_FLOAT,
        _ => AFMT_S16_LE,
    }
}

fn block_bytes(format: Format) -> c_int {
    (audio::frame_bytes(format.format, format.channels) as u32 * format.rate / BLOCKS_PER_SECOND) as c_int
}

fn exchange(value: *mut c_int, change: impl FnOnce(c_int) -> Result<c_int, Errno>) -> Result<(), Errno> {
    let slot = unsafe { value.as_mut() }.ok_or(Errno(EFAULT))?;
    *slot = change(*slot)?;
    Ok(())
}

fn configure(fd: c_int, wanted: Format) -> Result<Format, Errno> {
    Ok(stream_of(fd)?.configure(wanted)?)
}

fn mixer_volume() -> Result<c_int, Errno> {
    let output = service()?.output()?;
    let level = if output.muted { 0 } else { c_int::from(output.volume) };
    Ok(level | level << RIGHT_SHIFT)
}

fn set_mixer_volume(packed: c_int) -> Result<c_int, Errno> {
    let left = packed & LEVEL_MASK;
    let right = (packed >> RIGHT_SHIFT) & LEVEL_MASK;
    let level = left.max(right).min(c_int::from(VOLUME_MAX));
    service()?.set_volume(level as u16)?;
    Ok(level | level << RIGHT_SHIFT)
}

pub fn ioctl(fd: c_int, request: c_ulong, argument: *mut c_int) -> Result<(), Errno> {
    let keep = Format::default();
    match request {
        SOUND_MIXER_READ_VOLUME => exchange(argument, |_| mixer_volume()),
        SOUND_MIXER_WRITE_VOLUME => exchange(argument, set_mixer_volume),
        SOUND_MIXER_READ_DEVMASK => exchange(argument, |_| Ok(VOLUME_DEVICE)),
        SNDCTL_DSP_RESET => Ok(stream_of(fd)?.reset()?),
        SNDCTL_DSP_SYNC => Ok(stream_of(fd)?.drain()?),
        SNDCTL_DSP_SPEED => exchange(argument, |rate| {
            let rate = u32::try_from(rate).map_err(|_| Errno(EINVAL))?;
            Ok(configure(fd, Format { rate, ..keep })?.rate as c_int)
        }),
        SNDCTL_DSP_STEREO => exchange(argument, |stereo| {
            let channels = if stereo != 0 { 2 } else { 1 };
            Ok(c_int::from(configure(fd, Format { channels, ..keep })?.channels == 2))
        }),
        SNDCTL_DSP_CHANNELS => exchange(argument, |channels| {
            let channels = u8::try_from(channels).map_err(|_| Errno(EINVAL))?;
            Ok(c_int::from(configure(fd, Format { channels, ..keep })?.channels))
        }),
        SNDCTL_DSP_SETFMT => exchange(argument, |format| {
            let format = wire_format(format);
            Ok(oss_format(configure(fd, Format { format, ..keep })?.format))
        }),
        SNDCTL_DSP_SETFRAGMENT => exchange(argument, |request| stream_of(fd).map(|_| request)),
        SNDCTL_DSP_GETFMTS => exchange(argument, |_| Ok(AFMT_U8 | AFMT_S16_LE | AFMT_S32_LE | AFMT_FLOAT)),
        SNDCTL_DSP_GETBLKSIZE => exchange(argument, |_| Ok(block_bytes(configure(fd, keep)?))),
        SNDCTL_DSP_GETODELAY => exchange(argument, |_| Ok(stream_of(fd)?.delay()? as c_int)),
        SNDCTL_DSP_GETOSPACE => {
            let info = unsafe { argument.cast::<AudioBufInfo>().as_mut() }.ok_or(Errno(EFAULT))?;
            let stream = stream_of(fd)?;
            let block = block_bytes(stream.configure(keep)?).max(1);
            let bytes = stream.space()? as c_int;
            *info = AudioBufInfo {
                fragments: bytes / block,
                fragstotal: bytes / block,
                fragsize: block,
                bytes,
            };
            Ok(())
        }
        _ => Err(Errno(ENOTTY)),
    }
}
