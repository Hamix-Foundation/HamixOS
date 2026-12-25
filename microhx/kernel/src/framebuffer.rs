use microhx_boot::{Framebuffer, font, panic_screen as layout, pixel};

use crate::sync::Global;

const BYTES_PER_PIXEL: usize = 4;

#[derive(Clone, Copy)]
pub struct Screen {
    va: usize,
    width: usize,
    height: usize,
    stride: usize,
    format: u32,
}

static SCREEN: Global<Option<Screen>> = Global::new(None);

fn usable(fb: &Framebuffer) -> Option<Screen> {
    let (width, height, stride) = (fb.width as usize, fb.height as usize, fb.stride as usize);
    let format_known = matches!(fb.format, pixel::RGBX8888 | pixel::BGRX8888);
    let needed = stride.checked_mul(height)?;
    let fits = width > 0 && height > 0 && stride >= width.checked_mul(BYTES_PER_PIXEL)?;
    (format_known && fits && fb.size as usize >= needed).then_some(Screen {
        va: 0,
        width,
        height,
        stride,
        format: fb.format,
    })
}

pub fn init(fb: Option<Framebuffer>) {
    if !crate::config::PANIC_SCREEN {
        return;
    }
    let Some(fb) = fb else {
        return;
    };
    match usable(&fb) {
        Some(mut s) => {
            s.va = crate::mem::kspace::map_shared_device(fb.base as usize, s.stride * s.height);
            *SCREEN.get() = Some(s);
        }
        None => crate::kwarn!(
            "framebuffer {}x{} format {} not usable by the kernel",
            fb.width,
            fb.height,
            fb.format
        ),
    }
}

pub fn screen() -> Option<Screen> {
    *SCREEN.get()
}

impl Screen {
    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn encode(&self, c: layout::Colour) -> u32 {
        encode(self.format, c)
    }

    pub fn put(&self, x: usize, y: usize, value: u32) {
        if x < self.width && y < self.height {
            let offset = y * self.stride + x * BYTES_PER_PIXEL;
            unsafe { ((self.va + offset) as *mut u32).write_volatile(value) };
        }
    }

    pub fn format(&self) -> u32 {
        self.format
    }

    pub fn get(&self, x: usize, y: usize) -> u32 {
        match x < self.width && y < self.height {
            true => unsafe { ((self.va + y * self.stride + x * BYTES_PER_PIXEL) as *const u32).read_volatile() },
            false => 0,
        }
    }

    pub fn fill(&self, value: u32) {
        for y in 0..self.height {
            (0..self.width).for_each(|x| self.put(x, y, value));
        }
    }
}

pub struct Grid {
    screen: Screen,
    pub geometry: layout::Geometry,
    background: u32,
}

impl Grid {
    pub fn new(screen: Screen, background: layout::Colour) -> Self {
        Grid {
            screen,
            geometry: layout::Geometry::new(screen.width, screen.height),
            background: encode(screen.format, background),
        }
    }

    pub fn colour(&self, c: layout::Colour) -> u32 {
        encode(self.screen.format, c)
    }

    fn put(&self, x: usize, y: usize, value: u32) {
        self.screen.put(x, y, value);
    }

    pub fn clear(&self) {
        self.screen.fill(self.background);
    }

    pub fn cell(&self, column: usize, row: usize, c: u8, colour: u32) {
        let g = &self.geometry;
        if column >= g.columns || row >= g.rows {
            return;
        }
        let glyph = font::glyph(c);
        let (left, top) = g.origin(column, row);
        for y in 0..g.cell_height() {
            for x in 0..g.cell_width() {
                let on = font::lit(glyph, y / g.scale_y, x / g.scale);
                self.put(left + x, top + y, if on { colour } else { self.background });
            }
        }
    }

    pub fn left(&self, row: usize, column: usize, text: &[u8], colour: layout::Colour) {
        let colour = self.colour(colour);
        for (i, &c) in text.iter().enumerate() {
            self.cell(column + i, row, c, colour);
        }
    }

    pub fn centred(&self, row: usize, text: &[u8], colour: layout::Colour) {
        let len = text.len().min(self.geometry.columns);
        self.left(row, self.geometry.centred_column(len), &text[..len], colour);
    }
}

fn encode(format: u32, c: layout::Colour) -> u32 {
    let (r, g, b) = (c.0 as u32, c.1 as u32, c.2 as u32);
    match format {
        pixel::BGRX8888 => b | g << 8 | r << 16,
        _ => r | g << 8 | b << 16,
    }
}
