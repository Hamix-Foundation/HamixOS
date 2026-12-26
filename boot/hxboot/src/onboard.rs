use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use hxsunxi::screen::{self, ByteSoc, Fault};
use hxsunxi::{COMPATIBLE, Soc};
use microhx_boot::fdt::Fdt;
use microhx_boot::{Framebuffer, LOW_LIMIT, pixel};

use crate::uefi::{self, Error};
use crate::{efi, efimap, handoff, println};

const FRAME_ALIGN: usize = 2 << 20;

struct Registers;

impl Soc for Registers {
    fn read(&self, address: u32) -> u32 {
        unsafe { (address as usize as *const u32).read_volatile() }
    }

    fn write(&self, address: u32, value: u32) {
        unsafe { (address as usize as *mut u32).write_volatile(value) };
    }

    fn pause(&self, microseconds: u32) {
        uefi::stall(microseconds as usize);
    }
}

impl ByteSoc for Registers {
    fn read_byte(&self, address: u32) -> u8 {
        unsafe { (address as usize as *const u8).read_volatile() }
    }

    fn write_byte(&self, address: u32, value: u8) {
        unsafe { (address as usize as *mut u8).write_volatile(value) };
    }
}

struct Shown {
    base: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
}

static SHOWN: Shown = Shown {
    base: AtomicU64::new(0),
    width: AtomicU32::new(0),
    height: AtomicU32::new(0),
};

fn is_known_board() -> bool {
    uefi::config_table(&efi::DEVICE_TREE)
        .and_then(|table| efimap::fdt_from_table(table as *const u8))
        .and_then(Fdt::from_bytes)
        .and_then(|tree| tree.find_path("/"))
        .is_some_and(|root| root.is_compatible(&[COMPATIBLE]))
}

fn blank_frame() -> Result<u32, Error> {
    let bytes = screen::FRAME_BYTES as usize;
    let base = uefi::allocate_aligned(efi::memory::RESERVED, bytes, FRAME_ALIGN, Some(LOW_LIMIT))?;
    unsafe { core::ptr::write_bytes(base as usize as *mut u8, 0, bytes) };
    handoff::write_back(base, bytes);
    u32::try_from(base).map_err(|_| Error::Kernel("the frame lies above 4 GiB"))
}

pub fn start_screen() -> Result<(), Error> {
    if !is_known_board() {
        return Ok(());
    }
    match screen::find_monitor(&Registers) {
        Ok(()) => {}
        Err(Fault::NoMonitor) => {
            println!("hxboot: no monitor on HDMI");
            return Ok(());
        }
        Err(_) => return Err(Error::Missing("the HDMI transmitter")),
    }
    let frame = blank_frame()?;
    let mode = screen::start(&Registers, frame).map_err(|_| Error::Missing("the HDMI transmitter"))?;
    SHOWN.width.store(mode.width(), Ordering::Relaxed);
    SHOWN.height.store(mode.height(), Ordering::Relaxed);
    SHOWN.base.store(frame.into(), Ordering::Release);
    println!("hxboot: HDMI shows {}x{}", mode.width(), mode.height());
    Ok(())
}

pub fn framebuffer() -> Option<Framebuffer> {
    let base = SHOWN.base.load(Ordering::Acquire);
    let (width, height) = (
        SHOWN.width.load(Ordering::Relaxed),
        SHOWN.height.load(Ordering::Relaxed),
    );
    let stride = width * screen::BYTES_PER_PIXEL;
    (base != 0).then_some(Framebuffer {
        base,
        size: u64::from(stride) * u64::from(height),
        width,
        height,
        stride,
        format: pixel::BGRX8888,
    })
}
