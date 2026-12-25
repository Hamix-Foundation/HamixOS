use hxdraw::{ImageMut, Rect};

const THICKNESS: u32 = 3;
const INVERTED: u32 = 0x00ff_ffff;

pub fn strips(frame: Rect) -> [Rect; 4] {
    let thick = THICKNESS.min(frame.width).min(frame.height);
    let side = frame.height.saturating_sub(2 * thick);
    let below = frame.y + frame.height as i32 - thick as i32;
    let right = frame.x + frame.width as i32 - thick as i32;
    [
        Rect::new(frame.x, frame.y, frame.width, thick),
        Rect::new(frame.x, below, frame.width, thick),
        Rect::new(frame.x, frame.y + thick as i32, thick, side),
        Rect::new(right, frame.y + thick as i32, thick, side),
    ]
}

pub fn draw(target: &mut ImageMut, frame: Rect, area: Rect) {
    for strip in strips(frame) {
        let visible = strip.intersect(&area);
        if visible.is_empty() {
            continue;
        }
        for y in visible.y..visible.y + visible.height as i32 {
            let row = target.row_mut(y as u32);
            let first = visible.x + (visible.x + y).rem_euclid(2);
            for x in (first..visible.x + visible.width as i32).step_by(2) {
                row[x as usize] ^= INVERTED;
            }
        }
    }
}
