use alloc::vec::Vec;

use hxdisplay::{card_area, close_area};
use hxdraw::{Color, Image, ImageMut, Rect, spread, whole_scale};
use hxproto::input::SCROLL_UNIT;
use hxproto::window::Size;

use crate::effects::{WHOLE, between, blend_rects, progress};
use crate::tiles::{Surfaces, Tile};

const ZOOM_NS: u64 = 260_000_000;
const LEAST_ZOOM_NS: u64 = 80_000_000;
const STEP_NS: u64 = 4_000_000;
const MOST_STEPS: u64 = 60;
const STEP_SHARE: i32 = 18;
const PULL_STEP_SHARE: i32 = 5;
const GAP_SHARE: u32 = 20;
const BORDER: u32 = 3;
const PULL_SHARE: i32 = 3;
const OPAQUE: u32 = 255;
const KEEPS_OPEN_NS: u64 = 250_000_000;
const ROOM_SHARE: u32 = 20;
const TILE_GAP: u32 = 18;
const DRAG_START: i32 = 6;
const EDGE_SHARE: u32 = 32;
const TURN_NS: u64 = 600_000_000;
const LOOK_NS: u64 = 500_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Opening(Zoom),
    Open,
    Pulled { shown: i32, aim: i32 },
    Closing(Zoom),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Zoom {
    from: i32,
    to: i32,
    started: u64,
}

impl Zoom {
    const fn span(&self) -> u64 {
        let far = (self.to - self.from).unsigned_abs() as u64;
        let span = ZOOM_NS * far / WHOLE as u64;
        if span > LEAST_ZOOM_NS { span } else { LEAST_ZOOM_NS }
    }

    fn passed(&self, now: u64) -> i32 {
        progress(self.started, self.span(), now)
    }

    fn openness(&self, now: u64) -> i32 {
        between(self.from, self.to, self.passed(now))
    }

    const fn is_over(&self, now: u64) -> bool {
        now.saturating_sub(self.started) >= self.span()
    }
}

struct Press {
    card: Option<usize>,
    window: Option<u32>,
    closes: Option<u32>,
    at: (i32, i32),
}

#[derive(Clone, Copy)]
struct Edge {
    is_forward: bool,
    since: u64,
    has_turned: bool,
}

struct Carried {
    tile: Tile,
    source: usize,
    order: usize,
    grab: (i32, i32),
    at: (i32, i32),
    edge: Option<Edge>,
}

impl Carried {
    fn place(&self) -> Rect {
        let shown = self.tile.final_place();
        Rect::new(
            self.at.0 - self.grab.0,
            self.at.1 - self.grab.1,
            shown.width,
            shown.height,
        )
    }
}

pub enum Release {
    Nothing,
    Chosen { card: Option<usize>, window: Option<u32> },
    Dropped { window: u32, card: usize },
    Closed(u32),
}

pub struct Pictures {
    pub wallpaper: Vec<u32>,
    pub small: Vec<u32>,
    pub backdrop: Color,
}

pub struct Overview {
    screen: Size,
    card: Rect,
    cards: Vec<Option<Vec<Tile>>>,
    pictures: Pictures,
    focus: usize,
    position: i32,
    departed: i32,
    target: i32,
    phase: Phase,
    stepped: u64,
    opened: u64,
    is_used: bool,
    is_animated: bool,
    press: Option<Press>,
    carried: Option<Carried>,
}

const fn approach(left: i32, share: i32) -> i32 {
    match left.abs() {
        0..=2 => left,
        _ => left / share + left.signum() * 2,
    }
}

impl Overview {
    pub fn new(screen: Size, count: usize, pictures: Pictures, current: usize, now: u64, is_animated: bool) -> Self {
        Self {
            screen,
            card: card_area(screen),
            cards: (0..count).map(|_| None).collect(),
            pictures,
            focus: current,
            position: current as i32 * WHOLE,
            departed: current as i32 * WHOLE,
            target: current as i32 * WHOLE,
            phase: match is_animated {
                true => Phase::Opening(Zoom {
                    from: 0,
                    to: WHOLE,
                    started: now,
                }),
                false => Phase::Open,
            },
            stepped: now,
            opened: now,
            is_used: false,
            is_animated,
            press: None,
            carried: None,
        }
    }

    pub fn lacks(&self, index: usize) -> bool {
        self.cards.get(index).is_some_and(Option::is_none)
    }

