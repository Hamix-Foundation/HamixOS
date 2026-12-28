use hxdraw::{Color, ImageMut, Path, Rect};
use hxweb_scene::{FontStyle, Sketches, TextRun, Typefaces};

pub const BAR_HEIGHT: u32 = 40;
pub const STRIP_HEIGHT: u32 = 28;
pub const SCROLL_WIDTH: u32 = 12;
const BUTTON: u32 = 28;
const GAP: i32 = 6;
const TEXT_SIZE: f32 = 13.0;
const ICON: f32 = 12.0;
const STROKE: f32 = 1.6;
const TAB_WIDTH: u32 = 200;
pub const BACKGROUND: Color = Color(0xff2b_2b2b);
pub const FIELD: Color = Color(0xff1e_1e1e);
pub const FOCUS: Color = Color(0xff4a_86c5);
pub const SELECTED: Color = Color(0xff2f_5d8c);
pub const TEXT: Color = Color(0xffe6_e6e6);
pub const FAINT: Color = Color(0xff8c_8c8c);
pub const HOVER: Color = Color(0xff3d_3d3d);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Back,
    Forward,
    Reload,
    Address,
    NewTab,
    Minimize,
    Maximize,
    Close,
    Tab(usize),
    CloseTab(usize),
    Handle,
}

const ICONS: [Part; 7] = [
    Part::Back,
    Part::Forward,
    Part::Reload,
    Part::NewTab,
    Part::Minimize,
    Part::Maximize,
    Part::Close,
];

const HINT_HEIGHT: u32 = 22;

#[derive(PartialEq)]
pub struct Look {
    pub titles: Vec<String>,
    pub current: usize,
    pub address: String,
    pub is_typing: bool,
    pub is_all_selected: bool,
    pub is_loading: bool,
    pub can_travel: (bool, bool),
    pub progress: (u32, u32),
    pub hovered: Option<Part>,
}

pub const fn height(tabs: usize) -> u32 {
    if tabs > 1 {
        BAR_HEIGHT + STRIP_HEIGHT
    } else {
        BAR_HEIGHT
    }
}

fn area_of(part: Part, width: u32, tabs: usize) -> Rect {
    let step = BUTTON as i32 + GAP;
    let button = |x: i32| Rect::new(x, GAP, BUTTON, BUTTON);
    let right = width as i32 - step;
    let strip = BAR_HEIGHT as i32;
    let tab_width = TAB_WIDTH.min(width / tabs.max(1) as u32);
    match part {
        Part::Back => button(GAP),
        Part::Forward => button(GAP + step),
        Part::Reload => button(GAP + 2 * step),
        Part::Address => {
            let left = GAP + 3 * step;
            Rect::new(left, GAP, (right - 3 * step - 2 * GAP - left).max(40) as u32, BUTTON)
        }
        Part::NewTab => button(right - 3 * step - GAP),
        Part::Minimize => button(right - 2 * step),
        Part::Maximize => button(right - step),
        Part::Close => button(right),
        Part::Tab(index) => Rect::new(index as i32 * tab_width as i32, strip, tab_width, STRIP_HEIGHT),
        Part::CloseTab(index) => {
            let right = (index as i32 + 1) * tab_width as i32;
            Rect::new(right - 22, strip + 5, 18, 18)
        }
        Part::Handle => Rect::sized(width, BAR_HEIGHT),
    }
}

pub fn part_at(x: i32, y: i32, width: u32, tabs: usize) -> Option<Part> {
    let strip = (0..if tabs > 1 { tabs } else { 0 }).flat_map(|i| [Part::CloseTab(i), Part::Tab(i)]);
    let mut parts = strip.chain(ICONS).chain([Part::Address, Part::Handle]);
    parts.find(|p| area_of(*p, width, tabs).contains(x, y))
}

fn lines(part: Part, is_loading: bool) -> Vec<Vec<(f32, f32)>> {
    match part {
        Part::Back => vec![vec![(8.0, 1.0), (3.0, 6.0), (8.0, 11.0)]],
        Part::Forward => vec![vec![(4.0, 1.0), (9.0, 6.0), (4.0, 11.0)]],
        Part::Reload if !is_loading => vec![
            vec![
                (10.5, 7.5),
                (8.5, 10.4),
                (5.0, 11.0),
                (2.0, 9.0),
                (1.2, 5.6),
                (3.0, 2.4),
                (6.4, 1.4),
                (10.4, 3.8),
            ],
            vec![(10.8, 0.6), (10.6, 4.2), (7.2, 4.2)],
        ],
        Part::NewTab => vec![vec![(6.0, 1.0), (6.0, 11.0)], vec![(1.0, 6.0), (11.0, 6.0)]],
        Part::Minimize => vec![vec![(1.5, 10.0), (10.5, 10.0)]],
        Part::Maximize => vec![vec![(1.5, 1.5), (10.5, 1.5), (10.5, 10.5), (1.5, 10.5), (1.5, 0.8)]],
        _ => vec![vec![(2.0, 2.0), (10.0, 10.0)], vec![(10.0, 2.0), (2.0, 10.0)]],
    }
}

