use core::fmt::{self, Write};

use microhx_boot::splash::{self, Rgb, Surface};
use microhx_boot::{Framebuffer, font, pixel};

use crate::efi::{self, ConsoleControl, GraphicsMode, GraphicsModeInfo, GraphicsOutput, Handle};
use crate::splash::{Screen, quiet, screen_of};
use crate::uefi;

const FORMAT_RGBX: u32 = 0;
const FORMAT_BGRX: u32 = 1;
const FORMAT_MASKS: u32 = 2;
const LOW_BYTE: u32 = 0xff;
const MIDDLE_BYTE: u32 = 0xff00;
const HIGH_BYTE: u32 = 0xff_0000;
const TEXT_MODE: u32 = 0;
const WHITE: Rgb = Rgb(255, 255, 255);
const MARGIN: usize = 8;
const SCALE: usize = 2;
const CELL_WIDTH: usize = font::WIDTH * SCALE;
const CELL_HEIGHT: usize = font::HEIGHT * SCALE;

fn pixel_format(info: &GraphicsModeInfo) -> Option<u32> {
    match (info.pixel_format, info.pixel_bitmask) {
        (FORMAT_RGBX, _) | (FORMAT_MASKS, [LOW_BYTE, MIDDLE_BYTE, HIGH_BYTE, _]) => Some(pixel::RGBX8888),
        (FORMAT_BGRX, _) | (FORMAT_MASKS, [HIGH_BYTE, MIDDLE_BYTE, LOW_BYTE, _]) => Some(pixel::BGRX8888),
        _ => None,
    }
}

fn current_mode(output: *mut GraphicsOutput) -> Option<&'static GraphicsMode> {
    let mode = unsafe { (*output).mode };
    (!mode.is_null()).then(|| unsafe { &*mode })
}

fn describe(output: *mut GraphicsOutput) -> Option<Framebuffer> {
    let mode = current_mode(output)?;
    if mode.info.is_null() || mode.frame_buffer_base == 0 {
        return None;
    }
    let info = unsafe { &*mode.info };
    Some(Framebuffer {
        base: mode.frame_buffer_base,
        size: mode.frame_buffer_size as u64,
        width: info.horizontal_resolution,
        height: info.vertical_resolution,
        stride: info.pixels_per_scan_line.saturating_mul(4),
        format: pixel_format(info)?,
    })
}

fn is_console(handle: Handle) -> bool {
    uefi::protocol::<u8>(handle, &efi::CONSOLE_OUT_DEVICE).is_ok()
}

pub fn framebuffer() -> Option<Framebuffer> {
    #[cfg(feature = "orangepi-zero2w")]
    if let Some(shown) = crate::onboard::framebuffer() {
        return Some(shown);
    }
    firmware_framebuffer()
}

fn firmware_framebuffer() -> Option<Framebuffer> {
    let mut first = None;
    let mut console = None;
    uefi::for_each_handle(&efi::GRAPHICS_OUTPUT, |handle| {
        let Some(found) = uefi::protocol(handle, &efi::GRAPHICS_OUTPUT).ok().and_then(describe) else {
            return;
        };
        if is_console(handle) {
            console = console.or(Some(found));
        }
        first = first.or(Some(found));
    });
    console.or(first)
}

pub fn show_text() {
    if let Some(control) = uefi::locate::<ConsoleControl>(&efi::CONSOLE_CONTROL) {
        let _ = unsafe { ((*control).set_mode)(control, TEXT_MODE) };
    }
}

#[cfg(target_arch = "x86_64")]
fn is_virtual_machine() -> bool {
    const FEATURES: u32 = 1;
    const HYPERVISOR: u32 = 1 << 31;
    core::arch::x86_64::__cpuid(FEATURES).ecx & HYPERVISOR != 0
}

#[cfg(not(target_arch = "x86_64"))]
fn is_virtual_machine() -> bool {
    false
}

pub fn wake_virtual_screen() {
    if !is_virtual_machine() {
        return;
    }
    let output = uefi::locate::<GraphicsOutput>(&efi::GRAPHICS_OUTPUT);
    if let Some((output, mode)) = output.and_then(|o| current_mode(o).map(|mode| (o, mode.mode))) {
        let _ = unsafe { ((*output).set_mode)(output, mode) };
    }
}

struct StatusLine {
    screen: Screen,
    top: usize,
    column: usize,
}

impl StatusLine {
    fn columns(&self) -> usize {
        self.screen.width().saturating_sub(MARGIN) / CELL_WIDTH
    }

    fn draw(&mut self, c: u8) {
        if self.column >= self.columns() {
            return;
        }
        let glyph = font::glyph(c);
        let left = MARGIN + self.column * CELL_WIDTH;
        for y in 0..CELL_HEIGHT {
            for x in 0..CELL_WIDTH {
                let colour = if font::lit(glyph, y / SCALE, x / SCALE) {
                    WHITE
                } else {
                    splash::BLACK
                };
                self.screen.put(left + x, self.top + y, colour);
            }
        }
        self.column += 1;
    }
}

impl Write for StatusLine {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.bytes().for_each(|c| self.draw(c));
        Ok(())
    }
}

pub fn status(text: fmt::Arguments) {
    if quiet() {
        return;
    }
    let Some(screen) = framebuffer().as_ref().and_then(screen_of) else {
        return;
    };
    let Some(top) = screen.height().checked_sub(CELL_HEIGHT + MARGIN) else {
        return;
    };
    let mut line = StatusLine { screen, top, column: 0 };
    let _ = line.write_fmt(text);
    while line.column < line.columns() {
        line.draw(b' ');
    }
    line.screen.flush();
}
