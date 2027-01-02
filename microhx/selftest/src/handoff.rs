use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use microhx_sys::abi::bootinfo::extra::{self, ENTROPY_BYTES, Framebuffer};
use microhx_sys::abi::bootinfo::{SLOT_CNODE, SLOT_TCB};
use microhx_sys::abi::{Error, ObjectType, Rights};
use microhx_sys::invoke::*;
use microhx_sys::{counter, println};

use super::{Env, contains, kernel_log, phys_va, spawn_on};

const ARM_FEATURES: [u64; 9] = [
    extra::cpu::ARM_CRC32,
    extra::cpu::ARM_RANDOM,
    extra::cpu::ARM_AES,
    extra::cpu::ARM_PMULL,
    extra::cpu::ARM_SHA1,
    extra::cpu::ARM_SHA2,
    extra::cpu::ARM_SHA512,
    extra::cpu::ARM_SHA3,
    extra::cpu::ARM_ATOMICS,
];
const COUNTER_READS: usize = 10_000;
const PAGE: usize = 4096;
const STOP_MARKER: &str = "selftest: platform stop";
const RESET_OPTION: &str = "selftest.reset";

pub fn cmdline(env: &Env) -> &'static str {
    microhx_sys::boot_records(env.bi)
        .record(extra::CMDLINE)
        .and_then(|b| core::str::from_utf8(b).ok())
        .unwrap_or("")
}

static REMOTE_SEEN: AtomicU64 = AtomicU64::new(0);
static REMOTE_DONE: AtomicUsize = AtomicUsize::new(0);

extern "C" fn remote_counter(published: usize) -> ! {
    let before = unsafe { (*(published as *const AtomicU64)).load(Ordering::Acquire) };
    let mine = counter();
    REMOTE_SEEN.store(if mine >= before { mine } else { 0 }, Ordering::Relaxed);
    REMOTE_DONE.store(1, Ordering::Release);
    super::park()
}

static PUBLISHED: AtomicU64 = AtomicU64::new(0);

pub fn test_counter(env: &mut Env) {
    let freq = env.bi.counter_frequency as u64;
    let clock = microhx_sys::debug_clock();
    check!(freq != 0, "boot info has no counter frequency");
    check!(
        freq == clock.frequency,
        "boot info counter frequency {freq} differs from the kernel clock {}",
        clock.frequency
    );
    let before = counter();
    let kernel = microhx_sys::debug_clock().now;
    let after = counter();
    check!(
        before <= kernel && kernel <= after,
        "user counter and kernel clock disagree: {before} <= {kernel} <= {after}"
    );
    let mut last = counter();
    let start = last;
    for _ in 0..COUNTER_READS {
        let now = counter();
        check!(now >= last, "counter went backwards: {last} -> {now}");
        last = now;
    }
    let per_read = (last - start) / COUNTER_READS as u64;
    let syscall_start = counter();
    for _ in 0..COUNTER_READS / 10 {
        microhx_sys::debug_clock();
    }
    let per_syscall = (counter() - syscall_start) / (COUNTER_READS / 10) as u64;
    check!(
        per_read <= per_syscall,
        "a counter read ({per_read} ticks) costs more than a clock syscall ({per_syscall} ticks)"
    );
    println!(
        "  counter at {} kHz, {} ns per read, {} ns per clock syscall",
        freq / 1000,
        microhx_sys::counter_to_ns(per_read, freq),
        microhx_sys::counter_to_ns(per_syscall, freq)
    );
    if env.cpus() < 2 {
        return;
    }
    let mark = env.next;
    PUBLISHED.store(counter(), Ordering::Release);
    let published = PUBLISHED.load(Ordering::Relaxed);
    let t = spawn_on(env, remote_counter, (&raw const PUBLISHED) as usize, 100, 0, 1);
    let done = super::spin_until(1 << 30, || REMOTE_DONE.load(Ordering::Acquire) != 0);
    check!(done, "thread on cpu 1 never read the counter");
    let seen = REMOTE_SEEN.load(Ordering::Relaxed);
    check!(
        seen >= published,
        "counter on cpu 1 is behind cpu 0: published {published}, read {seen}"
    );
    tcb_suspend(t).unwrap();
    env.release(mark);
}