    pub fn missing(&self) -> Option<usize> {
        let nearest = (self.position / WHOLE).max(0) as usize;
        let near = nearest.saturating_sub(1)..(nearest + 3).min(self.cards.len());
        near.into_iter().find(|&index| self.lacks(index))
    }

    pub fn give(&mut self, index: usize, tiles: Vec<Tile>, surfaces: &Surfaces) {
        self.cards[index] = Some(tiles);
        self.arrange(index, surfaces, 0, false);
    }

    fn arrange(&mut self, index: usize, surfaces: &Surfaces, now: u64, is_animated: bool) {
        let margin = self.card.width / ROOM_SHARE;
        let room = Rect::new(
            margin as i32,
            margin as i32,
            self.card.width - 2 * margin,
            self.card.height.saturating_sub(2 * margin),
        );
        let Some(tiles) = self.cards.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        let areas: Vec<Rect> = tiles.iter().map(|tile| tile.area).collect();
        let slots = spread(&areas, room, TILE_GAP, whole_scale(self.card.width, self.screen.width));
        for (tile, slot) in tiles.iter_mut().zip(slots) {
            tile.settle(slot, surfaces, now, is_animated);
        }
    }

    const fn last(&self) -> i32 {
        (self.cards.len() as i32 - 1) * WHOLE
    }

    pub const fn is_closing(&self) -> bool {
        matches!(self.phase, Phase::Closing(_))
    }

    pub const fn is_carrying(&self) -> bool {
        self.carried.is_some()
    }

    pub fn marked(&self) -> u8 {
        (self.target.clamp(0, self.last()) + WHOLE / 2).div_euclid(WHOLE) as u8
    }

    fn set_off(&mut self, now: u64) {
        if self.position == self.target {
            self.stepped = now;
        }
        self.is_used = true;
    }

    pub fn step(&mut self, is_forward: bool, now: u64) {
        self.set_off(now);
        let count = self.cards.len() as i32;
        let next = i32::from(self.marked()) + if is_forward { 1 } else { -1 };
        self.target = next.rem_euclid(count) * WHOLE;
    }

    pub fn drag(&mut self, fine: i32) {
        let width = (self.card.width + self.card.width / GAP_SHARE) as i32;
        let moved = fine * WHOLE / (width * SCROLL_UNIT);
        let is_outside = self.target < 0 || self.target > self.last();
        self.target += if is_outside { moved / PULL_SHARE } else { moved };
        self.target = self.target.clamp(-WHOLE / PULL_SHARE, self.last() + WHOLE / PULL_SHARE);
        self.position = self.target;
        self.is_used = true;
    }

    pub fn let_go(&mut self, now: u64) {
        self.set_off(now);
        self.target = i32::from(self.marked()) * WHOLE;
    }

    pub fn grab(&mut self, now: u64) -> i32 {
        let shown = self.openness(now);
        if self.phase == Phase::Open {
            self.focus = self.marked().into();
        }
        self.let_go(now);
        self.phase = Phase::Pulled { shown, aim: shown };
        shown
    }

    pub fn pull(&mut self, openness: i32, now: u64) {
        let is_still = !self.is_moving();
        if let Phase::Pulled { aim, .. } = &mut self.phase {
            *aim = openness;
            if is_still {
                self.stepped = now;
            }
        }
    }

    pub const fn is_pulled(&self) -> bool {
        matches!(self.phase, Phase::Pulled { .. })
    }

    pub fn open_up(&mut self, now: u64) {
        self.phase = Phase::Opening(Zoom {
            from: self.openness(now),
            to: WHOLE,
            started: now,
        });
    }

    pub const fn stays_open(&self, now: u64) -> bool {
        self.is_carrying() || (!self.is_used && now.saturating_sub(self.opened) < KEEPS_OPEN_NS)
    }

    pub fn close(&mut self, chosen: usize, window: Option<u32>, surfaces: &Surfaces, now: u64) {
        self.lift(None, surfaces, now);
        self.press = None;
        self.focus = chosen;
        self.departed = self.position;
        self.target = chosen as i32 * WHOLE;
        self.phase = Phase::Closing(Zoom {
            from: self.openness(now),
            to: 0,
            started: now,
        });
        let tiles = self.cards.get_mut(chosen).and_then(Option::as_mut);
        if let Some(tiles) = tiles
            && let Some(at) = tiles.iter().position(|tile| Some(tile.window) == window)
        {
            let mut tile = tiles.remove(at);
            tile.is_minimized = false;
            tiles.push(tile);
        }
    }

