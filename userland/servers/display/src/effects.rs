use hxdraw::{Image, ImageMut, Rect};
use hxproto::window::{MOTION_GLIDE, MOTION_NONE, MOTION_UNFOLD, MOTION_ZOOM};

pub const WHOLE: i32 = 1024;
const OPAQUE: i32 = 255;
const FADE_SPEED: i32 = 2;
const RISE: i32 = 22;
const SMALLEST: i32 = 942;

const FINE: u32 = 16;
const ENTER_NS: u64 = 170_000_000;
const LEAVE_NS: u64 = 110_000_000;
const MORPH_NS: u64 = 200_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    None,
    #[default]
    Glide,
    Zoom,
    Unfold,
}

impl Style {
    pub const fn from_number(number: u8) -> Option<Self> {
        Some(match number {
            MOTION_NONE => Self::None,
            MOTION_GLIDE => Self::Glide,
            MOTION_ZOOM => Self::Zoom,
            MOTION_UNFOLD => Self::Unfold,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Enter,
    Leave,
    Morph(Rect),
}

impl Change {
    const fn span(self) -> u64 {
        match self {
            Self::Enter => ENTER_NS,
            Self::Leave => LEAVE_NS,
            Self::Morph(_) => MORPH_NS,
        }
    }
}

pub fn progress(started: u64, span: u64, now: u64) -> i32 {
    let left = i64::from(WHOLE) - (now.saturating_sub(started).min(span) * WHOLE as u64 / span.max(1)) as i64;
    let whole = i64::from(WHOLE);
    (whole - left * left / whole * left / whole) as i32
}

pub fn eased(from: i32, to: i32, started: u64, span: u64, now: u64) -> i32 {
    let passed = now.saturating_sub(started).min(span);
    let left = (((span - passed) << FINE) / span.max(1)) as i64;
    let cubed = (((left * left) >> FINE) * left) >> FINE;
    to - ((i64::from(to - from) * cubed) >> FINE) as i32
}

pub fn between(from: i32, to: i32, progress: i32) -> i32 {
    from + (i64::from(to - from) * i64::from(progress) / i64::from(WHOLE)) as i32
}

pub fn blend_rects(from: Rect, to: Rect, progress: i32) -> Rect {
    Rect::new(
        between(from.x, to.x, progress),
        between(from.y, to.y, progress),
        between(from.width as i32, to.width as i32, progress).max(1) as u32,
        between(from.height as i32, to.height as i32, progress).max(1) as u32,
    )
}

#[derive(Clone, Copy, Debug)]
pub struct Effect {
    pub change: Change,
    pub style: Style,
    pub is_from_below: bool,
    pub started: u64,
}

impl Effect {
    pub fn is_over(&self, now: u64) -> bool {
        now.saturating_sub(self.started) >= self.change.span()
    }

    pub fn bounds(&self, area: Rect) -> Rect {
        match self.change {
            Change::Morph(from) => area.union(&from),
            _ => Rect::new(area.x, area.y - RISE, area.width, area.height + 2 * RISE as u32),
        }
    }

    fn openness(&self, now: u64) -> i32 {
        let progress = progress(self.started, self.change.span(), now);
        match self.change {
            Change::Leave => WHOLE - progress,
            _ => progress,
        }
    }

    pub fn draw(&self, target: &mut ImageMut, image: &Image, area: Rect, now: u64) {
        let open = self.openness(now);
        let cover = (open * FADE_SPEED * OPAQUE / WHOLE).min(OPAQUE) as u32;
        if let Change::Morph(from) = self.change {
            return target.stretch(image, blend_rects(from, area, open), OPAQUE as u32);
        }
        match self.style {
            Style::None => target.stretch(image, area, OPAQUE as u32),
            Style::Glide => {
                let away = if self.is_from_below { RISE } else { -RISE };
                target.stretch(image, area.offset(0, between(away, 0, open)), cover);
            }
            Style::Zoom => {
                let scale = between(SMALLEST, WHOLE, open) as u32;
                let whole = WHOLE as u32;
                let (width, height) = (area.width * scale / whole, area.height * scale / whole);
                let (left, top) = ((area.width - width) / 2, (area.height - height) / 2);
                let place = Rect::new(area.x + left as i32, area.y + top as i32, width, height);
                target.stretch(image, place, cover);
            }
            Style::Unfold => {
                let height = between(0, area.height as i32, open) as u32;
                let top = if self.is_from_below {
                    (area.height - height) as i32
                } else {
                    0
                };
                let before = target.clip();
                target.set_clip(before.intersect(&Rect::new(area.x, area.y + top, area.width, height)));
                target.stretch(image, area, OPAQUE as u32);
                target.set_clip(before);
            }
        }
    }
}