fn seed_properties_scrubbed(env: &Env) -> bool {
    if env.bi.fdt == 0 {
        return true;
    }
    let tree = unsafe { core::slice::from_raw_parts(env.bi.fdt as *const u8, env.bi.fdt_size) };
    let be = |off: usize| u32::from_be_bytes(tree[off..off + 4].try_into().unwrap()) as usize;
    let (structs, strings) = (be(8), be(12));
    let mut off = structs;
    while off + 4 <= strings {
        match be(off) {
            1 => {
                off += 4;
                while tree[off] != 0 {
                    off += 1;
                }
                off = (off + 4) & !3;
            }
            3 => {
                let (len, name) = (be(off + 4), be(off + 8));
                let value = &tree[off + 12..off + 12 + len];
                let name = &tree[strings + name..];
                let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(0)];
                if (name == b"kaslr-seed" || name == b"rng-seed") && value.iter().any(|&b| b != 0) {
                    return false;
                }
                off = (off + 12 + len + 3) & !3;
            }
            9 => break,
            _ => off += 4,
        }
    }
    true
}

const NANOS_PER_SECOND: i64 = 1_000_000_000;
const EARLIEST_WALL_CLOCK: i64 = 1_577_836_800;

pub fn test_records(env: &mut Env) {
    check!(env.bi.extra != 0, "boot info has no extra records");
    let mut kinds = 0u32;
    for (kind, data) in microhx_sys::boot_records(env.bi) {
        check!(
            (extra::CMDLINE..=extra::CPU_FEATURES).contains(&kind),
            "unknown boot record kind {kind}"
        );
        check!(kinds & 1 << kind == 0, "boot record {kind} appears twice");
        kinds |= 1 << kind;
        match kind {
            extra::CMDLINE => check!(core::str::from_utf8(data).is_ok(), "cmdline is not utf-8"),
            extra::ENTROPY => check!(data.len() == ENTROPY_BYTES, "entropy record of {} bytes", data.len()),
            extra::INITRD => check!(extra::Initrd::from_bytes(data).is_some(), "short initrd record"),
            extra::INITRD_MEMORY => check!(
                extra::InitrdMemory::from_bytes(data).is_some(),
                "short initrd memory record"
            ),
            extra::WALL_CLOCK => check!(
                data.len() == extra::WALL_CLOCK_BYTES && extra::WallClock::from_bytes(data).is_some(),
                "wall clock record of {} bytes",
                data.len()
            ),
            extra::CPU_FEATURES => {
                let known = match cfg!(target_arch = "aarch64") {
                    true => ARM_FEATURES.iter().fold(0, |all, feature| all | feature),
                    false => 0,
                };
                check!(
                    data.len() == extra::CPU_FEATURES_BYTES
                        && extra::cpu_features(data).is_some_and(|features| features & !known == 0),
                    "cpu features record {data:x?}"
                );
            }
            _ => check!(Framebuffer::from_bytes(data).is_some(), "short framebuffer record"),
        }
    }
    check!(kinds & 1 << extra::CMDLINE != 0, "no cmdline record");
    check!(kinds & 1 << extra::CPU_FEATURES != 0, "no cpu features record");
    let line = cmdline(env);
    let mut text = [0u8; 8192];
    let len = kernel_log(&mut text);
    if !line.is_empty() {
        let mut expected = [0u8; 256];
        let prefix = b"cmdline: ";
        let n = (prefix.len() + line.len()).min(expected.len());
        expected[..prefix.len()].copy_from_slice(prefix);
        expected[prefix.len()..n].copy_from_slice(&line.as_bytes()[..n - prefix.len()]);
        check!(
            contains(&text[..len], &expected[..n]),
            "cmdline record '{line}' differs from the kernel's"
        );
    }
    println!("  cmdline '{line}'");
    check!(
        seed_properties_scrubbed(env),
        "the device tree copy still carries the boot seeds"
    );
    match microhx_sys::boot_records(env.bi).record(extra::ENTROPY) {
        Some(seed) => {
            check!(seed.iter().any(|&b| b != 0), "entropy record is all zero");
            let distinct = (1..seed.len()).filter(|&i| !seed[..i].contains(&seed[i])).count() + 1;
            check!(distinct >= 16, "entropy record has only {distinct} distinct bytes");
            println!("  {} bytes of boot entropy, {distinct} distinct", seed.len());
        }
        None => {
            check!(
                contains(&text[..len], b"entropy for user space: none"),
                "no entropy record although the kernel found a source"
            );
            println!("  no boot entropy source on this machine");
        }
    }
    match microhx_sys::boot_records(env.bi)
        .record(extra::WALL_CLOCK)
        .and_then(extra::WallClock::from_bytes)
    {
        Some(clock) => {
            let seconds = clock.unix_ns / NANOS_PER_SECOND;
            check!(
                clock.counter <= microhx_sys::counter(),
                "wall clock counter {} is ahead of the counter",
                clock.counter
            );
            check!(seconds > EARLIEST_WALL_CLOCK, "wall clock {seconds} s is before 2020");
            println!("  wall clock from the firmware: {seconds} s since the epoch");
        }
        None => println!("  no wall clock from the boot loader"),
    }
    match microhx_sys::boot_records(env.bi)
        .record(extra::FRAMEBUFFER)
        .and_then(Framebuffer::from_bytes)
    {
        Some(fb) => test_framebuffer(env, fb),
        None => println!("  no framebuffer"),
    }
}

