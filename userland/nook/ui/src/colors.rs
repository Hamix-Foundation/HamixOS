use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::{Color, ImageMut, Radii, Rect, Shape};
use hxkeymap::Key;

use crate::ui::{NodeId, Response, Role, Spec, Ui};
use crate::value;

const HUES: u32 = 360;
const SECTOR: u32 = 60;
const FULL: u32 = 255;
const KEY_STEP: u32 = 8;
const MARKER: u32 = 13;
const MARKER_LINE: u32 = 2;
const HUE_MARKER: u32 = 5;
const SWATCH_SIDE: u32 = 36;
const MIDDLE_LUMINANCE: u32 = 128;
const MIX_STEPS: u32 = 16;
pub const SWATCHES: [Color; 16] = [
    Color::rgb(0x16, 0x17, 0x1a),
    Color::rgb(0x1e, 0x1e, 0x2e),
    Color::rgb(0x28, 0x2c, 0x34),
    Color::rgb(0x2b, 0x21, 0x1b),
    Color::rgb(0x00, 0x2b, 0x36),
    Color::rgb(0x1f, 0x2d, 0x24),
    Color::rgb(0x53, 0x56, 0x5c),
    Color::rgb(0x8e, 0x95, 0xa0),
    Color::rgb(0xb0, 0x48, 0x3a),
    Color::rgb(0xe0, 0xa0, 0x40),
    Color::rgb(0x5c, 0xc0, 0x8a),
    Color::rgb(0x4f, 0xb8, 0xb0),
    Color::rgb(0x5b, 0x9a, 0xf0),
    Color::rgb(0xa4, 0x7f, 0xe0),
    Color::rgb(0xfd, 0xf6, 0xe3),
    Color::rgb(0xff, 0xff, 0xff),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hsv {
    pub hue: u32,
    pub saturation: u32,
    pub value: u32,
}

const fn channels(color: Color) -> [u32; 3] {
    [color.0 >> 16 & 0xff, color.0 >> 8 & 0xff, color.0 & 0xff]
}

pub fn hex_of(color: Color) -> String {
    format!("{:06x}", color.0 & 0xff_ffff)
}

pub fn luminance(color: Color) -> u32 {
    let [r, g, b] = channels(color);
    (r * 54 + g * 183 + b * 19) >> 8
}

pub fn readable(color: Color, ground: Color, contrast: u32) -> Color {
    let below = luminance(ground);
    let goal = match below < MIDDLE_LUMINANCE {
        true => Color::WHITE,
        false => Color::BLACK,
    };
    (0..=MIX_STEPS)
        .map(|step| color.mix(goal, step * 256 / MIX_STEPS))
        .find(|mixed| luminance(*mixed).abs_diff(below) >= contrast)
        .unwrap_or(goal)
}

impl Hsv {
    pub fn of(color: Color) -> Self {
        let [r, g, b] = channels(color);
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let spread = most - least;
        if spread == 0 {
            return Self {
                value: most,
                ..Self::default()
            };
        }
        let (start, ahead, behind) = match most {
            m if m == r => (HUES, g, b),
            m if m == g => (2 * SECTOR, b, r),
            _ => (4 * SECTOR, r, g),
        };
        let turn = |part: u32| (part * SECTOR + spread / 2) / spread;
        let hue = match ahead >= behind {
            true => start + turn(ahead - behind),
            false => start - turn(behind - ahead),
        };
        Self {
            hue: hue % HUES,
            saturation: (spread * FULL + most / 2) / most,
            value: most,
        }
    }

    pub fn color(self) -> Color {
        let (saturation, value) = (self.saturation.min(FULL), self.value.min(FULL));
        let hue = self.hue % HUES;
        let into = hue % SECTOR;
        let level = |loss: u32| {
            let whole = SECTOR * FULL;
            ((value * (whole - loss) + whole / 2) / whole) as u8
        };
        let (high, low) = (level(0), level(saturation * SECTOR));
        let (falling, rising) = (level(saturation * into), level(saturation * (SECTOR - into)));
        let (r, g, b) = match hue / SECTOR {
            0 => (high, rising, low),
            1 => (falling, high, low),
            2 => (low, high, rising),
            3 => (low, falling, high),
            4 => (rising, low, high),
            _ => (high, low, falling),
        };
        Color::rgb(r, g, b)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tint {
    Field(Hsv),
    Hues,
    Swatch(Color),
}

pub(crate) struct Picker {
    field: NodeId,
    hues: NodeId,
    sample: NodeId,
    entry: NodeId,
    color: Color,
}

fn ring(target: &mut ImageMut, area: Rect) {
    let around = Rect::new(area.x - 1, area.y - 1, area.width + 2, area.height + 2);
    let within = Rect::new(
        area.x + MARKER_LINE as i32,
        area.y + MARKER_LINE as i32,
        area.width.saturating_sub(2 * MARKER_LINE),
        area.height.saturating_sub(2 * MARKER_LINE),
    );
    let shape = |rect: Rect| Shape::new(rect, Radii::all(rect.width.min(rect.height) / 2));
    let shade = Color::BLACK.fade(110);
    target.fill_shape(shape(around), Some(shape(within)), |_, _| shade);
    target.fill_shape(shape(area), Some(shape(within)), |_, _| Color::WHITE);
}

fn marker_place(part: u32, whole: u32, length: u32, marker: u32) -> i32 {
    let middle = (part * length.saturating_sub(1) / whole) as i32;
    let most = length.saturating_sub(marker + 1).max(1) as i32;
    (middle - (marker / 2) as i32).clamp(1, most)
}

fn share(offset: i32, length: u32) -> u32 {
    let last = length.max(2) - 1;
    (offset.clamp(0, last as i32) as u32 * FULL + last / 2) / last
}

pub(crate) fn paint_tint(target: &mut ImageMut, tint: Tint, area: Rect, radii: Radii, level: u32) {
    let shape = Shape::new(area, radii.fit(area));
    match tint {
        Tint::Swatch(color) => target.fill_shape(shape, None, |_, _| color),
        Tint::Hues => {
            let last = area.width.max(2) - 1;
            let hue_at = |x: i32| (x - area.x).clamp(0, last as i32) as u32 * (HUES - 1) / last;
            target.fill_shape(shape, None, |x, _| {
                let hue = hue_at(x);
                let (saturation, value) = (FULL, FULL);
                Hsv { hue, saturation, value }.color()
            });
            let x = marker_place(level, HUES - 1, area.width, HUE_MARKER);
            ring(target, Rect::new(area.x + x, area.y, HUE_MARKER, area.height));
        }
        Tint::Field(chosen) => {
            target.fill_shape(shape, None, |x, y| {
                let tone = Hsv {
                    hue: chosen.hue,
                    saturation: share(x - area.x, area.width),
                    value: FULL - share(y - area.y, area.height),
                };
                tone.color()
            });
            let x = marker_place(chosen.saturation.min(FULL), FULL, area.width, MARKER);
            let y = marker_place(FULL - chosen.value.min(FULL), FULL, area.height, MARKER);
            ring(target, Rect::new(area.x + x, area.y + y, MARKER, MARKER));
        }
    }
}

impl Ui {
    pub fn add_swatch(&mut self, parent: NodeId, color: Color) -> NodeId {
        self.add(parent, Spec::button("").class("swatch").tint(Tint::Swatch(color)))
    }

    pub fn set_swatch(&mut self, id: NodeId, color: Color) {
        self.set_tint(id, Tint::Swatch(color));
    }

    pub fn add_color_picker(&mut self, parent: NodeId, color: Color) -> NodeId {
        let chosen = Hsv::of(color);
        let id = self.add(parent, Spec::new("colorpicker"));
        let field = self.add(id, Spec::new("colorfield").role(Role::Field).tint(Tint::Field(chosen)));
        let hues = Spec::new("huestrip").role(Role::Slider).level(chosen.hue, HUES - 1);
        let hues = self.add(id, hues.tint(Tint::Hues));
        let row = self.add(id, Spec::new("box").row().class("color-row"));
        let sample = self.add(row, Spec::new("sample").grow(1).tint(Tint::Swatch(color)));
        self.add(row, Spec::label("#").class("muted"));
        let entry = self.add(row, Spec::entry(&hex_of(color)).single_line().width(ENTRY_WIDTH));
        let swatches = self.add(id, Spec::new("box").class("swatches").grid(SWATCH_SIDE));
        for color in SWATCHES {
            self.add_swatch(swatches, color);
        }
        if let Some(node) = self.nodes.get_mut(id) {
            node.picker = Some(Box::new(Picker {
                field,
                hues,
                sample,
                entry,
                color,
            }));
        }
        id
    }

    fn set_tint(&mut self, id: NodeId, tint: Tint) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.spec.tint = Some(tint);
            self.touch(id);
        }
    }

    fn tone(&self, picker: NodeId) -> Option<Hsv> {
        let field = self.nodes.get(picker)?.picker.as_ref()?.field;
        match self.nodes.get(field)?.spec.tint {
            Some(Tint::Field(tone)) => Some(tone),
            _ => None,
        }
    }

    pub fn picked_color(&self, picker: NodeId) -> Option<Color> {
        Some(self.nodes.get(picker)?.picker.as_ref()?.color)
    }

    pub fn set_picked_color(&mut self, picker: NodeId, color: Color) {
        self.show_tone(picker, Hsv::of(color), color, true);
    }

    fn show_tone(&mut self, picker: NodeId, tone: Hsv, color: Color, writes: bool) {
        let Some(parts) = self.nodes.get_mut(picker).and_then(|node| node.picker.as_mut()) else {
            return;
        };
        parts.color = color;
        let (field, hues, sample, entry) = (parts.field, parts.hues, parts.sample, parts.entry);
        self.set_tint(field, Tint::Field(tone));
        self.set_tint(sample, Tint::Swatch(color));
        self.touch(hues);
        self.set_level(hues, tone.hue);
        if writes {
            self.set_text(entry, &hex_of(color));
        }
    }

    pub(crate) fn place_tone(&mut self, field: NodeId, x: i32, y: i32) -> Option<Response> {
        let Some(Tint::Field(tone)) = self.nodes.get(field)?.spec.tint else {
            return None;
        };
        let area = self.nodes[field].frame;
        let placed = Hsv {
            hue: tone.hue,
            saturation: share(x - area.x, area.width),
            value: FULL - share(y - area.y, area.height),
        };
        self.change_tone(field, tone, placed)
    }

    pub(crate) fn nudge_tone(&mut self, field: NodeId, key: Key) -> Option<Response> {
        let Some(Tint::Field(tone)) = self.nodes.get(field)?.spec.tint else {
            return None;
        };
        let mut moved = tone;
        match key {
            Key::Left => moved.saturation = tone.saturation.saturating_sub(KEY_STEP),
            Key::Right => moved.saturation = (tone.saturation + KEY_STEP).min(FULL),
            Key::Up => moved.value = (tone.value + KEY_STEP).min(FULL),
            Key::Down => moved.value = tone.value.saturating_sub(KEY_STEP),
            _ => return Some(Response::Key(key)),
        }
        self.change_tone(field, tone, moved)
    }

    fn change_tone(&mut self, field: NodeId, from: Hsv, to: Hsv) -> Option<Response> {
        if from == to {
            return None;
        }
        self.set_tint(field, Tint::Field(to));
        Some(Response::Changed(field))
    }

    pub(crate) fn follow_color(&mut self, response: Response) -> Response {
        let (Response::Changed(id) | Response::Clicked(id)) = response else {
            return response;
        };
        let mut above = core::iter::successors(Some(id), |&node| self.parent(node));
        let Some(picker) = above.find(|&node| self.nodes[node].picker.is_some()) else {
            return response;
        };
        let (Some(tone), Some(parts)) = (self.tone(picker), &self.nodes[picker].picker) else {
            return response;
        };
        let (hues, entry) = (parts.hues, parts.entry);
        let (tone, color, writes) = match self.nodes[id].spec.tint {
            Some(Tint::Swatch(color)) => (Hsv::of(color), color, true),
            _ if id == hues => {
                let hue = self.level(hues);
                let turned = Hsv { hue, ..tone };
                (turned, turned.color(), true)
            }
            _ if id == entry => match value::hex(self.text(entry).trim().trim_start_matches('#')) {
                Some(color) if color.is_opaque() => (Hsv::of(color), color, false),
                _ => return response,
            },
            _ => (tone, tone.color(), true),
        };
        self.show_tone(picker, tone, color, writes);
        Response::Changed(picker)
    }

    pub fn swatches_of(&self, picker: NodeId) -> Vec<NodeId> {
        let is_swatch = |id: &NodeId| self.contains(picker, *id) && self.has_class(*id, "swatch");
        self.nodes.ids().filter(is_swatch).collect()
    }
}

const ENTRY_WIDTH: u32 = 96;
