use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};

use crate::arch::kaslr as hw;
use crate::arch::layout::{DEVICE_BASE, DEVICE_END, KERNEL_VBASE, PHYSMAP_BASE};
use crate::boot::fdt::Fdt;
use crate::mem::phys_to_virt;

const BLOCK: usize = 2 << 20;
const WINDOW_BLOCKS: usize = 512;
const GIB: usize = 1 << 30;
const DEVICE_REGION: usize = 16 * GIB;
pub const DEVICE_SPAN: usize = DEVICE_END - DEVICE_BASE;

static SLIDE: AtomicUsize = AtomicUsize::new(0);
static DEVICES: AtomicUsize = AtomicUsize::new(DEVICE_BASE);
static ENTROPY: AtomicU64 = AtomicU64::new(0);
static RANDOM: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static STATE: AtomicU8 = AtomicU8::new(State::Unset as u8);

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum State {
    Unset,
    Disabled,
    NoRoom,
    BadRelocs,
    Weak,
    Firmware,
    Hardware,
}

unsafe extern "C" {
    static __kernel_start: u8;
    static __kernel_end: u8;
    static __rel_start: u8;
    static __rel_end: u8;
}

pub fn slide() -> usize {
    SLIDE.load(Ordering::Relaxed)
}

pub fn device_base() -> usize {
    DEVICES.load(Ordering::Relaxed)
}

fn draw(choices: usize) -> usize {
    let r = mix(ENTROPY.load(Ordering::Relaxed), hw::counter());
    ENTROPY.store(r, Ordering::Relaxed);
    (r % choices as u64) as usize
}

pub fn physmap_base(span: usize) -> usize {
    let top = KERNEL_VBASE - DEVICE_REGION;
    if !RANDOM.load(Ordering::Relaxed) || span > top - PHYSMAP_BASE {
        return PHYSMAP_BASE;
    }
    PHYSMAP_BASE + draw((top - PHYSMAP_BASE - span) / GIB + 1) * GIB
}

struct Inputs {
    cmdline: &'static str,
    seed: u64,
    firmware: bool,
}

fn mix(h: u64, v: u64) -> u64 {
    let mut z = (h ^ v).wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn fold(h: u64, bytes: &[u8]) -> u64 {
    bytes.chunks(8).fold(h, |h, c| {
        let mut w = [0u8; 8];
        w[..c.len()].copy_from_slice(c);
        mix(h, u64::from_le_bytes(w))
    })
}

fn from_fdt(fdt: &Fdt<'static>, inputs: &mut Inputs) {
    let Some(chosen) = fdt.chosen() else {
        return;
    };
    if let Some(args) = chosen.prop("bootargs") {
        inputs.cmdline = args.str();
    }
    for value in fdt.seeds().filter(|v| v.iter().any(|&b| b != 0)) {
        inputs.seed = fold(inputs.seed, value);
        inputs.firmware = true;
    }
}

pub fn randomize(arg: usize) -> Option<usize> {
    if DONE.swap(true, Ordering::Relaxed) {
        return None;
    }
    let inputs = read_inputs(arg);
    relocate(inputs)
}

pub fn randomize_with(cmdline: &'static str, arg: usize) -> Option<usize> {
    if DONE.swap(true, Ordering::Relaxed) {
        return None;
    }
    let mut inputs = read_inputs(arg);
    if inputs.cmdline.is_empty() {
        inputs.cmdline = cmdline;
    }
    relocate(inputs)
}

fn read_inputs(arg: usize) -> Inputs {
    let mut inputs = Inputs {
        cmdline: "",
        seed: 0,
        firmware: false,
    };
    if crate::boot::handoff::is_block(arg) {
        let head = unsafe { core::slice::from_raw_parts(phys_to_virt(arg) as *const u8, microhx_boot::HEADER_SIZE) };
        let Ok(header) = microhx_boot::Block::header_from(head) else {
            return inputs;
        };
        let bytes = unsafe { core::slice::from_raw_parts(phys_to_virt(arg) as *const u8, header.total_size as usize) };
        let Ok(block) = microhx_boot::Block::parse(bytes) else {
            return inputs;
        };
        if let Some(tree) = block.fdt().and_then(Fdt::from_bytes) {
            from_fdt(&tree, &mut inputs);
        }
        inputs.cmdline = block.cmdline();
        if let Some(seed) = block.seed() {
            inputs.seed = seed.iter().fold(inputs.seed, |h, &w| mix(h, w));
            inputs.firmware = true;
        }
    } else if arg != 0
        && let Some(tree) = unsafe { Fdt::from_ptr(phys_to_virt(arg) as *const u8) }
    {
        from_fdt(&tree, &mut inputs);
    }
    inputs
}

fn disabled(cmdline: &str) -> bool {
    cmdline
        .split_whitespace()
        .any(|a| a == "nokaslr" || a == "kaslr=off" || a == "kaslr=0")
}

fn relocations() -> &'static [[u64; 2]] {
    let start = &raw const __rel_start as usize;
    let end = &raw const __rel_end as usize;
    unsafe { core::slice::from_raw_parts(start as *const [u64; 2], (end - start) / 16) }
}