fn draw_icon(target: &mut ImageMut, part: Part, area: Rect, color: Color, is_loading: bool) {
    let (left, top) = (
        area.x as f32 + (area.width as f32 - ICON) / 2.0,
        area.y as f32 + (area.height as f32 - ICON) / 2.0,
    );
    for line in lines(part, is_loading) {
        let mut path = Path::default();
        for (index, (x, y)) in line.into_iter().enumerate() {
            match index {
                0 => path.move_to(left + x, top + y),
                _ => path.line_to(left + x, top + y),
            }
        }
        if let Some(mask) = path.stroke(STROKE).rasterize() {
            target.draw_mask(&mask, 0, 0, color);
        }
    }
}

const PLAIN: FontStyle = FontStyle {
    bold: false,
    italic: false,
    mono: false,
    face: 0,
};

pub fn fitted<'a>(faces: &Typefaces, text: &'a str, width: f32, keeps_end: bool) -> &'a str {
    let mut rest = text;
    while !rest.is_empty() && faces.width(PLAIN, TEXT_SIZE, 0.0, rest) > width {
        let mut letters = rest.chars();
        let _ = if keeps_end { letters.next() } else { letters.next_back() };
        rest = letters.as_str();
    }
    rest
}

pub fn write(target: &mut ImageMut, faces: &Typefaces, text: &str, at: (i32, i32), color: Color) -> f32 {
    let width = faces.width(PLAIN, TEXT_SIZE, 0.0, text);
    let run = TextRun {
        x: at.0 as f32,
        baseline: at.1 as f32,
        width,
        size: TEXT_SIZE,
        spacing: 0.0,
        style: PLAIN,
        color,
        text: text.into(),
    };
    faces.draw(target, &Sketches::new(), &run, 0, 0, 255);
    width
}

pub fn draw(target: &mut ImageMut, faces: &Typefaces, width: u32, look: &Look) {
    let tabs = look.titles.len();
    target.fill(Rect::sized(width, height(tabs)), BACKGROUND);
    for part in ICONS {
        let area = area_of(part, width, tabs);
        let is_on = match part {
            Part::Back => look.can_travel.0,
            Part::Forward => look.can_travel.1,
            _ => true,
        };
        if look.hovered == Some(part) && is_on {
            target.fill(area, HOVER);
        }
        draw_icon(
            target,
            part,
            area,
            if is_on { TEXT } else { FAINT.fade(120) },
            look.is_loading,
        );
    }
    let field = area_of(Part::Address, width, tabs);
    target.fill(field, FIELD);
    if look.is_loading && look.progress.1 > 0 {
        let done = field.width * look.progress.0.min(look.progress.1) / look.progress.1;
        target.fill(Rect::new(field.x, field.bottom() as i32 - 2, done, 2), FOCUS);
    }
    if look.is_typing {
        target.outline(field, 1, FOCUS);
    }
    let baseline = field.y + 19;
    let text = fitted(faces, &look.address, field.width as f32 - 18.0, look.is_typing);
    if look.is_typing && look.is_all_selected {
        let length = faces.width(PLAIN, TEXT_SIZE, 0.0, text) as u32;
        target.fill(Rect::new(field.x + 7, field.y + 5, length + 2, BUTTON - 10), SELECTED);
    }
    let length = write(target, faces, text, (field.x + 8, baseline), TEXT);
    if look.is_typing {
        target.fill(
            Rect::new(field.x + 9 + length as i32, field.y + 6, 1, BUTTON - 12),
            TEXT,
        );
    }
    for (index, title) in look.titles.iter().enumerate().filter(|_| tabs > 1) {
        let area = area_of(Part::Tab(index), width, tabs);
        if index == look.current {
            target.fill(area, HOVER);
            target.fill(Rect::new(area.x, area.y, area.width, 2), FOCUS);
        }
        let color = if index == look.current { TEXT } else { FAINT };
        let shown = fitted(faces, title, area.width as f32 - 38.0, false);
        write(target, faces, shown, (area.x + 10, area.y + 19), color);
        draw_icon(
            target,
            Part::CloseTab(index),
            area_of(Part::CloseTab(index), width, tabs),
            color,
            false,
        );
    }
}

pub fn hint_area(size: (u32, u32)) -> Rect {
    let top = size.1.saturating_sub(HINT_HEIGHT);
    Rect::new(0, top as i32, size.0, size.1 - top)
}

pub fn draw_hint(target: &mut ImageMut, faces: &Typefaces, text: &str, size: (u32, u32)) {
    let shown = fitted(faces, text, size.0 as f32 * 0.66, false);
    let width = faces.width(PLAIN, TEXT_SIZE, 0.0, shown) as u32 + 14;
    target.fill(
        Rect::new(0, size.1 as i32 - HINT_HEIGHT as i32, width, HINT_HEIGHT),
        BACKGROUND,
    );
    write(target, faces, shown, (7, size.1 as i32 - 7), TEXT);
}

pub fn draw_thumb(target: &mut ImageMut, thumb: Rect) {
    target.fill(
        Rect::new(
            thumb.x + 3,
            thumb.y + 3,
            thumb.width - 6,
            thumb.height.saturating_sub(6),
        ),
        Color(0xff80_8080).fade(170),
    );
}