fn test_framebuffer(env: &mut Env, fb: Framebuffer) {
    check!(
        fb.width > 0 && fb.height > 0 && fb.stride >= fb.width * 4,
        "framebuffer geometry {}x{} stride {}",
        fb.width,
        fb.height,
        fb.stride
    );
    check!(
        fb.size >= fb.stride as u64 * fb.height as u64,
        "framebuffer of {} bytes is too small",
        fb.size
    );
    check!(
        fb.format == extra::pixel::RGBX8888 || fb.format == extra::pixel::BGRX8888,
        "framebuffer format {}",
        fb.format
    );
    let last = (fb.base + fb.size - 1) as usize & !(PAGE - 1);
    for page in [fb.base as usize & !(PAGE - 1), last] {
        let Some(va) = phys_va(env, page) else {
            check!(false, "framebuffer page {page:#x} is not in a device untyped");
            return;
        };
        let pixel = va as *mut u32;
        unsafe { pixel.write_volatile(0x00ff_8000) };
        let back = unsafe { pixel.read_volatile() } & 0x00ff_ffff;
        check!(
            back == 0x00ff_8000,
            "framebuffer pixel at {page:#x} read back {back:#x}"
        );
    }
    println!(
        "  framebuffer {}x{} at {:#x}, both ends mapped through device untyped",
        fb.width, fb.height, fb.base
    );
}

pub fn test_platform_control(env: &mut Env) {
    let control = env.bi.platform_control;
    check!(control != 0, "boot info has no platform control slot");
    let mark = env.next;
    let copy = env.slot();
    cnode_copy(SLOT_CNODE, copy, 64, SLOT_CNODE, control, 64, Rights::ALL).expect("copy platform control");
    let frame = env.retype(ObjectType::SmallFrame, 0).unwrap();
    let r = platform_control_power_off(frame);
    check!(r == Error::IllegalOperation, "power off through a frame: {r:?}");
    let r = platform_control_reset(SLOT_TCB);
    check!(r == Error::IllegalOperation, "reset through a tcb: {r:?}");
    let wrong = tcb_suspend(copy);
    check!(
        wrong == Err(Error::IllegalOperation),
        "platform control accepted a tcb label: {wrong:?}"
    );
    #[cfg(target_arch = "x86_64")]
    {
        let r = platform_control_power_off(copy);
        check!(
            r == Error::IllegalOperation,
            "power off on x86_64 belongs to hxacpi, the kernel said {r:?}"
        );
    }
    env.release(mark);
}

pub fn stop(env: &Env) -> ! {
    let control = env.bi.platform_control;
    let reset = cmdline(env).split_ascii_whitespace().any(|a| a == RESET_OPTION);
    println!("{STOP_MARKER} ({})", if reset { "reset" } else { "power off" });
    let power = if reset {
        Error::IllegalOperation
    } else {
        platform_control_power_off(control)
    };
    let r = platform_control_reset(control);
    println!("  platform control returned: power off {power:?}, reset {r:?}");
    super::fail()
}

const PATTERN_NAME: &str = "etc/selftest/pattern";
const PATTERN_LINK: &str = "etc/selftest/pattern-link";
const PATTERN_LEN: usize = 4099;
const SELFTEST_PATH: &str = "bin/microhx-selftest";

fn pattern_byte(i: usize) -> u8 {
    (i * 7 + i / 251) as u8
}