    fn card_at(&self, x: i32, y: i32, now: u64) -> Option<usize> {
        (0..self.cards.len()).find(|&index| self.place(index, now).contains(x, y))
    }

    fn is_still(&self) -> bool {
        self.phase == Phase::Open && self.position == self.target
    }

    fn close_at(&self, x: i32, y: i32) -> Option<u32> {
        let (window, place) = self.pointed()?;
        let corner = close_area(place.x + place.width as i32, place.y);
        corner.contains(x, y).then_some(window)
    }

    pub fn forget(&mut self, window: u32, surfaces: &Surfaces, now: u64) -> bool {
        if self.is_closing() {
            return false;
        }
        self.press
            .take_if(|press| press.window == Some(window) || press.closes == Some(window));
        if self.carried.take_if(|carried| carried.tile.window == window).is_some() {
            return true;
        }
        let holds = |tiles: &Option<Vec<Tile>>| tiles.iter().flatten().any(|tile| tile.window == window);
        let Some(index) = self.cards.iter().position(holds) else {
            return false;
        };
        if let Some(tiles) = &mut self.cards[index] {
            tiles.retain(|tile| tile.window != window);
        }
        self.arrange(index, surfaces, now, self.is_animated);
        true
    }

    fn window_at(&self, x: i32, y: i32, now: u64) -> Option<u32> {
        if let Some(window) = self.close_at(x, y) {
            return Some(window);
        }
        let index = self.card_at(x, y, now).filter(|_| self.is_still())?;
        let frame = self.place(index, now);
        let is_under = |tile: &&Tile| tile.place(now).contains(x - frame.x, y - frame.y);
        let tiles = self.cards[index].as_ref()?;
        tiles.iter().rev().find(is_under).map(|tile| tile.window)
    }

    fn tiles(&self) -> impl Iterator<Item = (usize, &Tile)> {
        let numbered = self.cards.iter().enumerate();
        numbered.flat_map(|(index, tiles)| tiles.iter().flatten().map(move |tile| (index, tile)))
    }

    fn lift(&mut self, window: Option<u32>, surfaces: &Surfaces, now: u64) {
        let is_animated = self.is_animated;
        for tile in self.cards.iter_mut().flatten().flatten() {
            tile.lift(Some(tile.window) == window, surfaces, now, is_animated);
        }
    }

    pub fn pointed(&self) -> Option<(u32, Rect)> {
        let (index, tile) = self.tiles().find(|(_, tile)| tile.is_lifted())?;
        let place = tile.final_body();
        let card = self.card.offset(self.offset_of(index, self.card.width), 0);
        self.is_still().then_some((tile.window, place.offset(card.x, card.y)))
    }

    pub fn point(&mut self, x: i32, y: i32, surfaces: &Surfaces, now: u64) -> bool {
        let under = self.window_at(x, y, now).filter(|_| self.press.is_none());
        let before = self
            .tiles()
            .find(|(_, tile)| tile.is_lifted())
            .map(|(_, tile)| tile.window);
        if under != before {
            self.lift(under, surfaces, now);
        }
        under != before
    }

    pub fn press(&mut self, x: i32, y: i32, now: u64) {
        let closes = self.close_at(x, y);
        self.press = Some(Press {
            card: self.card_at(x, y, now),
            window: self.window_at(x, y, now).filter(|_| closes.is_none()),
            closes,
            at: (x, y),
        });
    }

    fn pick_up(&mut self, surfaces: &Surfaces, now: u64) {
        let Some(press) = self.press.as_ref() else {
            return;
        };
        let (Some(index), Some(window), at) = (press.card, press.window, press.at) else {
            return;
        };
        let frame = self.place(index, now);
        let Some(tiles) = self.cards.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        let Some(found) = tiles.iter().position(|tile| tile.window == window) else {
            return;
        };
        let mut tile = tiles.remove(found);
        tile.lift(true, surfaces, now, false);
        let shown = tile.final_place().offset(frame.x, frame.y);
        self.carried = Some(Carried {
            tile,
            source: index,
            order: found,
            grab: (at.0 - shown.x, at.1 - shown.y),
            at,
            edge: None,
        });
        self.is_used = true;
        self.arrange(index, surfaces, now, self.is_animated);
    }

