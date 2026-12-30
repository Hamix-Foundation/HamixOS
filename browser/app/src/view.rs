use hxdraw::{Color, ImageMut, Rect};
use nook_browser_core::{Found, Offers};
use nook_ui::Style;
use nook_ui::fonts::{Fonts, Text};

use crate::tabs::Tab;

pub const BAR_WIDTH: u32 = 12;
const THUMB_INSET: u32 = 3;
const HINT_PADDING: u32 = 6;
const OFFER_HEIGHT: u32 = 30;
const OFFER_PADDING: u32 = 4;
const OFFER_INSET: u32 = 10;
const FOUND: Color = Color(0x6666_551e);
const CHOSEN: Color = Color(0x9999_5213);

pub fn draw_scrollbar(target: &mut ImageMut, tab: &Tab, view: Rect, style: &Style, active: bool) {
    let track = Rect::new(view.right() as i32 - BAR_WIDTH as i32, view.y, BAR_WIDTH, view.height);
    let Some(thumb) = tab.handle(view) else {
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

pub fn draw_found(target: &mut ImageMut, found: &Found, tab: &Tab, view: Rect) {
    for (index, place) in found.places.iter().enumerate() {
        let place = tab.scale().rect(place.offset(0, -tab.top)).offset(view.x, view.y);
        let color = if index == found.chosen { CHOSEN } else { FOUND };
        target.fill(place.intersect(&view), color);
    }
}

pub fn offers_area(offers: &Offers, view: Rect, field: Rect) -> Rect {
    let height = offers.rows.len() as u32 * OFFER_HEIGHT + 2 * OFFER_PADDING;
    Rect::new(field.x, view.y + 2, field.width, height).intersect(&view)
}

pub fn offer_at(offers: &Offers, area: Rect, (x, y): (i32, i32)) -> Option<usize> {
    let row = (y - area.y - OFFER_PADDING as i32).div_euclid(OFFER_HEIGHT as i32);
    let is_row = area.contains(x, y) && (0..offers.rows.len() as i32).contains(&row);
    is_row.then_some(row as usize)
}

pub fn draw_offers(
    target: &mut ImageMut,
    fonts: &Fonts,
    style: &Style,
    offers: &Offers,
    area: Rect,
    background: Color,
) {
    target.fill(area, background);
    target.outline(area, 1, style.color.fade(80));
    for (index, offer) in offers.rows.iter().enumerate() {
        let top = area.y + (OFFER_PADDING + index as u32 * OFFER_HEIGHT) as i32;
        let row = Rect::new(area.x + 4, top, area.width.saturating_sub(8), OFFER_HEIGHT);
        if offers.chosen == Some(index) {
            target.fill(row, style.color.fade(40));
        }
        let room = row.width.saturating_sub(3 * OFFER_INSET);
        let title = Text::of(fonts, style, &offer.title);
        let shown = title.fitted(room * 3 / 5);
        let y = top + (OFFER_HEIGHT.saturating_sub(title.line_height()) / 2) as i32;
        let left = row.x + OFFER_INSET as i32;
        title.draw(target, left, y, &shown, style.color);
        let taken = title.width_of(&shown) + OFFER_INSET;
        let url = Text::of(fonts, style, &offer.url);
        let shown = url.fitted(room.saturating_sub(taken));
        url.draw(target, left + taken as i32, y, &shown, style.color.fade(150));
    }
}
