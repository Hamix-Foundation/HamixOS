use alloc::vec::Vec;

use crate::{Color, Rect, row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeError {
    TooSmall,
    Overflow,
}

fn checked_len(width: u32, height: u32, stride: usize) -> Result<usize, SizeError> {
    if stride < width as usize {
        return Err(SizeError::TooSmall);
    }
    match height {
        0 => Ok(0),
        h => stride
            .checked_mul(h as usize - 1)
            .and_then(|n| n.checked_add(width as usize))
            .ok_or(SizeError::Overflow),
    }
}

#[derive(Clone, Copy)]
pub struct Image<'a> {
    pixels: &'a [u32],
    width: u32,
    height: u32,
    stride: usize,
}

pub struct ImageMut<'a> {
    pixels: &'a mut [u32],
    width: u32,
    height: u32,
    stride: usize,
    first: u32,
    clip: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Vertical,
    Horizontal,
}

const FULL_COVER: u32 = 256;

fn ramp(position: i64, start: i64, end: i64, blur: i64) -> u32 {
    let outside = match position {
        p if p < start => start - p,
        p if p >= end => p - end + 1,
        _ => return FULL_COVER,
    };
    if blur == 0 || outside > blur {
        return 0;
    }
    let linear = ((2 * (blur - outside) + 1) * i64::from(FULL_COVER) / (2 * blur + 1)) as u32;
    linear * linear * (3 * FULL_COVER - 2 * linear) / (FULL_COVER * FULL_COVER)
}

impl<'a> Image<'a> {
    pub fn new(pixels: &'a [u32], width: u32, height: u32, stride: usize) -> Result<Self, SizeError> {
        match checked_len(width, height, stride)? <= pixels.len() {
            true => Ok(Self {
                pixels,
                width,
                height,
                stride,
            }),
            false => Err(SizeError::TooSmall),
        }
    }

    pub const fn bounds(&self) -> Rect {
        Rect::sized(self.width, self.height)
    }

    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn row(&self, y: u32, x: u32, len: usize) -> &'a [u32] {
        let start = y as usize * self.stride + x as usize;
        &self.pixels[start..start + len]
    }

    pub fn at(&self, x: u32, y: u32) -> Option<Color> {
        (x < self.width && y < self.height).then(|| Color(self.pixels[y as usize * self.stride + x as usize]))
    }
}

impl<'a> ImageMut<'a> {
    pub fn new(pixels: &'a mut [u32], width: u32, height: u32, stride: usize) -> Result<Self, SizeError> {
        match checked_len(width, height, stride)? <= pixels.len() {
            true => Ok(Self {
                pixels,
                width,
                height,
                stride,
                first: 0,
                clip: Rect::sized(width, height),
            }),
            false => Err(SizeError::TooSmall),
        }
    }

    pub const fn bounds(&self) -> Rect {
        Rect::new(0, self.first as i32, self.width, self.height)
    }

    pub const fn clip(&self) -> Rect {
        self.clip
    }

    pub fn set_clip(&mut self, area: Rect) -> Rect {
        let clip = area.intersect(&self.bounds());
        core::mem::replace(&mut self.clip, clip)
    }

    pub fn bands(&mut self, count: u32) -> Vec<(i32, ImageMut<'_>)> {
        let clip = self.clip;
        let height = clip.height.div_ceil(count.max(1)).max(1);
        let from = (clip.y as usize - self.first as usize) * self.stride;
        let end = (from + clip.height as usize * self.stride).min(self.pixels.len());
        let rows = self.pixels[from.min(end)..end].chunks_mut(height as usize * self.stride);
        rows.zip((clip.y..).step_by(height as usize))
            .map(|(pixels, top)| {
                let height = height.min((clip.y + clip.height as i32 - top) as u32);
                let band = ImageMut {
                    pixels,
                    width: self.width,
                    height,
                    stride: self.stride,
                    first: 0,
                    clip: Rect::new(clip.x, 0, clip.width, height),
                };
                (top, band)
            })
            .collect()
    }