pub fn test_initrd(env: &mut Env) {
    use microhx_boot::cpio::Archive;
    let Some(record) = microhx_sys::boot_records(env.bi)
        .record(extra::INITRD)
        .and_then(extra::Initrd::from_bytes)
    else {
        check!(false, "no initrd record");
        return;
    };
    let bytes = unsafe { core::slice::from_raw_parts(record.vaddr as *const u8, record.size as usize) };
    let archive = Archive::new(bytes);
    let entries = archive.validate();
    check!(entries.is_ok_and(|n| n >= 4), "initrd archive: {entries:?}");
    let root = archive.find(SELFTEST_PATH).ok().flatten();
    check!(
        root.is_some_and(|r| r.is_regular() && r.data.starts_with(b"\x7fELF")),
        "root task missing from the initrd"
    );
    let dir = archive.find("etc/selftest").ok().flatten();
    check!(dir.is_some_and(|d| d.is_directory()), "directory entry lost");
    let Some(file) = archive.find(PATTERN_NAME).ok().flatten() else {
        check!(false, "{PATTERN_NAME} missing from the initrd");
        return;
    };
    check!(file.data.len() == PATTERN_LEN, "pattern of {} bytes", file.data.len());
    let bad = file.data.iter().enumerate().position(|(i, &b)| b != pattern_byte(i));
    check!(bad.is_none(), "pattern differs at byte {bad:?}");
    let link = archive.find(PATTERN_LINK).ok().flatten();
    check!(
        link.is_some_and(|l| l.is_regular() && l.data == file.data),
        "hard link {PATTERN_LINK} does not share the pattern"
    );
    let frame_size = 1usize << record.frame_bits;
    let frames = (record.frames_start as usize)..(record.frames_end as usize);
    check!(
        frames.len() == (record.size as usize).div_ceil(frame_size),
        "{} initrd frames for {} bytes",
        frames.len(),
        record.size
    );
    let base = frame_address(frames.start).expect("initrd frame address");
    for (i, f) in frames.clone().enumerate() {
        let pa = frame_address(f).expect("initrd frame address");
        check!(
            pa == base + i * frame_size,
            "initrd frame {i} at {pa:#x}, not contiguous from {base:#x}"
        );
    }
    check!(
        Archive::new(&[0u8; 200]).validate().is_err() && Archive::new(&bytes[..bytes.len() - 20]).validate().is_err(),
        "a damaged archive was accepted"
    );
    println!(
        "  {} byte archive at {:#x} in {} frames of 2^{} bytes, root task and pattern intact",
        record.size,
        record.vaddr,
        frames.len(),
        record.frame_bits
    );
}

const RECLAIMED_VA: usize = 0x3800_0000;

pub fn test_initrd_memory(env: &mut Env) {
    let records = microhx_sys::boot_records(env.bi);
    let (Some(initrd), Some(memory)) = (
        records.record(extra::INITRD).and_then(extra::Initrd::from_bytes),
        records
            .record(extra::INITRD_MEMORY)
            .and_then(extra::InitrdMemory::from_bytes),
    ) else {
        check!(false, "no initrd memory record");
        return;
    };
    let untypeds = (memory.untyped_start as usize)..(memory.untyped_end as usize);
    let frames = (initrd.frames_start as usize)..(initrd.frames_end as usize);
    check!(
        untypeds.len() == memory.untyped_bits().count()
            && memory.size == (frames.len() as u64) << initrd.frame_bits
            && frame_address(frames.start) == Ok(memory.paddr as usize),
        "initrd memory {memory:?} does not describe frames {frames:?}"
    );
    let probe = env.slot();
    let r = untyped_retype(untypeds.start, ObjectType::SmallFrame, 0, SLOT_CNODE, 0, 0, probe, 1);
    check!(
        r == Err(Error::NotEnoughMemory),
        "initrd untyped reused while mapped: {r:?}"
    );
    for ut in untypeds.clone() {
        cnode_revoke(SLOT_CNODE, ut, 64).expect("revoke initrd untyped");
    }
    let gone = frames.clone().filter(|&f| frame_address(f).is_ok()).count();
    check!(gone == 0, "{gone} initrd frames survived the revoke");
    let mut base = memory.paddr as usize;
    for (ut, bits) in untypeds.clone().zip(memory.untyped_bits()) {
        let frame = env.slot();
        untyped_retype(ut, ObjectType::SmallFrame, 0, SLOT_CNODE, 0, 0, frame, 1).expect("retype reclaimed memory");
        check!(
            frame_address(frame) == Ok(base),
            "reclaimed frame not at the start of its untyped"
        );
        env.map_frame(frame, RECLAIMED_VA);
        let page = unsafe { core::slice::from_raw_parts(RECLAIMED_VA as *const u64, 512) };
        check!(page.iter().all(|&w| w == 0), "reclaimed initrd memory was not cleared");
        cnode_delete(SLOT_CNODE, frame, 64).unwrap();
        base += 1 << bits;
    }
    println!(
        "  {} MiB of initrd memory returned through {} untyped caps",
        memory.size >> 20,
        untypeds.len()
    );
}
