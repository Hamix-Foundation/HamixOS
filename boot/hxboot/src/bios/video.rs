use microhx_boot::{Framebuffer, pixel};

use crate::global::Global;
use crate::rm::{self, Regs};

const VIDEO: u8 = 0x10;
const QUERY_CONTROLLER: u32 = 0x4f00;
const QUERY_MODE: u32 = 0x4f01;
const SET_MODE: u32 = 0x4f02;
const QUERY_DISPLAY: u32 = 0x4f15;
const READ_EDID: u32 = 1;
const SUCCESS: u32 = 0x004f;
const LINEAR: u16 = 1 << 14;
const VERSION_2: u16 = 0x0200;
const VERSION_3: u16 = 0x0300;
const MODE_LIST_END: u16 = 0xffff;
const MAX_MODES: usize = 256;
const USABLE: u16 = 1 << 0 | 1 << 4 | 1 << 7;
const DIRECT_COLOUR: u8 = 6;
const BITS_PER_PIXEL: u8 = 32;
const EDID_BYTES: usize = 128;
const EDID_MAGIC: [u8; 8] = [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];
const EDID_TIMING: usize = 54;
const COMMON: (u16, u16) = (1024, 768);
const KEEP_TEXT: &str = "video=text";

#[repr(C, align(16))]
struct Answer([u8; 512]);

static ANSWER: Global<Answer> = Global::new(Answer([0; 512]));

struct Mode {
    number: u16,
    screen: Framebuffer,
}

fn word(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn ask(function: u32, ebx: u32, ecx: u32) -> Option<&'static [u8; 512]> {
    let (es, di) = rm::segment(ANSWER.get().0.as_ptr() as usize);
    let mut r = Regs {
        eax: function,
        ebx,
        ecx,
        edi: u32::from(di),
        es,
        ..Regs::default()
    };
    rm::int(VIDEO, &mut r);
    (r.eax & 0xffff == SUCCESS).then(|| &ANSWER.get().0)
}

fn native_size() -> Option<(u16, u16)> {
    ANSWER.get().0.fill(0);
    let edid = &ask(QUERY_DISPLAY, READ_EDID, 0)?[..EDID_BYTES];
    let sums = edid.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)) == 0;
    if !sums || edid[..8] != EDID_MAGIC || word(edid, EDID_TIMING) == 0 {
        return None;
    }
    let active =
        |low: usize, high: usize| u16::from(edid[EDID_TIMING + low]) | u16::from(edid[EDID_TIMING + high] & 0xf0) << 4;
    Some((active(2, 4), active(5, 7)))
}

fn describe(number: u16, version: u16) -> Option<Mode> {
    let info = ask(QUERY_MODE, 0, u32::from(number))?;
    if word(info, 0) & USABLE != USABLE || info[25] != BITS_PER_PIXEL || info[27] != DIRECT_COLOUR {
        return None;
    }
    let (pitch, colours) = match version >= VERSION_3 && word(info, 50) != 0 {
        true => (word(info, 50), 54),
        false => (word(info, 16), 31),
    };
    let format = match (info[colours + 1], info[colours + 3], info[colours + 5]) {
        (16, 8, 0) => pixel::BGRX8888,
        (0, 8, 16) => pixel::RGBX8888,
        _ => return None,
    };
    let base = u64::from(u32::from_le_bytes([info[40], info[41], info[42], info[43]]));
    let (width, height) = (word(info, 18), word(info, 20));
    if base == 0 || u32::from(pitch) < u32::from(width) * 4 {
        return None;
    }
    Some(Mode {
        number,
        screen: Framebuffer {
            base,
            size: u64::from(pitch) * u64::from(height),
            width: width.into(),
            height: height.into(),
            stride: pitch.into(),
            format,
        },
    })
}

fn choose() -> Option<Mode> {
    ANSWER.get().0[..4].copy_from_slice(b"VBE2");
    let controller = ask(QUERY_CONTROLLER, 0, 0)?;
    let version = word(controller, 4);
    if &controller[..4] != b"VESA" || version < VERSION_2 {
        return None;
    }
    let list = usize::from(word(controller, 16)) * 16 + usize::from(word(controller, 14));
    let mut numbers = [MODE_LIST_END; MAX_MODES];
    for (i, number) in numbers.iter_mut().enumerate() {
        *number = unsafe { ((list + i * 2) as *const u16).read_unaligned() };
        if *number == MODE_LIST_END {
            break;
        }
    }
    let native = native_size();
    let mut best: Option<(u32, Mode)> = None;
    for &number in numbers.iter().take_while(|&&number| number != MODE_LIST_END) {
        let Some(mode) = describe(number, version) else {
            continue;
        };
        let size = (mode.screen.width, mode.screen.height);
        let is = |wanted: (u16, u16)| size == (wanted.0.into(), wanted.1.into());
        let rank = match () {
            () if native.is_some_and(is) => 3,
            () if is(COMMON) => 2,
            () if size.0 < u32::from(COMMON.0) => 1,
            () => 0,
        };
        if best.as_ref().is_none_or(|(known, _)| rank > *known) {
            best = Some((rank, mode));
        }
    }
    best.map(|(_, mode)| mode)
}

pub fn enter(cmdline: &str) -> Framebuffer {
    if cmdline.split_ascii_whitespace().any(|word| word == KEEP_TEXT) {
        return Framebuffer::default();
    }
    let Some(mode) = choose() else {
        return Framebuffer::default();
    };
    crate::println!("hxboot: screen {}x{}", mode.screen.width, mode.screen.height);
    match ask(SET_MODE, u32::from(mode.number | LINEAR), 0) {
        Some(_) => mode.screen,
        None => Framebuffer::default(),
    }
}
