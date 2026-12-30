use hxdraw::{Color, Image, ImageMut, Radii, Rect, Shape};

const OPAQUE: u32 = 0xff00_0000;
const WHITE: Color = Color(0xffff_ffff);
const BLACK: Color = Color(OPAQUE);
const DEPTH: u32 = 150;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub size: (u32, u32),
    pub margin: u32,
    pub radius: u32,
}

struct Corner {
    area: Rect,
    cover: Vec<u8>,
    under: Vec<u32>,
}

pub struct Edge {
    frame: Frame,
    corners: Vec<Corner>,
}

impl Frame {
    pub const fn outer(&self) -> (u32, u32) {
        (self.size.0 + 2 * self.margin, self.size.1 + 2 * self.margin)
    }

    fn inner(&self) -> Rect {
        let margin = self.margin as i32;
        Rect::new(margin, margin, self.size.0, self.size.1)
    }

    fn corner_places(&self) -> [Rect; 4] {
        let (radius, inner) = (self.radius, self.inner());
        let right = inner.right() as i32 - radius as i32;
        let bottom = inner.bottom() as i32 - radius as i32;
        [(inner.x, inner.y), (right, inner.y), (inner.x, bottom), (right, bottom)]
            .map(|(x, y)| Rect::new(x, y, radius, radius))
    }
}

fn channel(over: u32, under: u32, cover: u32, shift: u32) -> u32 {
    let (over, under) = (over >> shift & 0xff, under >> shift & 0xff);
    ((over * cover + under * (255 - cover) + 127) / 255) << shift
}

fn mixed(over: u32, under: u32, cover: u8) -> u32 {
    match cover {
        0 => under,
        255 => over,
        cover => [0, 8, 16, 24]
            .into_iter()
            .map(|shift| channel(over, under, cover.into(), shift))
            .sum(),
    }
}

impl Edge {
    pub fn paint(frame: Frame, target: &mut ImageMut) -> Self {
        let (outer, inner) = (frame.outer(), frame.inner());
        if frame.margin > 0 {
            let radii = Radii::all(frame.radius);
            let fall = (frame.margin / 5) as i32;
            let shape = Shape::new(inner.offset(0, fall), radii);
            target.fill(Rect::sized(outer.0, outer.1), BLACK);
            target.soft_shadow(
                shape,
                frame.margin - fall as u32,
                WHITE,
                Shape::new(Rect::sized(0, 0), radii),
            );
            for y in 0..outer.1 {
                for pixel in target.row_mut(y) {
                    *pixel = ((*pixel & 0xff) * DEPTH / 255) << 24;
                }
            }
        }
        let shape = Shape::new(inner, Radii::all(frame.radius));
        let corners = frame
            .corner_places()
            .into_iter()
            .filter(|_| frame.radius > 0)
            .map(|area| {
                let mut cover = vec![0; (area.width * area.height) as usize];
                let mut under = Vec::with_capacity(cover.len());
                for (row, line) in cover.chunks_mut(area.width as usize).enumerate() {
                    let y = area.y + row as i32;
                    shape.covers(y, area.x, line);
                    let from = area.x as usize;
                    under.extend_from_slice(&target.row_mut(y as u32)[from..from + area.width as usize]);
                }
                Corner { area, cover, under }
            });
        Self {
            corners: corners.collect(),
            frame,
        }
    }

    pub fn put(&self, target: &mut ImageMut, content: &Image, part: Rect) {
        let margin = self.frame.margin as i32;
        let part = part.intersect(&content.bounds());
        for row in 0..part.height {
            let y = part.y as u32 + row;
            let source = content.row(y, part.x as u32, part.width as usize);
            let from = (part.x + margin) as usize;
            let line = &mut target.row_mut(y + self.frame.margin)[from..from + source.len()];
            line.iter_mut()
                .zip(source)
                .for_each(|(out, pixel)| *out = pixel | OPAQUE);
        }
        let placed = part.offset(margin, margin);
        for corner in &self.corners {
            let area = corner.area;
            let shared = area.intersect(&placed);
            for y in shared.y..shared.bottom() as i32 {
                let line = target.row_mut(y as u32);
                for x in shared.x..shared.right() as i32 {
                    let at = ((y - area.y) as u32 * area.width) as usize + (x - area.x) as usize;
                    let pixel = &mut line[x as usize];
                    *pixel = mixed(*pixel, corner.under[at], corner.cover[at]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Edge, Frame};
    use hxdraw::{Image, ImageMut, Rect};

    const FRAME: Frame = Frame {
        size: (60, 40),
        margin: 20,
        radius: 8,
    };
    const RED: u32 = 0x00ff_0000;

    #[test]
    fn a_window_has_a_shadow_and_round_corners() {
        let (width, height) = FRAME.outer();
        let mut pixels = vec![0; (width * height) as usize];
        let mut target = ImageMut::new(&mut pixels, width, height, width as usize).unwrap();
        let edge = Edge::paint(FRAME, &mut target);
        let content = vec![RED; 60 * 40];
        let content = Image::new(&content, 60, 40, 60).unwrap();
        edge.put(&mut target, &content, Rect::sized(60, 40));
        let once = target.row_mut(20).to_vec();
        edge.put(&mut target, &content, Rect::sized(9, 9));
        assert_eq!(target.row_mut(20).to_vec(), once);
        let at = |x: u32, y: u32| pixels[(y * width + x) as usize];
        assert_eq!(at(50, 40), 0xffff_0000);
        assert_eq!(at(0, 0) >> 24, 0);
        assert!(at(50, 65) >> 24 > 10);
        assert_eq!(at(50, 65) & 0x00ff_ffff, 0);
        assert_eq!(at(20, 20) & 0x00ff_ffff, 0);
        assert!((1..0xff).contains(&(at(22, 22) >> 24)) || at(22, 22) == 0xffff_0000);
    }
}
