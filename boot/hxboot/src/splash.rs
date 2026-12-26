use core::ops::Range;
use core::sync::atomic::{AtomicBool, Ordering};

use microhx_boot::splash::{self, Geometry, Mode, Rgb, Surface};
use microhx_boot::{Framebuffer, pixel};

const BYTES_PER_PIXEL: usize = 4;
const NOTHING_CHANGED: Range<usize> = 0..0;

static QUIET: AtomicBool = AtomicBool::new(false);

pub fn quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

pub struct Screen {
    base: usize,
    width: usize,
    height: usize,
    stride: usize,
    format: u32,
    changed: Range<usize>,
}

impl Surface for Screen {
    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn get(&self, x: usize, y: usize) -> Rgb {
        match x < self.width && y < self.height {
            true => Rgb::decode(unsafe { (self.at(x, y) as *const u32).read_volatile() }, self.format),
            false => splash::BLACK,
        }
    }

    fn put(&mut self, x: usize, y: usize, c: Rgb) {
        if x < self.width && y < self.height {
            unsafe { (self.at(x, y) as *mut u32).write_volatile(c.encode(self.format)) };
            self.changed = match self.changed.is_empty() {
                true => y..y + 1,
                false => self.changed.start.min(y)..self.changed.end.max(y + 1),
            };
        }
    }
}

impl Screen {
    fn at(&self, x: usize, y: usize) -> usize {
        self.base + y * self.stride + x * BYTES_PER_PIXEL
    }

    pub fn flush(&mut self) {
        #[cfg(target_arch = "aarch64")]
        if !self.changed.is_empty() {
            let bytes = self.changed.len() * self.stride;
            crate::handoff::write_back(self.at(0, self.changed.start) as u64, bytes);
        }
        self.changed = NOTHING_CHANGED;
    }
}

pub struct Splash {
    screen: Screen,
    geometry: Geometry,
}

pub fn screen_of(fb: &Framebuffer) -> Option<Screen> {
    let (width, height, stride) = (fb.width as usize, fb.height as usize, fb.stride as usize);
    let known = matches!(fb.format, pixel::RGBX8888 | pixel::BGRX8888);
    let fits = stride >= width.checked_mul(BYTES_PER_PIXEL)?
        && stride.checked_mul(height).is_some_and(|n| n as u64 <= fb.size);
    (known && fits && fb.base != 0).then_some(Screen {
        base: fb.base as usize,
        width,
        height,
        stride,
        format: fb.format,
        changed: NOTHING_CHANGED,
    })
}

impl Splash {
    pub fn begin(fb: &Framebuffer, cmdline: &str) -> Option<Self> {
        let mode = Mode::from_cmdline(cmdline);
        if !mode.shows_logo() {
            return None;
        }
        let mut screen = screen_of(fb)?;
        let geometry = Geometry::new(screen.width, screen.height)?;
        if mode == Mode::Logo {
            QUIET.store(true, Ordering::Relaxed);
            for y in 0..screen.height {
                (0..screen.width).for_each(|x| screen.put(x, y, splash::BLACK));
            }
        }
        splash::draw(&mut screen, &geometry, 0);
        screen.flush();
        Some(Self { screen, geometry })
    }

    pub fn advance(&mut self, permille: u16) {
        splash::draw_bar(&mut self.screen, &self.geometry, permille);
        self.screen.flush();
    }

    pub fn end() {
        QUIET.store(false, Ordering::Relaxed);
    }
}