    pub fn strips(&mut self, rows: u32) -> Vec<ImageMut<'_>> {
        let clip = self.clip;
        let rows = rows.max(1);
        let from = (clip.y as usize - self.first as usize) * self.stride;
        let end = (from + clip.height as usize * self.stride).min(self.pixels.len());
        let pieces = self.pixels[from.min(end)..end].chunks_mut(rows as usize * self.stride);
        let bottom = clip.y as u32 + clip.height;
        pieces
            .zip((clip.y as u32..bottom).step_by(rows as usize))
            .map(|(pixels, first)| {
                let height = rows.min(bottom - first);
                ImageMut {
                    pixels,
                    width: self.width,
                    height,
                    stride: self.stride,
                    first,
                    clip: Rect::new(clip.x, first as i32, clip.width, height),
                }
            })
            .collect()
    }

    pub fn as_image(&self) -> Image<'_> {
        Image {
            pixels: self.pixels,
            width: self.width,
            height: self.height,
            stride: self.stride,
        }
    }

    pub fn row_mut(&mut self, y: u32) -> &mut [u32] {
        let width = self.width as usize;
        self.span(0, y, width)
    }

    pub(crate) fn span(&mut self, x: u32, y: u32, len: usize) -> &mut [u32] {
        let start = (y - self.first) as usize * self.stride + x as usize;
        &mut self.pixels[start..start + len]
    }

    pub fn repeat_row(&mut self, from: u32, to: u32, x: usize, width: usize) {
        let start = |line: u32| (line - self.first) as usize * self.stride + x;
        let (source, target) = (start(from), start(to));
        let rows = self.first..self.first + self.height;
        if rows.contains(&from) && rows.contains(&to) && x + width <= self.width as usize {
            self.pixels.copy_within(source..source + width, target);
        }
    }

    pub fn set(&mut self, x: i32, y: i32, color: Color) {
        if self.clip.contains(x, y) {
            let target = &mut self.span(x as u32, y as u32, 1)[0];
            *target = color.over(Color(*target)).0;
        }
    }

    pub fn fill(&mut self, area: Rect, color: Color) {
        let clip = area.intersect(&self.clip);
        if clip.is_empty() || color.alpha() == 0 {
            return;
        }
        for y in clip.y..clip.y + clip.height as i32 {
            let row = self.span(clip.x as u32, y as u32, clip.width as usize);
            row::tint(row, color);
        }
    }

    pub fn outline(&mut self, area: Rect, thickness: u32, color: Color) {
        let t = thickness.min(area.width / 2 + 1).min(area.height / 2 + 1);
        let (x, y, w, h) = (area.x, area.y, area.width, area.height);
        self.fill(Rect::new(x, y, w, t), color);
        self.fill(Rect::new(x, y + (h - t) as i32, w, t), color);
        self.fill(Rect::new(x, y + t as i32, t, h.saturating_sub(2 * t)), color);
        self.fill(
            Rect::new(x + (w - t) as i32, y + t as i32, t, h.saturating_sub(2 * t)),
            color,
        );
    }

    pub fn copy(&mut self, source: &Image, from: Rect, x: i32, y: i32) {
        self.draw(source, from, x, y, false);
    }

    pub fn blend(&mut self, source: &Image, from: Rect, x: i32, y: i32) {
        self.draw(source, from, x, y, true);
    }

    fn draw(&mut self, source: &Image, from: Rect, x: i32, y: i32, blend: bool) {
        let from = from.intersect(&source.bounds());
        let target = Rect::new(x, y, from.width, from.height).intersect(&self.clip);
        if target.is_empty() {
            return;
        }
        let (sx, sy) = (from.x + (target.x - x), from.y + (target.y - y));
        for row in 0..target.height {
            let src = source.row(sy as u32 + row, sx as u32, target.width as usize);
            let dst = self.span(target.x as u32, target.y as u32 + row, target.width as usize);
            match blend {
                false => dst.copy_from_slice(src),
                true => row::blend(dst, src),
            }
        }
    }

    pub fn gradient(&mut self, area: Rect, from: Color, to: Color, axis: Axis) {
        self.shade(area, axis, |weight| from.mix(to, weight));
    }

    pub fn shade(&mut self, area: Rect, axis: Axis, color_at: impl Fn(u32) -> Color) {
        let clip = area.intersect(&self.clip);
        if clip.is_empty() {
            return;
        }
        let span = match axis {
            Axis::Vertical => area.height,
            Axis::Horizontal => area.width,
        };
        let at = |offset: i64| color_at((offset * i64::from(FULL_COVER) / i64::from(span.max(2) - 1)) as u32);
        for y in clip.y..clip.y + clip.height as i32 {
            let row = self.span(clip.x as u32, y as u32, clip.width as usize);
            match axis {
                Axis::Vertical => {
                    let color = at(i64::from(y) - i64::from(area.y));
                    row.iter_mut().for_each(|p| *p = color.over(Color(*p)).0);
                }
                Axis::Horizontal => row.iter_mut().enumerate().for_each(|(i, p)| {
                    let color = at(i64::from(clip.x) + i as i64 - i64::from(area.x));
                    *p = color.over(Color(*p)).0;
                }),
            }
        }
    }

    pub fn shadow(&mut self, area: Rect, blur: u32, color: Color) {
        self.shadow_around(area, blur, color, Rect::new(area.x, area.y, 0, 0));
    }

    pub fn shadow_around(&mut self, area: Rect, blur: u32, color: Color, hole: Rect) {
        let spread = i32::try_from(blur).unwrap_or(i32::MAX);
        let reach = Rect::new(
            area.x.saturating_sub(spread),
            area.y.saturating_sub(spread),
            area.width.saturating_add(2 * blur),
            area.height.saturating_add(2 * blur),
        );
        let clip = reach.intersect(&self.clip);
        let blur = i64::from(blur);
        let (left, right) = (i64::from(area.x), area.right());
        let (top, bottom) = (i64::from(area.y), area.bottom());
        let (clip_left, clip_right) = (i64::from(clip.x), clip.right());
        for y in clip.y..clip.y + clip.height as i32 {
            let vertical = ramp(i64::from(y), top, bottom, blur);
            if vertical == 0 {
                continue;
            }
            let covered = i64::from(y) >= i64::from(hole.y) && i64::from(y) < hole.bottom();
            let spans = match covered {
                true => [
                    (clip_left, i64::from(hole.x).clamp(clip_left, clip_right)),
                    (hole.right().clamp(clip_left, clip_right), clip_right),
                ],
                false => [(clip_left, clip_right), (clip_right, clip_right)],
            };
            for (from, to) in spans.into_iter().filter(|(a, b)| a < b) {
                let row = self.span(from as u32, y as u32, (to - from) as usize);
                for (i, p) in row.iter_mut().enumerate() {
                    let horizontal = ramp(from + i as i64, left, right, blur);
                    let cover = vertical * horizontal / FULL_COVER;
                    if cover != 0 {
                        *p = color.fade(cover * 255 / FULL_COVER).over(Color(*p)).0;
                    }
                }
            }
        }
    }

    pub fn map(&mut self, area: Rect, f: impl Fn(Color) -> Color) {
        let clip = area.intersect(&self.clip);
        for y in clip.y..clip.y + clip.height as i32 {
            self.span(clip.x as u32, y as u32, clip.width as usize)
                .iter_mut()
                .for_each(|p| *p = f(Color(*p)).0);
        }
    }
}