fn apply(slide: usize) {
    for r in relocations() {
        let target = r[0] as usize as *mut usize;
        unsafe { target.write_unaligned(target.read_unaligned().wrapping_add(slide)) };
    }
}

fn set(state: State) {
    STATE.store(state as u8, Ordering::Relaxed);
}

fn relocate(inputs: Inputs) -> Option<usize> {
    if disabled(inputs.cmdline) {
        set(State::Disabled);
        return None;
    }
    let mut seed = mix(inputs.seed, hw::counter());
    let state = match hw::random() {
        Some(r) => {
            seed = mix(seed, r);
            State::Hardware
        }
        None if inputs.firmware => State::Firmware,
        None => State::Weak,
    };
    ENTROPY.store(seed, Ordering::Relaxed);
    RANDOM.store(true, Ordering::Relaxed);
    let low = KERNEL_VBASE - DEVICE_REGION;
    DEVICES.store(
        low + draw((DEVICE_REGION - DEVICE_SPAN) / BLOCK + 1) * BLOCK,
        Ordering::Relaxed,
    );
    let start = &raw const __kernel_start as usize;
    let end = &raw const __kernel_end as usize;
    if start < KERNEL_VBASE || !start.is_multiple_of(BLOCK) {
        set(State::NoRoom);
        return None;
    }
    let first = (start - KERNEL_VBASE) / BLOCK;
    if relocations().iter().any(|r| r[1] as u32 != hw::RELATIVE) {
        set(State::BadRelocs);
        return None;
    }
    let blocks = (end - start).div_ceil(BLOCK);
    if first + 2 * blocks > WINDOW_BLOCKS {
        set(State::NoRoom);
        return None;
    }
    set(state);
    let lowest = first + blocks;
    let choices = WINDOW_BLOCKS - blocks - lowest + 1;
    let slot = lowest + draw(choices);
    let slide = (slot - first) * BLOCK;
    hw::map_window(slot, first);
    apply(slide);
    SLIDE.store(slide, Ordering::Relaxed);
    Some(slide)
}

pub fn report() {
    let why = match STATE.load(Ordering::Relaxed) {
        s if s == State::Disabled as u8 => "disabled on the command line",
        s if s == State::NoRoom as u8 => "off, the image does not fit",
        s if s == State::BadRelocs as u8 => "off, the image has non-relative relocations",
        s if s == State::Weak as u8 => "seeded from the timer only",
        s if s == State::Firmware as u8 => "seeded by the firmware or boot loader",
        s if s == State::Hardware as u8 => "seeded by the cpu rng",
        _ => "not supported on this architecture",
    };
    crate::kprintln!("kaslr: kernel at {:#x}, {}", &raw const __kernel_start as usize, why);
}