    pub fn carry(&mut self, x: i32, y: i32, surfaces: &Surfaces, now: u64) -> Option<Rect> {
        let start = self.press.as_ref().filter(|press| press.window.is_some())?.at;
        let is_far = (x - start.0).abs().max((y - start.1).abs()) >= DRAG_START;
        if self.carried.is_none() && is_far {
            self.pick_up(surfaces, now);
        }
        let zone = (self.screen.width / EDGE_SHARE) as i32;
        let is_level = (self.card.y..self.card.y + self.card.height as i32).contains(&y);
        let side = match x {
            _ if !is_level => None,
            x if x < zone => Some(false),
            x if x >= self.screen.width as i32 - zone => Some(true),
            _ => None,
        };
        let aimed = self.aimed(now);
        let carried = self.carried.as_mut()?;
        let before = carried.place();
        carried.at = (x, y);
        if carried.edge.map(|edge| edge.is_forward) != side {
            carried.edge = side.map(|is_forward| Edge {
                is_forward,
                since: now,
                has_turned: false,
            });
        }
        let changed = before.union(&carried.place());
        Some(match self.aimed(now) == aimed {
            true => changed,
            false => changed.union(&self.strip()),
        })
    }

    fn aimed(&self, now: u64) -> Option<usize> {
        let carried = self.carried.as_ref()?;
        let has_turned = carried.edge.is_some_and(|edge| edge.has_turned);
        let nearest = self.nearest_card(carried.at.0, now).filter(|_| !has_turned);
        Some(nearest.unwrap_or(self.marked().into()))
    }

    fn nearest_card(&self, x: i32, now: u64) -> Option<usize> {
        let away = |&index: &usize| {
            let place = self.place(index, now);
            (place.x - x).max(x - place.x - place.width as i32).max(0)
        };
        (0..self.cards.len()).min_by_key(away)
    }

    pub fn put_back(&mut self, surfaces: &Surfaces, now: u64) {
        self.press = None;
        if let Some(card) = self.carried.as_ref().map(|carried| carried.source) {
            self.put_down(card, surfaces, now);
        }
    }

    fn put_down(&mut self, card: usize, surfaces: &Surfaces, now: u64) {
        let frame = self.place(card, now);
        let Some(carried) = self.carried.take() else {
            return;
        };
        let place = carried.place();
        let mut tile = carried.tile;
        tile.start_at(place.offset(-frame.x, -frame.y));
        tile.lift(false, surfaces, now, false);
        if let Some(tiles) = self.cards.get_mut(card).and_then(Option::as_mut) {
            let order = if card == carried.source {
                carried.order
            } else {
                tiles.len()
            };
            tiles.insert(order.min(tiles.len()), tile);
        }
        self.arrange(card, surfaces, now, self.is_animated);
    }

    pub fn release(&mut self, (x, y): (i32, i32), surfaces: &Surfaces, now: u64) -> Release {
        let Some(press) = self.press.take() else {
            return Release::Nothing;
        };
        if let Some(window) = press.closes {
            return match self.close_at(x, y) == press.closes {
                true => Release::Closed(window),
                false => Release::Nothing,
            };
        }
        let (Some(card), Some(window)) = (self.aimed(now), self.carried.as_ref().map(|c| c.tile.window)) else {
            return Release::Chosen {
                card: press.card,
                window: press.window,
            };
        };
        self.put_down(card, surfaces, now);
        Release::Dropped { window, card }
    }

    fn openness(&self, now: u64) -> i32 {
        match self.phase {
            Phase::Open => WHOLE,
            Phase::Opening(zoom) | Phase::Closing(zoom) => zoom.openness(now),
            Phase::Pulled { shown, .. } => shown,
        }
    }

    fn offset_of(&self, index: usize, width: u32) -> i32 {
        let pitch = (width + width / GAP_SHARE) as i32;
        between(0, pitch, index as i32 * WHOLE - self.position)
    }

    fn place(&self, index: usize, now: u64) -> Rect {
        let whole = Rect::sized(self.screen.width, self.screen.height);
        let frame = blend_rects(whole, self.card, self.openness(now));
        frame.offset(self.offset_of(index, frame.width), 0)
    }

    fn turn_page(&mut self, now: u64) {
        let marked = i32::from(self.marked()) * WHOLE;
        let last = self.last();
        let Some(edge) = self.carried.as_mut().and_then(|carried| carried.edge.as_mut()) else {
            return;
        };
        if now.saturating_sub(edge.since) < TURN_NS {
            return;
        }
        edge.since = now + LOOK_NS;
        edge.has_turned = true;
        let next = (marked + if edge.is_forward { WHOLE } else { -WHOLE }).clamp(0, last);
        self.set_off(now);
        self.target = next;
    }

