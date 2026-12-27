use hxdraw::{Color, ImageMut, Rect};
use nook_ui::Style;
use nook_ui::fonts::Text;

use crate::tabs::Tab;

pub const BAR_WIDTH: u32 = 12;
const THUMB_INSET: u32 = 3;
pub const THUMB_LEAST: u32 = 28;
const HINT_PADDING: u32 = 6;

pub fn draw_scrollbar(target: &mut ImageMut, tab: &Tab, view: Rect, style: &Style, active: bool) {
    let track = Rect::new(view.right() as i32 - BAR_WIDTH as i32, view.y, BAR_WIDTH, view.height);
    let Some(thumb) = tab.thumb(view, BAR_WIDTH, THUMB_LEAST) else {
        return;
    };
    target.fill(track, style.color.fade(20));
    let inner = Rect::new(
        thumb.x + THUMB_INSET as i32,
        thumb.y + THUMB_INSET as i32,
        thumb.width - 2 * THUMB_INSET,
        thumb.height.saturating_sub(2 * THUMB_INSET),
    );
    target.fill(inner, style.color.fade(if active { 170 } else { 100 }));
}

pub fn draw_hint(target: &mut ImageMut, text: &Text, view: Rect, background: Color, color: Color) {
    let line = text.fitted(view.width * 2 / 3);
    let height = text.line_height() + HINT_PADDING;
    let width = text.width_of(&line) + 2 * HINT_PADDING;
    let area = Rect::new(view.x, view.bottom() as i32 - height as i32, width, height);
    target.fill(area, background);
    target.outline(area, 1, color.fade(80));
    text.draw(
        target,
        area.x + HINT_PADDING as i32,
        area.y + HINT_PADDING as i32 / 2,
        &line,
        color,
    );
}