    pub fn advance(&mut self, now: u64) -> Option<Rect> {
        self.turn_page(now);
        let whole = Rect::sized(self.screen.width, self.screen.height);
        let due = now.saturating_sub(self.stepped) / STEP_NS;
        let steps = due.min(MOST_STEPS);
        self.stepped += due * STEP_NS;
        let before = self.position;
        if let Phase::Closing(zoom) = self.phase {
            self.position = between(self.departed, self.target, zoom.passed(now));
        } else {
            for _ in 0..steps {
                self.position += approach(self.target - self.position, STEP_SHARE);
            }
        }
        match &mut self.phase {
            Phase::Opening(zoom) if zoom.is_over(now) => {
                self.phase = Phase::Open;
                Some(whole)
            }
            Phase::Opening(_) | Phase::Closing(_) => Some(whole),
            Phase::Pulled { shown, aim } => {
                let shown_before = *shown;
                for _ in 0..steps {
                    *shown += approach(*aim - *shown, PULL_STEP_SHARE);
                }
                (*shown != shown_before || self.position != before).then_some(whole)
            }
            Phase::Open if before != self.position => Some(self.strip()),
            Phase::Open => self.tiles_moving(),
        }
    }

    fn tiles_moving(&self) -> Option<Rect> {
        let is_live = |(_, tile): &(usize, &Tile)| tile.is_settling(self.stepped) || tile.is_turning(self.stepped);
        if self
            .tiles()
            .filter(is_live)
            .any(|(_, tile)| tile.is_settling(self.stepped))
        {
            return Some(self.strip());
        }
        let bounds = |(index, tile): (usize, &Tile)| {
            let card = self.card.offset(self.offset_of(index, self.card.width), 0);
            with_border(tile.final_place().offset(card.x, card.y))
        };
        self.tiles().filter(is_live).map(bounds).reduce(|a, b| a.union(&b))
    }

    pub fn strip(&self) -> Rect {
        let top = self.card.y - BORDER as i32;
        Rect::new(0, top, self.screen.width, self.card.height + 2 * BORDER)
    }

    pub fn is_moving(&self) -> bool {
        let can_turn = |carried: &Carried| match carried.edge {
            Some(edge) if edge.is_forward => self.target < self.last(),
            Some(_) => self.target > 0,
            None => false,
        };
        if let Phase::Pulled { shown, aim } = self.phase {
            return shown != aim || self.position != self.target;
        }
        !self.is_still() || self.tiles_moving().is_some() || self.carried.as_ref().is_some_and(can_turn)
    }

    pub fn is_closed(&self, now: u64) -> bool {
        matches!(self.phase, Phase::Closing(zoom) if zoom.is_over(now))
    }

    fn draw_wallpaper(&self, target: &mut ImageMut, place: Rect, is_sharp: bool) {
        let (Size { width, height }, card) = (self.screen, self.card);
        let picture = match is_sharp {
            true => Image::new(&self.pictures.wallpaper, width, height, width as usize),
            false => Image::new(&self.pictures.small, card.width, card.height, card.width as usize),
        };
        if let Ok(picture) = picture {
            target.stretch(&picture, place, OPAQUE);
        }
    }

    pub fn draw(&self, target: &mut ImageMut, surfaces: &Surfaces, accent: Color, clip: Rect, now: u64) {
        let Size { width, height } = self.screen;
        target.fill(clip, self.pictures.backdrop);
        let open = self.openness(now);
        let screen = Rect::sized(width, height);
        let chosen = self.aimed(now).unwrap_or(self.marked().into());
        for index in (0..self.cards.len()).filter(|&i| i != self.focus).chain([self.focus]) {
            let place = self.place(index, now);
            if with_border(place).intersect(&clip).is_empty() {
                continue;
            }
            if index == chosen {
                target.outline(with_border(place), BORDER, accent);
            }
            let is_sharp = self.phase != Phase::Open && index == self.focus;
            self.draw_wallpaper(target, place, is_sharp);
            target.set_clip(place.intersect(&clip));
            for tile in self.cards[index].iter().flatten() {
                let (at, cover) = tile.placed(self.card, place, screen, open, now);
                tile.draw(target, surfaces, at, cover, is_sharp);
            }
            target.set_clip(clip);
        }
        if let Some(carried) = &self.carried {
            carried.tile.draw(target, surfaces, carried.place(), OPAQUE, false);
        }
    }
}

fn with_border(place: Rect) -> Rect {
    Rect::new(
        place.x - BORDER as i32,
        place.y - BORDER as i32,
        place.width + 2 * BORDER,
        place.height + 2 * BORDER,
    )
}
