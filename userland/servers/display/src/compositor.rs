use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxdisplay::card_area;
use hxdraw::{Color, Damage, Fit, Image, ImageMut, Rect};
use hxkeymap::Pass;

use hxgpu::{Buffer, Canvas, Pool};
use hxproto::gpu::Preset;
use hxproto::holder::Holder;
use hxproto::input::{
    self, ABSOLUTE_MAX, KeyEvent, LOGO, PRESSED, PointerEvent, TOUCH_BEGAN, TOUCH_ENDED, TOUCH_SWIPE,
};
use hxproto::window::{
    ANYONE, APP_MAX, Area, BUTTONS, CLIP_CHUNK, CLIP_MAX, CLOSE_ASKED, CONFINE_AREA, CONFINE_LOCK, CONFINE_NONE,
    CURSOR_DEFAULT, DESKTOP, DRAG_AWAY, DRAG_DONE, DRAG_LEAVE, DRAG_MAX, DRAG_OVER, DROP, Desktops, ENTER, Effects,
    Error, Event, FOCUS_IN, FOCUS_OUT, FRAME, Keyboard, LAYER_BACKGROUND, LAYER_NORMAL, LAYER_OVERLAY, LAYER_PANEL,
    LAYOUT, LEAVE, MAX_DESKTOPS, MAX_EDGE, MAX_LAYOUTS, MAX_SESSIONS, MAX_SURFACES, MOTION, MOTION_GLIDE, Point,
    Pointing, RELATIVE, SCREEN, SCROLL, SCROLL_MOVED, SCROLL_RELEASED, SCROLL_TOUCHED, SPECIAL_KEY, SWITCH, Server,
    ShellRight, Size, TITLE_MAX, TOPLEVEL_DESKTOP_SHIFT, TOPLEVEL_FOCUSED, TOPLEVEL_MINIMIZED, Toplevel, WHEEL,
    WINDOWS,
};
use hxproto::{Bytes, Caller, Cap, gpu, role};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;
use hxrt::space;
use hxrt::sync::Mutex;
use hxrt::sys::abi::Rights;
use hxrt::sys::abi::bootinfo::extra::pixel;

use crate::carry::{Carried, Dropped, chunk_at, extend};
use crate::crew::Crew;
use crate::cursor;
use crate::effects::{Change, Effect, Style, WHOLE};
use crate::layouts::Layouts;
use crate::margins::Margins;
use crate::outline;
use crate::overview::{Overview, Pictures, Release};
use crate::pointing::Pointers;
use crate::rest::{Rest, Touch};
use crate::scene::{Act, Scene, arranged};
use crate::shortcuts::{Mode, Shortcuts, Wish, is_special};
use crate::slide::Slide;
use crate::swipe::Swipe;
use crate::tiles::{Tile, solid_bounds};

const BAND_ROWS: u32 = 32;
const MOST_PAINTERS: usize = 4;
const SESSION_BASE: usize = 1 << 40;
const QUEUE_LIMIT: usize = 256;
const SCREENS_PER_SESSION: u64 = 4;
const SESSION_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);
const DARKEN_NS: u64 = 450_000_000;
const REVEAL_NS: u64 = 550_000_000;
const OPAQUE: u32 = 255;
const PLAIN_EFFECTS: Effects = Effects {
    motion: MOTION_GLIDE,
    accent: 0xff8e_95a0,
    desktops: 1,
    switches_everywhere: false,
    lifts_windows: true,
};
const DIMMED: u32 = 96;
const FARTHEST: u16 = 32_767;
const INVITATION_NS: u64 = 10_000_000_000;

fn eased(elapsed: u64, span: u64) -> u32 {
    let t = elapsed.min(span) * 1024 / span.max(1);
    (t * t * (3 * 1024 - 2 * t) * u64::from(OPAQUE) / (1024 * 1024 * 1024)) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Darken(u32),
    Reveal(u32),
    Done,
}

fn phase(elapsed: u64) -> Phase {
    match elapsed {
        e if e < DARKEN_NS => Phase::Darken(OPAQUE - eased(e, DARKEN_NS)),
        e if e < DARKEN_NS + REVEAL_NS => Phase::Reveal(eased(e - DARKEN_NS, REVEAL_NS)),
        _ => Phase::Done,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Guest {
    Process(usize),
    Anyone,
}

struct Invitation {
    guest: Guest,
    until: u64,
}

struct Session {
    lobby: usize,
    holder: Holder,
    events: VecDeque<Event>,
    watcher: Option<Notification>,
    pixels: u64,
    clip_draft: Vec<u8>,
}

impl Session {
    fn merges_scroll(&mut self, event: &Event) -> bool {
        let Some(last) = self.events.back_mut() else {
            return false;
        };
        let is_same = (last.kind, last.surface, last.code) == (SCROLL, event.surface, event.code);
        if event.kind != SCROLL || !is_same || event.scroll_phase() != SCROLL_MOVED {
            return false;
        }
        let ((x, y), (more_x, more_y)) = (last.scroll(), event.scroll());
        let (Ok(x), Ok(y)) = (i16::try_from(x + more_x), i16::try_from(y + more_y)) else {
            return false;
        };
        last.value = Event::packed_scroll(x.into(), y.into());
        true
    }

    fn push(&mut self, event: Event) {
        if self.merges_scroll(&event) {
            return;
        }
        let coalesced = matches!(event.kind, MOTION | DRAG_OVER)
            && self
                .events
                .back()
                .is_some_and(|last| last.kind == event.kind && last.surface == event.surface);
        match coalesced {
            true => {
                if let Some(last) = self.events.back_mut() {
                    *last = event;
                }
            }
            false => {
                if self.events.len() == QUEUE_LIMIT {
                    self.events.pop_front();
                }
                self.events.push_back(event);
            }
        }
        if let Some(watcher) = self.watcher {
            watcher.signal();
        }
    }
}

pub struct Surface {
    pub owner: usize,
    buffer: Buffer,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    pub layer: u8,
    pub reserved: Option<Margins>,
    pub is_filling: bool,
    pub is_solid: bool,
    desktop: u8,
    cursor: u8,
    title: Vec<u8>,
    app: Bytes<APP_MAX>,
    minimized: bool,
}

impl Surface {
    pub fn area(&self) -> Rect {
        Rect::new(self.x, self.y, self.width, self.height)
    }

    fn is_opaque(&self, area: Rect) -> bool {
        self.image().is_some_and(|image| {
            let mut rows = area.y as u32..area.y as u32 + area.height;
            rows.all(|y| {
                let row = image.row(y, area.x as u32, area.width as usize);
                row.iter().all(|&pixel| Color(pixel).is_opaque())
            })
        })
    }

    pub fn body(&self) -> Rect {
        self.image()
            .map_or(self.area(), |image| solid_bounds(&image).offset(self.x, self.y))
    }

    pub fn image(&self) -> Option<Image<'_>> {
        Image::new(self.buffer.pixels(), self.width, self.height, self.width as usize).ok()
    }
}

struct Screen {
    canvas: Canvas,
    background: Vec<u32>,
    presets: Vec<Preset>,
    fit: Option<Fit>,
}

struct Switcher {
    windows: Vec<u32>,
    marked: usize,
}

pub struct Display {
    pool: Arc<Pool>,
    gpu: Endpoint,
    input: input::Client,
    service: Endpoint,
    native: Size,
    size: Size,
    swap: bool,
    screen: Option<Screen>,
    crew: Crew,
    sessions: BTreeMap<usize, Session>,
    surfaces: BTreeMap<u32, Surface>,
    stack: Vec<u32>,
    away: Vec<u32>,
    filling: Option<u32>,
    desktop: u8,
    effects: Effects,
    style: Style,
    acts: Vec<Act>,
    slide: Option<Slide>,
    overview: Option<Overview>,
    swipe: Option<Swipe>,
    asked: Option<(usize, u32)>,
    switcher: Option<Switcher>,
    clock: u64,
    pointers: Pointers,
    shortcuts: Shortcuts,
    focus: Option<u32>,
    focused_before: Vec<u32>,
    hover: Option<u32>,
    held_on: Option<u32>,
    cursor: (i32, i32),
    buttons: u8,
    next_surface: u32,
    next_session: usize,
    damage: Damage,
    transition: Option<u64>,
    animator: Notification,
    clipboard: Vec<u8>,
    seat: Option<u32>,
    invitation: Option<Invitation>,
    manager: Option<u32>,
    shell: ShellRight,
    outline: Option<(u32, Rect)>,
    confined: Option<(u32, u8)>,
    raw: (i32, i32),
    layouts: Layouts,
    rest: Rest,
    resizer: Option<usize>,
    carried: Option<Carried>,
    dropped: Option<Dropped>,
}

fn scale(value: i32, extent: u32) -> i32 {
    let span = i64::from(extent.saturating_sub(1));
    let whole = i64::from(ABSOLUTE_MAX);
    ((i64::from(value.clamp(0, ABSOLUTE_MAX)) * span + whole / 2) / whole) as i32
}

impl Display {
    pub fn new(
        gpu: hxrt::sys::abi::CPtr,
        input: input::Client,
        service: Endpoint,
        animator: Notification,
    ) -> Result<Self, &'static str> {
        let probe = gpu::Client::connect(Endpoint(gpu)).map_err(|_| "cannot reach the gpu")?;
        let mode = probe.mode(0).map_err(|_| "no screen")?;
        let swap = match mode.format {
            pixel::BGRX8888 => false,
            pixel::RGBX8888 => true,
            _ => return Err("unknown pixel format"),
        };
        let native = Size {
            width: mode.width,
            height: mode.height,
        };
        Ok(Self {
            pool: Pool::new().map_err(|_| "cannot reach hxroot for memory")?,
            gpu: Endpoint(gpu),
            input,
            service,
            native,
            size: native,
            swap,
            screen: None,
            crew: Crew::new(hxrt::space::cpus().clamp(1, MOST_PAINTERS) - 1)
                .map_err(|_| "cannot start the painters")?,
            sessions: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            stack: Vec::new(),
            away: Vec::new(),
            filling: None,
            desktop: 0,
            effects: PLAIN_EFFECTS,
            style: Style::default(),
            acts: Vec::new(),
            slide: None,
            overview: None,
            swipe: None,
            asked: None,
            switcher: None,
            clock: 0,
            pointers: Pointers::default(),
            shortcuts: Shortcuts::default(),
            focus: None,
            focused_before: Vec::new(),
            manager: None,
            shell: ShellRight::default(),
            outline: None,
            hover: None,
            held_on: None,
            cursor: (mode.width as i32 / 2, mode.height as i32 / 2),
            buttons: 0,
            next_surface: 1,
            next_session: 0,
            damage: Damage::new(),
            transition: None,
            animator,
            clipboard: Vec::new(),
            seat: None,
            invitation: None,
            confined: None,
            raw: (mode.width as i32 / 2, mode.height as i32 / 2),
            layouts: Layouts::default(),
            rest: Rest::default(),
            resizer: None,
            carried: None,
            dropped: None,
        })
    }

    pub const fn size(&self) -> Size {
        self.size
    }

    fn bounds(&self) -> Rect {
        Rect::sized(self.size.width, self.size.height)
    }

    fn largest_screen(&self) -> u64 {
        let presets = self.screen.iter().flat_map(|screen| &screen.presets);
        let offered = presets.map(|preset| Rect::sized(preset.width, preset.height).area());
        let native = Rect::sized(self.native.width, self.native.height).area();
        offered.fold(native.max(self.bounds().area()), u64::max)
    }

    fn activate(&self) -> Result<Screen, &'static str> {
        let client = gpu::Client::connect(self.gpu).map_err(|_| "cannot reach the gpu")?;
        let canvas = Canvas::open(client).map_err(|e| {
            println!("hxdisplay: attach: {e:?}");
            "cannot attach to the screen"
        })?;
        let swap = self.swap;
        let mut background = Vec::new();
        background
            .try_reserve_exact(canvas.len())
            .map_err(|_| "no memory for the background")?;
        background.extend(canvas.iter().map(|&p| {
            let c = Color(p | 0xff00_0000);
            match swap {
                true => c.swap_red_blue().0,
                false => c.0,
            }
        }));
        canvas.present().map_err(|_| "cannot present")?;
        let _ = self.input.grab();
        let presets = canvas.presets().collect();
        Ok(Screen {
            canvas,
            background,
            presets,
            fit: None,
        })
    }

    fn update_activation(&mut self) {
        match (self.stack.is_empty() && self.away.is_empty(), self.screen.is_some()) {
            (false, false) => match self.activate() {
                Ok(screen) => {
                    self.screen = Some(screen);
                    self.transition = Some(hxrt::time::monotonic_ns());
                    self.animator.signal();
                }
                Err(e) => println!("hxdisplay: {e}"),
            },
            (true, true) => {
                self.screen = None;
                self.transition = None;
                self.forget_effects();
                self.adopt(self.native);
                self.damage.clear();
                let _ = self.input.release();
                self.buttons = 0;
                println!("hxdisplay: gave the screen back");
            }
            _ => {}
        }
    }

    fn adopt(&mut self, size: Size) {
        let along = |at: i32, old: u32, new: u32| {
            (i64::from(at) * i64::from(new) / i64::from(old.max(1))).clamp(0, i64::from(new.max(1)) - 1) as i32
        };
        self.cursor = (
            along(self.cursor.0, self.size.width, size.width),
            along(self.cursor.1, self.size.height, size.height),
        );
        self.raw = self.cursor;
        self.size = size;
    }

    fn resolution(&self, index: u32) -> Result<Option<Size>, Error> {
        let screen = self.screen.as_ref().ok_or(Error::NoScreen)?;
        let preset = usize::try_from(index).ok().and_then(|index| screen.presets.get(index));
        Ok(preset.map(|preset| Size {
            width: preset.width,
            height: preset.height,
        }))
    }

    fn set_resolution(&mut self, badge: usize, size: Size) -> Result<(), Error> {
        if ![self.manager_session(), self.focus_owner(), self.resizer].contains(&Some(badge)) {
            return Err(Error::NotPermitted);
        }
        if size == self.size {
            return Ok(());
        }
        let native = self.native;
        let screen = self.screen.as_mut().ok_or(Error::NoScreen)?;
        let preset = screen
            .presets
            .iter()
            .find(|p| (p.width, p.height) == (size.width, size.height))
            .ok_or(Error::BadSize)?;
        let fit = match preset.is_stretched {
            true => Fit::new((size.width, size.height), (native.width, native.height)),
            false => None,
        };
        let mut background = Vec::new();
        let count = size.width as usize * size.height as usize;
        background.try_reserve_exact(count).map_err(|_| Error::NoMemory)?;
        background.resize(count, Color::BLACK.0);
        let resized = screen.canvas.resize(size.width, size.height);
        if !screen.canvas.is_mapped() {
            println!("hxdisplay: lost the screen: {resized:?}");
            self.screen = None;
            self.transition = None;
            self.forget_effects();
            self.adopt(native);
            self.update_activation();
            self.tell_everyone(SCREEN);
            return Err(Error::NoMemory);
        }
        if let Err(e) = resized {
            println!("hxdisplay: the resolution stays as it is: {e:?}");
            return Err(Error::NoMemory);
        }
        (screen.background, screen.fit) = (background, fit);
        self.transition = None;
        self.forget_effects();
        self.close_switcher();
        self.replace_outline(None);
        self.adopt(size);
        self.damage.clear();
        self.damage.add(self.bounds());
        self.resizer = Some(badge);
        self.tell_everyone(SCREEN);
        println!("hxdisplay: the screen is {}x{}", size.width, size.height);
        self.compose();
        Ok(())
    }

    fn tell_everyone(&mut self, kind: u8) {
        let surfaces: Vec<u32> = self.surfaces.keys().copied().collect();
        for surface in surfaces {
            self.send(surface, kind, 0, 0);
        }
    }

    pub fn compose(&mut self) {
        if self.transition.is_some() {
            return;
        }
        let shape = match self.overview {
            Some(_) => CURSOR_DEFAULT,
            None => self
                .hover
                .and_then(|h| self.surfaces.get(&h))
                .map_or(CURSOR_DEFAULT, |s| s.cursor),
        };
        let damage = core::mem::take(&mut self.damage);
        for &area in damage.rects() {
            self.paint(area, Some(shape), OPAQUE);
        }
    }

    fn paint(&mut self, area: Rect, pointer: Option<u8>, alpha: u32) {
        let Size { width, height } = self.size;
        let bounds = self.bounds();
        let area = area.intersect(&bounds);
        let Some(screen) = self.screen.as_mut().filter(|_| !area.is_empty()) else {
            return;
        };
        let Ok(background) = Image::new(&screen.background, width, height, width as usize) else {
            return;
        };
        let Ok(mut target) = ImageMut::new(&mut screen.canvas, width, height, width as usize) else {
            return;
        };
        let is_label = |id: &u32| {
            let stays = |s: &Surface| s.layer == LAYER_OVERLAY || s.reserved.is_some();
            self.surfaces.get(id).is_some_and(stays)
        };
        let is_above = |id: &u32| {
            let is_whole = self.slide.as_ref().is_some_and(|slide| slide.area == bounds);
            let floats = |s: &Surface| s.layer > LAYER_NORMAL && (s.reserved.is_none() || is_whole);
            self.slide.as_ref().is_some_and(|slide| slide.kept.contains(id))
                || self.surfaces.get(id).is_some_and(floats)
        };
        let chosen = |wanted: &dyn Fn(&u32) -> bool| -> Vec<u32> {
            self.stack.iter().copied().filter(|id| wanted(id)).collect()
        };
        let raised = match (&self.overview, &self.slide) {
            (Some(_), _) => chosen(&is_label),
            (None, Some(_)) => chosen(&is_above),
            (None, None) => Vec::new(),
        };
        let scene = |stack| Scene {
            surfaces: &self.surfaces,
            stack,
            acts: &self.acts,
            clock: self.clock,
        };
        let (everything, raised) = (scene(&self.stack), scene(&raised));
        let accent = Color(self.effects.accent);
        let paint = |target: &mut ImageMut| {
            let band = target.clip();
            match (&self.overview, &self.slide) {
                (Some(overview), _) => {
                    overview.draw(target, &self.surfaces, accent, band, self.clock);
                    raised.draw(target, None, band);
                }
                (None, Some(slide)) => {
                    if slide.area.intersect(&band) != band {
                        everything.draw(target, Some(&background), band);
                    }
                    slide.draw(target, band, self.clock);
                    raised.draw(target, None, band);
                }
                (None, None) => everything.draw(target, Some(&background), band),
            }
            if let (Some((_, frame)), Some(_)) = (self.outline, pointer) {
                outline::draw(target, frame, band);
            }
            if let Some(shape) = pointer {
                cursor::draw(target, shape, self.cursor.0, self.cursor.1, band);
            }
            match (alpha == OPAQUE, self.swap) {
                (true, false) => {}
                (true, true) => target.map(band, Color::swap_red_blue),
                (false, false) => target.map(band, |c| c.fade(alpha)),
                (false, true) => target.map(band, |c| c.fade(alpha).swap_red_blue()),
            }
        };
        target.set_clip(area);
        self.crew.each(&mut target.strips(BAND_ROWS), paint);
        let _ = screen
            .canvas
            .flush_rect(area.x as u32, area.y as u32, area.width, area.height);
    }

    pub fn animate(&mut self) -> bool {
        match self.transition {
            Some(started) => self.take_over(started),
            None => self.advance(),
        }
    }

    fn take_over(&mut self, started: u64) -> bool {
        let full = self.bounds();
        match phase(hxrt::time::monotonic_ns().saturating_sub(started)) {
            Phase::Darken(alpha) => {
                let shown = core::mem::take(&mut self.stack);
                self.paint(full, None, alpha);
                self.stack = shown;
            }
            Phase::Reveal(alpha) => self.paint(full, None, alpha),
            Phase::Done => {
                self.transition = None;
                self.damage.add(full);
                self.compose();
                println!("hxdisplay: took the screen");
                return false;
            }
        }
        true
    }

    fn advance(&mut self) -> bool {
        self.clock = hxrt::time::monotonic_ns();
        let clock = self.clock;
        for act in &self.acts {
            if let Some(area) = act.bounds(&self.surfaces) {
                self.damage.add(area);
            }
        }
        self.acts.retain(|act| !act.effect.is_over(clock));
        if let Some(slide) = &self.slide {
            self.damage.add(slide.area);
            if slide.is_over(clock) {
                self.slide = None;
            }
        }
        self.advance_overview();
        self.fill_cards();
        self.compose();
        !self.acts.is_empty() || self.slide.is_some() || self.overview.as_ref().is_some_and(Overview::is_moving)
    }

    fn advance_overview(&mut self) {
        let Some(overview) = &mut self.overview else {
            return;
        };
        let before = overview.marked();
        if let Some(changed) = overview.advance(self.clock) {
            self.damage.add(changed);
        }
        let is_turned = overview.marked() != before;
        if overview.is_closed(self.clock) {
            self.end_overview();
        }
        if is_turned {
            self.tell_manager(DESKTOP);
        }
    }

    fn end_overview(&mut self) {
        self.overview = None;
        self.asked = None;
        self.damage.add(self.bounds());
        self.tell_manager(DESKTOP);
    }

    fn forget_effects(&mut self) {
        self.acts.clear();
        self.slide = None;
        if self.overview.is_some() {
            self.end_overview();
        }
    }

    fn wake_animator(&mut self) {
        self.clock = hxrt::time::monotonic_ns();
        self.animator.signal();
    }

    fn drop_act(&mut self, surface: u32) {
        let dropped = self.acts.iter().filter(|act| act.surface == surface);
        for area in dropped.filter_map(|act| act.bounds(&self.surfaces)) {
            self.damage.add(area);
        }
        self.acts.retain(|act| act.surface != surface);
    }

    fn begin(&mut self, surface: u32, change: Change) {
        self.drop_act(surface);
        let is_calm = self.style == Style::None || self.screen.is_none() || self.transition.is_some();
        if is_calm || self.slide.is_some() || self.overview.is_some() {
            return;
        }
        let Some(s) = self.surfaces.get(&surface) else {
            return;
        };
        let is_moving = match s.layer {
            LAYER_NORMAL => true,
            LAYER_PANEL => s.reserved.is_none(),
            _ => false,
        };
        if !is_moving {
            return;
        }
        let area = s.area();
        let middle = area.y + area.height as i32 / 2;
        let is_from_below = s.layer == LAYER_NORMAL || middle > self.size.height as i32 / 2;
        let under = self.stack.iter().position(|&id| id == surface);
        let act = Act {
            surface,
            ghost: None,
            above: under
                .and_then(|at| at.checked_sub(1))
                .and_then(|at| self.stack.get(at).copied()),
            effect: Effect {
                change,
                style: self.style,
                is_from_below,
                started: hxrt::time::monotonic_ns(),
            },
        };
        self.acts.push(act);
        self.wake_animator();
    }

    fn send(&mut self, surface: u32, kind: u8, code: u16, value: u32) {
        let Some(s) = self.surfaces.get(&surface) else {
            return;
        };
        let at = (self.cursor.0 - s.x, self.cursor.1 - s.y);
        self.push(surface, kind, at, code, value);
    }

    fn push(&mut self, surface: u32, kind: u8, (x, y): (i32, i32), code: u16, value: u32) {
        let Some(owner) = self.surfaces.get(&surface).map(|s| s.owner) else {
            return;
        };
        let event = Event {
            kind,
            surface,
            x,
            y,
            code,
            value,
        };
        if let Some(session) = self.sessions.get_mut(&owner) {
            session.push(event);
        }
    }

    fn active_confinement(&self) -> Option<(u32, u8, Rect)> {
        let (surface, mode) = self.confined?;
        if self.focus != Some(surface) {
            return None;
        }
        let area = self.surfaces.get(&surface)?.area();
        Some((surface, mode, area))
    }

    fn set_confinement(&mut self, badge: usize, surface: u32, mode: u8) -> Result<(), Error> {
        if !matches!(mode, CONFINE_NONE | CONFINE_LOCK | CONFINE_AREA) {
            return Err(Error::BadConfinement);
        }
        self.owned(badge, surface)?;
        self.confined = match mode {
            CONFINE_NONE if self.confined.is_some_and(|(s, _)| s != surface) => self.confined,
            CONFINE_NONE => None,
            _ => Some((surface, mode)),
        };
        Ok(())
    }

    fn surface_at(&self, x: i32, y: i32) -> Option<u32> {
        self.stack.iter().rev().copied().find(|id| {
            self.surfaces
                .get(id)
                .is_some_and(|s| s.layer != LAYER_OVERLAY && s.area().contains(x, y))
        })
    }

    fn set_focus(&mut self, surface: Option<u32>) {
        if self.focus == surface {
            return;
        }
        if [self.focus, surface].iter().flatten().any(|&s| self.is_toplevel(s)) {
            self.windows_changed();
        }
        if let Some(old) = self.focus {
            self.send(old, FOCUS_OUT, 0, 0);
        }
        self.focus = surface;
        if let Some(new) = surface {
            self.focused_before.retain(|&s| s != new);
            self.focused_before.push(new);
            self.send(new, FOCUS_IN, 0, 0);
        }
    }

    fn arrange(&mut self) {
        let (stack, filling) = arranged(core::mem::take(&mut self.stack), &self.surfaces);
        self.stack = stack;
        if core::mem::replace(&mut self.filling, filling) != filling {
            let docks = self.stack.iter().filter_map(|id| self.surfaces.get(id));
            for dock in docks.filter(|s| s.reserved.is_some()) {
                self.damage.add(dock.area());
            }
        }
    }

    fn previous_focus(&self) -> Option<u32> {
        let shown = |s: &&u32| self.stack.contains(s);
        self.focused_before
            .iter()
            .rev()
            .find(shown)
            .or(self.stack.last())
            .copied()
    }

    fn layer_of(&self, surface: u32) -> u8 {
        self.surfaces.get(&surface).map_or(LAYER_NORMAL, |s| s.layer)
    }

    fn raise(&mut self, surface: u32) {
        let before = self.stack.clone();
        self.stack.retain(|&s| s != surface);
        self.stack.push(surface);
        self.arrange();
        if self.stack != before
            && let Some(s) = self.surfaces.get(&surface)
        {
            self.damage.add(s.area());
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        if key.action != hxproto::input::RELEASED {
            self.invitation.take_if(|i| i.guest == Guest::Anyone);
            if self.wake_screen() {
                return;
            }
        }
        if let Some(manager) = self.manager.filter(|_| is_special(key.code)) {
            if key.action != hxproto::input::RELEASED {
                self.send(manager, SPECIAL_KEY, key.code, u32::from(key.action));
            }
            return;
        }
        if self.manager.is_some() {
            let mode = match (&self.overview, &self.switcher) {
                (Some(_), _) => Mode::Overview,
                (None, Some(_)) => Mode::Switcher,
                (None, None) => Mode::Plain,
            };
            let answer = self.shortcuts.key(key.code, key.action, mode);
            if let Some(wish) = answer.wish {
                self.grant(wish);
            }
            if answer.is_swallowed {
                let _ = self.layouts.key(key.code, key.action);
                return;
            }
        }
        let pass = self.layouts.key(key.code, key.action);
        if matches!(pass, Pass::On | Pass::OnAndSwitch)
            && let Some(focus) = self.focus
            && let Some(owner) = self.owner_of(Some(focus))
            && let Some(session) = self.sessions.get_mut(&owner)
        {
            session.push(Event::key(focus, key.code, key.action, self.layouts.current()));
        }
        if matches!(pass, Pass::OnAndSwitch | Pass::SwallowAndSwitch) && self.layouts.advance() {
            self.tell_manager(LAYOUT);
        }
    }

    pub fn pointer(&mut self, event: PointerEvent) {
        if self.screen.is_none() {
            return;
        }
        self.wake_screen();
        let Some(event) = self.pointers.adjust(event) else {
            return;
        };
        if event.touch & TOUCH_SWIPE != 0 {
            return self.swipe(&event);
        }
        if event.buttons != 0 || event.wheel != 0 {
            self.shortcuts.spoil_tap();
        }
        let old = self.cursor;
        let (width, height) = (self.size.width, self.size.height);
        let delta = match event.absolute {
            true => {
                let fit = self.screen.as_ref().and_then(|screen| screen.fit.as_ref());
                let raw = match fit {
                    Some(fit) => fit.point((scale(event.x, self.native.width), scale(event.y, self.native.height))),
                    None => (scale(event.x, width), scale(event.y, height)),
                };
                let moved = (raw.0 - self.raw.0, raw.1 - self.raw.1);
                self.raw = raw;
                moved
            }
            false => (event.x, event.y),
        };
        let free = match event.absolute {
            true => self.raw,
            false => (
                old.0.saturating_add(delta.0).clamp(0, width as i32 - 1),
                old.1.saturating_add(delta.1).clamp(0, height as i32 - 1),
            ),
        };
        let confinement = self.active_confinement();
        let position = match confinement {
            Some((_, CONFINE_LOCK, _)) => old,
            Some((_, _, area)) if !area.is_empty() => (
                free.0.clamp(area.x, area.x + area.width as i32 - 1),
                free.1.clamp(area.y, area.y + area.height as i32 - 1),
            ),
            _ => free,
        };
        let relative_to = confinement
            .map(|(s, _, _)| s)
            .or(self.held_on)
            .or(self.surface_at(old.0, old.1));
        if let (Some(s), true) = (relative_to, delta != (0, 0)) {
            self.push(s, RELATIVE, delta, 0, 0);
        }
        let moved = position != old;
        if moved {
            self.damage.add(cursor::area(old.0, old.1));
            self.damage.add(cursor::area(position.0, position.1));
            self.cursor = position;
        }
        if self.overview.is_some() {
            return self.point_overview(&event);
        }
        let under = self.surface_at(position.0, position.1);
        let target = match self.buttons {
            0 => under,
            _ => self.held_on,
        };
        if target != self.hover {
            self.damage.add(cursor::area(position.0, position.1));
            if let Some(left) = self.hover {
                self.send(left, LEAVE, 0, 0);
            }
            if let Some(entered) = target {
                self.send(entered, ENTER, 0, 0);
            }
            self.hover = target;
        }
        if let (true, Some(t)) = (moved, target) {
            self.send(t, MOTION, 0, 0);
            self.steer_carried();
        }
        if event.buttons != self.buttons {
            if self.buttons == 0 {
                self.held_on = under;
                if let Some(s) = under {
                    self.raise(s);
                }
                self.set_focus(under.or(self.focus));
            }
            if event.buttons == 0 {
                self.drop_carried();
            }
            if let Some(t) = self.held_on {
                self.send(t, BUTTONS, 0, u32::from(event.buttons));
            }
            self.buttons = event.buttons;
            if event.buttons == 0 {
                self.held_on = None;
            }
        }
        if let (true, Some(t)) = (event.wheel != 0, under) {
            self.send(t, WHEEL, self.pointers.wheel_code(), event.wheel as u32);
        }
        if let Some(t) = under {
            self.scroll(t, &event);
        }
    }

    fn scroll(&mut self, surface: u32, event: &PointerEvent) {
        let fits = |value: i32| value.clamp(i16::MIN.into(), i16::MAX.into());
        let (x, y) = (fits(event.scroll_x), fits(event.scroll_y));
        let steps = [
            (event.touch & TOUCH_BEGAN != 0, SCROLL_TOUCHED),
            ((x, y) != (0, 0), SCROLL_MOVED),
            (event.touch & TOUCH_ENDED != 0, SCROLL_RELEASED),
        ];
        for (_, phase) in steps.into_iter().filter(|(is_on, _)| *is_on) {
            let value = if phase == SCROLL_MOVED {
                Event::packed_scroll(x, y)
            } else {
                0
            };
            self.send(surface, SCROLL, self.pointers.scroll_code(phase), value);
        }
    }

    fn swipe(&mut self, event: &PointerEvent) {
        let now = hxrt::time::monotonic_ns();
        if event.touch & TOUCH_ENDED != 0 {
            return self.end_swipe(now);
        }
        if event.touch & TOUCH_BEGAN != 0 {
            let openness = match &mut self.overview {
                Some(overview) if overview.is_carrying() => return,
                Some(overview) if self.style != Style::None => overview.grab(now),
                Some(_) => WHOLE,
                None => 0,
            };
            self.swipe = Some(Swipe::new(openness, now));
        }
        let Some(swipe) = &mut self.swipe else {
            return;
        };
        let openness = swipe.climb(event.scroll_y, now);
        if self.style == Style::None {
            return;
        }
        if self.overview.is_none() && openness > 0 {
            self.open_overview();
            match &mut self.overview {
                Some(overview) => overview.grab(now),
                None => return self.swipe = None,
            };
            self.tell_manager(DESKTOP);
        }
        if let Some(overview) = &mut self.overview {
            overview.pull(openness, now);
            self.animator.signal();
        }
    }

    fn end_swipe(&mut self, now: u64) {
        let Some(swipe) = self.swipe.take() else {
            return;
        };
        let is_calm = self.style == Style::None;
        match (&mut self.overview, swipe.opens(now)) {
            (Some(overview), true) if overview.is_pulled() => overview.open_up(now),
            (Some(overview), false) if is_calm || overview.is_pulled() => {
                let marked = overview.marked();
                self.leave_overview(Some(marked), None);
            }
            (None, true) if is_calm => {
                self.open_overview();
                self.tell_manager(DESKTOP);
            }
            _ => return,
        }
        self.wake_animator();
    }

    fn point_overview(&mut self, event: &PointerEvent) {
        let (was_held, is_held) = (self.buttons != 0, event.buttons != 0);
        self.buttons = event.buttons;
        let (x, y) = self.cursor;
        let now = hxrt::time::monotonic_ns();
        let surfaces = &self.surfaces;
        let Some(overview) = self.overview.as_mut().filter(|o| !o.is_closing()) else {
            return;
        };
        let before = overview.marked();
        if event.wheel != 0 {
            overview.step(event.wheel < 0, now);
        }
        if event.scroll_x != 0 || event.scroll_y != 0 {
            let is_sideways = event.scroll_x.abs() > event.scroll_y.abs();
            overview.drag(if is_sideways { event.scroll_x } else { event.scroll_y });
            self.damage.add(overview.strip());
        }
        if event.touch & TOUCH_ENDED != 0 {
            overview.let_go(now);
        }
        if is_held && !was_held {
            overview.press(x, y, now);
        }
        let was_carrying = overview.is_carrying();
        if is_held && let Some(changed) = overview.carry(x, y, surfaces, now) {
            self.damage.add(changed);
        }
        let released = match was_held && !is_held {
            true => overview.release((x, y), surfaces, now),
            false => Release::Nothing,
        };
        let is_repointed = self.effects.lifts_windows && !is_held && !was_held && overview.point(x, y, surfaces, now);
        let has_changed = overview.marked() != before || is_repointed || overview.is_carrying() != was_carrying;
        if has_changed {
            self.damage.add(overview.strip());
            self.tell_manager(DESKTOP);
        }
        match released {
            Release::Nothing => {}
            Release::Chosen { card, window } => self.leave_overview(card.map(|card| card as u8), window),
            Release::Dropped { window, card } => {
                self.damage.add(self.bounds());
                self.send_to(window, card as u8);
            }
            Release::Closed(window) => {
                self.asked = self.owner_of(Some(window)).map(|owner| (owner, window));
                self.send(window, CLOSE_ASKED, 0, 1);
            }
        }
        if self.overview.as_ref().is_some_and(Overview::is_moving) {
            self.wake_animator();
        }
    }

    fn companions(&self, window: u32) -> Vec<u32> {
        let owner = self.owner_of(Some(window));
        let goes = |id: &u32| {
            let is_dialog = self.surfaces.get(id).is_some_and(|s| s.title.is_empty());
            *id == window || (is_dialog && self.owner_of(Some(*id)) == owner)
        };
        self.windows_on(self.desktop_of(window))
            .into_iter()
            .filter(goes)
            .collect()
    }

    fn send_to(&mut self, window: u32, desktop: u8) {
        if !self.surfaces.contains_key(&window) || desktop == self.desktop_of(window) {
            return;
        }
        let group = self.companions(window);
        self.stack.retain(|id| !group.contains(id));
        self.away.retain(|id| !group.contains(id));
        let listed = match desktop == self.desktop {
            true => &mut self.stack,
            false => &mut self.away,
        };
        listed.extend(&group);
        for id in group.iter().chain([&window]) {
            if let Some(s) = self.surfaces.get_mut(id) {
                s.desktop = desktop;
            }
        }
        self.focused_before.retain(|id| *id != window);
        self.focused_before.push(window);
        self.arrange();
        self.refocus();
        self.tell_manager(DESKTOP);
        self.windows_changed();
        println!("hxdisplay: window goes to desktop {}", desktop + 1);
    }

    fn refocus(&mut self) {
        let on_desktop = |id: &&u32| self.stack.contains(id) && self.is_tied(**id);
        let backdrop = || self.stack.iter().find(|id| self.layer_of(**id) == LAYER_BACKGROUND);
        let focus = self.focused_before.iter().rev().find(on_desktop).or_else(backdrop);
        self.set_focus(focus.copied());
    }

    fn grant(&mut self, wish: Wish) {
        let is_open = self.overview.is_some();
        let is_leaving = self.overview.as_ref().is_some_and(Overview::is_closing);
        match wish {
            Wish::Visit(desktop) if is_open && !is_leaving => self.close_overview(Some(desktop)),
            Wish::Visit(desktop) => {
                if is_leaving {
                    self.end_overview();
                }
                self.visit(desktop, &[]);
            }
            Wish::Carry(desktop) => self.carry(desktop),
            Wish::Next | Wish::Previous => {
                let is_forward = wish == Wish::Next;
                match &mut self.overview {
                    Some(overview) if !overview.is_closing() => {
                        overview.step(is_forward, hxrt::time::monotonic_ns());
                    }
                    Some(_) => return,
                    None => self.open_overview(),
                }
                self.tell_manager(DESKTOP);
                self.wake_animator();
            }
            Wish::Switch { is_forward } => self.step_switcher(is_forward),
            Wish::TakeWindow => {
                let switcher = self.close_switcher();
                let chosen = switcher.and_then(|s| s.windows.get(s.marked).copied());
                if let Some(chosen) = chosen {
                    self.bring(chosen);
                }
            }
            Wish::KeepWindow => {
                self.close_switcher();
            }
            Wish::Accept => self.accept_marked(),
            Wish::Cancel => {
                let now = hxrt::time::monotonic_ns();
                match self.overview.as_mut().filter(|o| o.is_carrying()) {
                    Some(overview) => {
                        overview.put_back(&self.surfaces, now);
                        self.damage.add(self.bounds());
                        self.tell_manager(DESKTOP);
                        self.wake_animator();
                    }
                    None => self.close_overview(None),
                }
            }
            Wish::Close => {
                if let Some(focused) = self.focus.filter(|&f| self.layer_of(f) == LAYER_NORMAL) {
                    self.send(focused, CLOSE_ASKED, 0, 1);
                }
            }
            Wish::Menu => {
                if let Some(manager) = self.manager {
                    self.send(manager, SPECIAL_KEY, LOGO, u32::from(PRESSED));
                }
            }
            Wish::LetGo => {
                let now = hxrt::time::monotonic_ns();
                if self.overview.as_ref().is_some_and(|o| !o.stays_open(now)) {
                    self.accept_marked();
                }
            }
        }
    }

    fn switchable(&self) -> Vec<u32> {
        let is_listed = |id: &u32| {
            let is_near = self.effects.switches_everywhere || self.desktop_of(*id) == self.desktop;
            is_near && self.is_toplevel(*id) && self.is_tied(*id)
        };
        let recent = self.focused_before.iter().rev();
        let never_focused = self.surfaces.keys().filter(|id| !self.focused_before.contains(id));
        recent.chain(never_focused).copied().filter(is_listed).collect()
    }

    fn step_switcher(&mut self, is_forward: bool) {
        let mut switcher = self.switcher.take().unwrap_or_else(|| {
            let windows = self.switchable();
            let is_away = self.active_toplevel().is_none() || self.active_toplevel() != windows.first().copied();
            let before_first = windows.len().saturating_sub(1);
            Switcher {
                marked: if is_away && is_forward { before_first } else { 0 },
                windows,
            }
        });
        let count = switcher.windows.len();
        if count == 0 {
            return;
        }
        let step = if is_forward { 1 } else { count - 1 };
        switcher.marked = (switcher.marked + step) % count;
        let marked = switcher.windows[switcher.marked];
        self.switcher = Some(switcher);
        self.tell_switch(marked);
    }

    fn tell_switch(&mut self, marked: u32) {
        if let Some(manager) = self.manager {
            self.send(manager, SWITCH, 0, marked);
        }
    }

    fn close_switcher(&mut self) -> Option<Switcher> {
        let closed = self.switcher.take()?;
        self.tell_switch(0);
        Some(closed)
    }

    fn candidate(&self, badge: usize, index: u32) -> Result<Option<u32>, Error> {
        self.require_manager(badge)?;
        let windows = self.switcher.as_ref().map(|s| &s.windows);
        Ok(windows.and_then(|w| w.get(index as usize)).copied())
    }

    fn bring(&mut self, surface: u32) {
        if self.active_toplevel() == Some(surface) || !self.is_toplevel(surface) {
            return;
        }
        let Some(owner) = self.owner_of(Some(surface)) else {
            return;
        };
        self.visit(self.desktop_of(surface), &[]);
        if let Err(e) = self.set_visible(owner, surface, true, true) {
            println!("hxdisplay: cannot bring a window: {e:?}");
        }
        self.compose();
    }

    fn accept_marked(&mut self) {
        let marked = self.overview.as_ref().map(Overview::marked);
        self.close_overview(marked);
    }

    fn is_tied(&self, surface: u32) -> bool {
        self.layer_of(surface) == LAYER_NORMAL
    }

    fn desktop_of(&self, surface: u32) -> u8 {
        self.surfaces.get(&surface).map_or(self.desktop, |s| s.desktop)
    }

    fn windows_on(&self, desktop: u8) -> Vec<u32> {
        let listed = if desktop == self.desktop {
            &self.stack
        } else {
            &self.away
        };
        let is_there = |id: &u32| self.is_tied(*id) && self.desktop_of(*id) == desktop;
        listed.iter().copied().filter(is_there).collect()
    }

    fn sliding(&mut self, carried: &[u32]) -> Option<Slide> {
        if self.style == Style::None || self.overview.is_some() || self.screen.is_none() || self.transition.is_some() {
            return None;
        }
        if let Some(slide) = self.slide.take().filter(|_| carried.is_empty()) {
            return Some(slide);
        }
        let area = match self.filling {
            Some(_) => self.bounds(),
            None => {
                let work = self.work_area();
                Rect::new(work.x, work.y, work.width, work.height)
            }
        };
        let pixels = self.view_of(self.desktop, carried)?;
        Some(Slide::new(area, self.desktop, pixels, hxrt::time::monotonic_ns()))
    }

    fn view_of(&self, desktop: u8, without: &[u32]) -> Option<Vec<u32>> {
        let mut pixels = self.blank()?;
        self.picture_of(desktop, without, &mut pixels);
        Some(pixels)
    }

    fn visit(&mut self, desktop: u8, carried: &[u32]) {
        if desktop == self.desktop || desktop >= self.effects.desktops {
            return;
        }
        let slide = self.sliding(carried);
        let entering: Vec<u32> = self.windows_on(desktop);
        let (leaving, kept): (Vec<u32>, Vec<u32>) = core::mem::take(&mut self.stack)
            .into_iter()
            .partition(|id| self.is_tied(*id) && !carried.contains(id));
        self.away.retain(|id| !entering.contains(id));
        self.away.extend(&leaving);
        self.stack = entering.iter().copied().chain(kept).collect();
        self.desktop = desktop;
        self.arrange();
        self.acts.clear();
        self.damage.add(self.bounds());
        self.slide = slide.and_then(|mut slide| {
            if !slide.has(desktop) {
                slide.add(desktop, self.view_of(desktop, carried)?);
            }
            slide.kept = carried.to_vec();
            slide.aim(desktop, hxrt::time::monotonic_ns());
            if self.filling.is_some() {
                slide.area = self.bounds();
            }
            Some(slide)
        });
        self.hover = None;
        self.held_on = None;
        self.refocus();
        self.tell_manager(DESKTOP);
        self.windows_changed();
        self.wake_animator();
        println!("hxdisplay: desktop {}", desktop + 1);
    }

    fn carry(&mut self, desktop: u8) {
        let Some(chosen) = self.focus.filter(|&f| self.is_tied(f) && self.stack.contains(&f)) else {
            return;
        };
        if self.overview.is_some() || desktop >= self.effects.desktops {
            return;
        }
        let carried = self.companions(chosen);
        for id in &carried {
            if let Some(s) = self.surfaces.get_mut(id) {
                s.desktop = desktop;
            }
        }
        self.visit(desktop, &carried);
    }

    fn blank(&self) -> Option<Vec<u32>> {
        let mut pixels = Vec::new();
        let count = self.size.width as usize * self.size.height as usize;
        pixels.try_reserve_exact(count).ok()?;
        pixels.resize(count, Color::BLACK.0);
        Some(pixels)
    }

    fn picture(&self, stack: &[u32], pixels: &mut [u32]) {
        let Size { width, height } = self.size;
        let Ok(mut target) = ImageMut::new(pixels, width, height, width as usize) else {
            return;
        };
        let background = self
            .screen
            .as_ref()
            .and_then(|s| Image::new(&s.background, width, height, width as usize).ok());
        let scene = Scene {
            surfaces: &self.surfaces,
            stack,
            acts: &[],
            clock: self.clock,
        };
        scene.draw(&mut target, background.as_ref(), self.bounds());
    }

    fn picture_of(&self, desktop: u8, without: &[u32], pixels: &mut [u32]) {
        let is_backdrop = |id: &u32| self.layer_of(*id) == LAYER_BACKGROUND;
        let mut shown: Vec<u32> = self.stack.iter().copied().filter(is_backdrop).collect();
        shown.extend(self.windows_on(desktop).iter().filter(|id| !without.contains(id)));
        self.picture(&arranged(shown, &self.surfaces).0, pixels);
    }

    fn overview_pictures(&self) -> Option<Pictures> {
        let Size { width, height } = self.size;
        let is_wallpaper = |id: &u32| self.layer_of(*id) == LAYER_BACKGROUND;
        let shown: Vec<u32> = self.stack.iter().copied().filter(is_wallpaper).collect();
        let mut wallpaper = self.blank()?;
        self.picture(&shown, &mut wallpaper);
        let card = card_area(self.size);
        let mut small = Vec::new();
        small.try_reserve_exact(card.area() as usize).ok()?;
        let image = Image::new(&wallpaper, width, height, width as usize).ok()?;
        hxdraw::shrink(&image, card.width, card.height, &mut small);
        let mut average = Vec::new();
        hxdraw::shrink(&image, 1, 1, &mut average);
        let backdrop = average
            .first()
            .map_or(Color::BLACK, |&c| Color::BLACK.mix(Color(c), DIMMED));
        Some(Pictures {
            wallpaper,
            small,
            backdrop,
        })
    }

    fn tiles_on(&self, desktop: u8) -> Vec<Tile> {
        let is_hidden = |id: &u32, s: &Surface| s.minimized && s.desktop == desktop && self.is_toplevel(*id);
        let hidden = self.surfaces.iter().filter(|(id, s)| is_hidden(id, s));
        let mut tiles: Vec<Tile> = hidden.map(|(&id, s)| Tile::new(id, s.area(), s.body(), true)).collect();
        for id in self.windows_on(desktop) {
            let Some(surface) = self.surfaces.get(&id).filter(|_| !tiles.iter().any(|t| t.window == id)) else {
                continue;
            };
            let is_parent = |t: &&mut Tile| !t.is_minimized && self.owner_of(Some(t.window)) == Some(surface.owner);
            match tiles
                .iter_mut()
                .rev()
                .find(is_parent)
                .filter(|_| surface.title.is_empty())
            {
                Some(parent) => parent.attach(id, surface.area()),
                None => tiles.push(Tile::new(id, surface.area(), surface.body(), false)),
            }
        }
        tiles
    }

    fn fill_card(&mut self, index: usize) {
        let tiles = self.tiles_on(index as u8);
        if let Some(overview) = &mut self.overview {
            overview.give(index, tiles, &self.surfaces);
        }
    }

    fn fill_cards(&mut self) {
        while let Some(index) = self.overview.as_ref().and_then(Overview::missing) {
            self.fill_card(index);
        }
    }

    fn open_overview(&mut self) {
        if self.effects.desktops < 2 || self.screen.is_none() || self.transition.is_some() || self.buttons != 0 {
            return;
        }
        self.acts.clear();
        self.slide = None;
        let Some(pictures) = self.overview_pictures() else {
            println!("hxdisplay: no memory to show the desktops");
            return;
        };
        self.overview = Some(Overview::new(
            self.size,
            self.effects.desktops.into(),
            pictures,
            self.desktop.into(),
            hxrt::time::monotonic_ns(),
            self.style != Style::None,
        ));
        self.fill_cards();
        if let Some(left) = self.hover.take() {
            self.send(left, LEAVE, 0, 0);
        }
        self.damage.add(self.bounds());
        println!("hxdisplay: showing {} desktops", self.effects.desktops);
    }

    fn close_overview(&mut self, chosen: Option<u8>) {
        self.leave_overview(chosen, None);
    }

    fn leave_overview(&mut self, chosen: Option<u8>, window: Option<u32>) {
        let chosen = chosen.unwrap_or(self.desktop);
        let now = hxrt::time::monotonic_ns();
        let Some(overview) = self.overview.as_mut().filter(|o| !o.is_closing()) else {
            return;
        };
        if chosen >= self.effects.desktops {
            return;
        }
        overview.put_back(&self.surfaces, now);
        if overview.lacks(chosen.into()) {
            self.fill_card(chosen.into());
        }
        self.visit(chosen, &[]);
        if let Some((window, owner)) = window.and_then(|w| Some((w, self.owner_of(Some(w))?)))
            && let Err(e) = self.set_visible(owner, window, true, true)
        {
            println!("hxdisplay: cannot bring a window: {e:?}");
        }
        match (&mut self.overview, self.style) {
            (Some(overview), style) if style != Style::None => {
                overview.close(chosen.into(), window, &self.surfaces, hxrt::time::monotonic_ns());
            }
            _ => self.end_overview(),
        }
        self.tell_manager(DESKTOP);
        self.wake_animator();
    }

    fn set_effects(&mut self, badge: usize, effects: Effects) -> Result<(), Error> {
        self.require_manager(badge)?;
        let style = Style::from_number(effects.motion).ok_or(Error::BadEffects)?;
        if !(1..=MAX_DESKTOPS).contains(&effects.desktops) {
            return Err(Error::BadEffects);
        }
        self.forget_effects();
        self.style = style;
        let last = effects.desktops - 1;
        let is_beyond = |s: &&mut Surface| s.desktop > last;
        if self.desktop > last {
            self.visit(last, &[]);
        }
        self.surfaces
            .values_mut()
            .filter(is_beyond)
            .for_each(|s| s.desktop = last);
        if self.desktop == last {
            let joined = self.windows_on_from_away(last);
            self.away.retain(|id| !joined.contains(id));
            self.stack.extend(joined);
            self.arrange();
            self.damage.add(self.bounds());
        }
        self.effects = effects;
        self.windows_changed();
        self.tell_manager(DESKTOP);
        self.compose();
        Ok(())
    }

    fn windows_on_from_away(&self, desktop: u8) -> Vec<u32> {
        let is_there = |id: &u32| self.desktop_of(*id) == desktop;
        self.away.iter().copied().filter(is_there).collect()
    }

    fn describe_desktops(&self) -> Desktops {
        let pointed = self
            .overview
            .as_ref()
            .filter(|o| !o.is_closing())
            .and_then(Overview::pointed);
        let (window, place) = pointed.unwrap_or_default();
        Desktops {
            count: self.effects.desktops,
            current: self.desktop,
            marked: self.overview.as_ref().map_or(self.desktop, Overview::marked),
            is_overview: self.overview.as_ref().is_some_and(|o| !o.is_closing()),
            pointed: window,
            spot_x: place.x + place.width as i32 / 2,
            spot_y: place.y + place.height as i32,
            corner_x: place.x + place.width as i32,
            corner_y: place.y,
        }
    }

    fn choose_desktop(&mut self, badge: usize, desktop: u8) -> Result<(), Error> {
        self.require_manager(badge)?;
        if desktop >= self.effects.desktops {
            return Err(Error::BadDesktop);
        }
        match self.overview {
            Some(_) => self.close_overview(Some(desktop)),
            None => self.visit(desktop, &[]),
        }
        self.compose();
        Ok(())
    }

    fn fill_screen(&mut self, badge: usize, surface: u32, is_filling: bool) -> Result<(), Error> {
        self.owned(badge, surface)?.is_filling = is_filling;
        self.arrange();
        self.compose();
        Ok(())
    }

    fn replace(&mut self, badge: usize, old: u32, new: u32) -> Result<(), Error> {
        if old == new || self.stack.contains(&new) || self.away.contains(&new) {
            return Err(Error::NoSurface);
        }
        self.owned(badge, new)?;
        let was = self.owned(badge, old)?;
        let before = was.area();
        let title = core::mem::take(&mut was.title);
        let taken = (
            was.layer,
            was.reserved,
            was.cursor,
            was.app,
            was.is_filling,
            was.desktop,
        );
        let is_minimized = core::mem::take(&mut was.minimized);
        let next = self.owned(badge, new)?;
        (
            next.layer,
            next.reserved,
            next.cursor,
            next.app,
            next.is_filling,
            next.desktop,
        ) = taken;
        (next.title, next.minimized) = (title, is_minimized);
        let after = next.area();
        let is_shown = self.stack.contains(&old);
        let places = self
            .stack
            .iter_mut()
            .chain(&mut self.away)
            .chain(&mut self.focused_before);
        places.filter(|id| **id == old).for_each(|id| *id = new);
        let holders = [&mut self.focus, &mut self.hover, &mut self.held_on, &mut self.manager];
        for holder in holders {
            if *holder == Some(old) {
                *holder = Some(new);
            }
        }
        self.drop_act(old);
        self.arrange();
        self.windows_changed();
        if is_shown {
            self.refresh_solid(new);
            if before != after {
                self.begin(new, Change::Morph(before));
            }
            self.damage.add(before);
            self.damage.add(after);
            self.compose();
        }
        Ok(())
    }

    fn refresh_solid(&mut self, surface: u32) {
        if let Some(s) = self.surfaces.get_mut(&surface)
            && s.layer == LAYER_BACKGROUND
        {
            s.is_solid = s.is_opaque(Rect::sized(s.width, s.height));
        }
    }

    fn session(&mut self, badge: usize) -> Result<&mut Session, Error> {
        self.sessions.get_mut(&badge).ok_or(Error::NoSession)
    }

    fn owned(&mut self, badge: usize, surface: u32) -> Result<&mut Surface, Error> {
        self.surfaces
            .get_mut(&surface)
            .filter(|s| s.owner == badge)
            .ok_or(Error::NoSurface)
    }

    fn admits(&self, lobby: usize) -> bool {
        role::is_superuser(lobby) || self.seat.is_some_and(|seat| role::user_of(lobby) == Some(seat))
    }

    fn assign_seat(&mut self, lobby: usize, user: u32) -> Result<(), Error> {
        if !role::is_superuser(lobby) || self.sessions.contains_key(&lobby) {
            return Err(Error::NotPermitted);
        }
        if self.seat.replace(user) != Some(user) {
            self.clipboard.clear();
            self.shell = ShellRight::default();
            let ended: Vec<usize> = self
                .sessions
                .iter()
                .filter(|(_, session)| !self.admits(session.lobby))
                .map(|(&badge, _)| badge)
                .collect();
            ended.into_iter().for_each(|badge| self.end_session(badge));
            println!("hxdisplay: the seat belongs to user {user}");
        }
        Ok(())
    }

    fn appoint_shell(&mut self, lobby: usize, process: u64) -> Result<(), Error> {
        if !role::is_superuser(lobby) || self.sessions.contains_key(&lobby) {
            return Err(Error::NotPermitted);
        }
        self.shell.appoint(process);
        let is_usurped = self
            .manager_session()
            .and_then(|badge| self.sessions.get(&badge))
            .is_some_and(|session| !self.shell.admits(session.lobby));
        if is_usurped {
            self.manager = None;
        }
        Ok(())
    }

    fn focus_owner(&self) -> Option<usize> {
        self.owner_of(self.focus)
    }

    fn owner_of(&self, surface: Option<u32>) -> Option<usize> {
        self.surfaces.get(&surface?).map(|s| s.owner)
    }

    fn invite(&mut self, badge: usize, process: u64) -> Result<(), Error> {
        self.session(badge)?;
        if self.focus_owner() != Some(badge) {
            return Err(Error::NotFocused);
        }
        self.invitation = Some(Invitation {
            guest: match process {
                ANYONE => Guest::Anyone,
                process => Guest::Process(role::process_tag(process)),
            },
            until: hxrt::time::monotonic_ns() + INVITATION_NS,
        });
        Ok(())
    }

    fn is_invited(&self, badge: usize) -> bool {
        let process = self.sessions.get(&badge).and_then(|s| role::process_of(s.lobby));
        self.invitation.as_ref().is_some_and(|i| {
            let is_guest = i.guest == Guest::Anyone || process.map(Guest::Process) == Some(i.guest);
            is_guest && hxrt::time::monotonic_ns() < i.until
        })
    }

    fn accept_invitation(&mut self, badge: usize) -> bool {
        let accepted = self.is_invited(badge);
        if accepted {
            self.invitation = None;
        }
        accepted
    }

    fn may_take_focus(&mut self, badge: usize) -> bool {
        let Some(holder) = self.focus_owner() else {
            return true;
        };
        holder == badge || self.manager_session() == Some(holder) || self.accept_invitation(badge)
    }

    fn may_cover(&self, badge: usize, layer: u8) -> bool {
        matches!(layer, LAYER_BACKGROUND | LAYER_NORMAL)
            || [self.manager_session(), self.focus_owner(), self.owner_of(self.hover)].contains(&Some(badge))
            || self.is_invited(badge)
    }

    fn open_session(&mut self, lobby: usize) -> Result<Cap, Error> {
        if self.sessions.contains_key(&lobby) || !self.admits(lobby) {
            return Err(Error::NotPermitted);
        }
        if self.sessions.len() >= MAX_SESSIONS {
            self.end_abandoned();
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(Error::TooManySessions);
        }
        let badge = SESSION_BASE + self.next_session;
        let cap = self.service.mint(SESSION_RIGHTS, badge).map_err(|_| Error::NoMemory)?;
        self.next_session += 1;
        self.sessions.insert(
            badge,
            Session {
                lobby,
                holder: Holder::new(cap.0),
                events: VecDeque::new(),
                watcher: None,
                pixels: 0,
                clip_draft: Vec::new(),
            },
        );
        Ok(Cap::Slot(cap.0))
    }

    fn wake_screen(&mut self) -> bool {
        let is_waking = self.rest.touch(hxrt::time::monotonic_ns()) == Touch::Wakes;
        if is_waking {
            self.rest_screen(false);
        }
        is_waking
    }

    fn rest_screen(&self, is_resting: bool) {
        if let Some(screen) = &self.screen
            && let Err(e) = screen.canvas.rest(is_resting)
        {
            println!("hxdisplay: the screen stays as it is: {e:?}");
        }
    }

    pub fn rest_when_idle(&mut self) {
        if self.screen.is_some() && self.rest.is_due(hxrt::time::monotonic_ns()) {
            self.rest_screen(true);
        }
    }

    pub fn end_abandoned(&mut self) {
        let gone = |(&badge, session): (&usize, &mut Session)| session.holder.is_gone().then_some(badge);
        let ended: Vec<usize> = self.sessions.iter_mut().filter_map(gone).collect();
        ended.into_iter().for_each(|badge| self.end_session(badge));
    }

    fn end_session(&mut self, badge: usize) {
        let owned: Vec<u32> = self
            .surfaces
            .iter()
            .filter(|(_, s)| s.owner == badge)
            .map(|(&id, _)| id)
            .collect();
        for surface in owned {
            let _ = self.destroy(badge, surface);
        }
        self.resizer.take_if(|resizer| *resizer == badge);
        self.dropped.take_if(|dropped| dropped.receiver == badge);
        if let Some(session) = self.sessions.remove(&badge) {
            if let Some(watcher) = session.watcher {
                let _ = space::destroy(watcher.0);
            }
            session.holder.revoke();
        }
    }

    fn create(&mut self, badge: usize, width: u32, height: u32) -> Result<u32, Error> {
        if !(1..=MAX_EDGE).contains(&width) || !(1..=MAX_EDGE).contains(&height) {
            return Err(Error::BadSize);
        }
        let budget = SCREENS_PER_SESSION * self.largest_screen();
        let owned = self.surfaces.values().filter(|s| s.owner == badge).count();
        let pixels = u64::from(width) * u64::from(height);
        if owned >= MAX_SURFACES || self.session(badge)?.pixels + pixels > budget {
            return Err(Error::TooManySurfaces);
        }
        let buffer = Buffer::new(&self.pool, pixels as usize).map_err(|e| {
            println!("hxdisplay: no memory for a {width}x{height} surface: {e:?}");
            Error::NoMemory
        })?;
        self.session(badge)?.pixels += pixels;
        let id = self.next_surface;
        self.next_surface = self.next_surface.wrapping_add(1).max(1);
        self.surfaces.insert(
            id,
            Surface {
                owner: badge,
                buffer,
                width,
                height,
                x: 0,
                y: 0,
                layer: LAYER_NORMAL,
                cursor: CURSOR_DEFAULT,
                reserved: None,
                is_filling: false,
                is_solid: false,
                desktop: 0,
                title: Vec::new(),
                app: Bytes::new(),
                minimized: false,
            },
        );
        Ok(id)
    }

    fn show(&mut self, badge: usize, surface: u32, visible: bool) -> Result<(), Error> {
        let layer = self.owned(badge, surface)?.layer;
        if visible && !self.may_cover(badge, layer) {
            return Err(Error::NotFocused);
        }
        let focusable = visible && self.may_take_focus(badge);
        self.set_visible(badge, surface, visible, focusable)
    }

    fn set_visible(&mut self, badge: usize, surface: u32, visible: bool, focusable: bool) -> Result<(), Error> {
        if visible && self.away.contains(&surface) {
            return Ok(());
        }
        if visible
            && let Some((_, window)) = self
                .asked
                .take_if(|(owner, asked)| *owner == badge && *asked != surface)
        {
            self.leave_overview(Some(self.desktop_of(window)), Some(window));
        }
        let was_shown = self.stack.contains(&surface);
        let desktop = self.desktop;
        let shown = self.owned(badge, surface)?;
        if visible {
            shown.desktop = desktop;
        }
        let area = shown.area();
        let listed = !shown.title.is_empty();
        shown.minimized = false;
        if listed {
            self.windows_changed();
        }
        match visible {
            true => {
                self.refresh_solid(surface);
                self.raise(surface);
                if !was_shown {
                    self.begin(surface, Change::Enter);
                }
                let takes_focus = match self.layer_of(surface) {
                    LAYER_OVERLAY => false,
                    LAYER_BACKGROUND => self.focus.is_none(),
                    _ => true,
                };
                if takes_focus && focusable {
                    self.set_focus(Some(surface));
                }
            }
            false => {
                if was_shown {
                    self.begin(surface, Change::Leave);
                }
                self.hide(surface);
            }
        }
        self.damage.add(area);
        self.update_activation();
        self.compose();
        Ok(())
    }

    fn hide(&mut self, surface: u32) {
        self.stack.retain(|&s| s != surface);
        self.away.retain(|&s| s != surface);
        self.arrange();
        if self.hover == Some(surface) {
            self.hover = None;
        }
        if self.held_on == Some(surface) {
            self.held_on = None;
        }
        self.forget_carried(surface);
        if let Some(carried) = &mut self.carried {
            carried.over.take_if(|over| *over == surface);
        }
        if self.focus == Some(surface) {
            self.focus = None;
            self.set_focus(self.previous_focus());
        }
    }

    fn set_outline(&mut self, badge: usize, surface: u32, frame: Rect) -> Result<(), Error> {
        self.owned(badge, surface)?;
        let shown = (!frame.is_empty()).then_some((surface, frame.held_within(FARTHEST)));
        self.replace_outline(shown);
        Ok(())
    }

    fn replace_outline(&mut self, shown: Option<(u32, Rect)>) {
        if self.outline == shown {
            return;
        }
        for (_, frame) in self.outline.iter().chain(shown.iter()) {
            outline::strips(*frame).into_iter().for_each(|s| self.damage.add(s));
        }
        self.outline = shown;
        self.compose();
    }

    fn destroy(&mut self, badge: usize, surface: u32) -> Result<(), Error> {
        let area = self.owned(badge, surface)?.area();
        if self.outline.is_some_and(|(owner, _)| owner == surface) {
            self.replace_outline(None);
        }
        if self.confined.is_some_and(|(owner, _)| owner == surface) {
            self.confined = None;
        }
        if self.is_toplevel(surface) {
            self.windows_changed();
        }
        if self.manager == Some(surface) {
            self.manager = None;
            self.layouts = Layouts::default();
            self.pointers = Pointers::default();
            self.forget_effects();
            self.release_desktops();
            self.switcher = None;
        }
        if self.stack.contains(&surface) {
            self.begin(surface, Change::Leave);
        }
        self.hide(surface);
        self.focused_before.retain(|&s| s != surface);
        if let Some(removed) = self.surfaces.remove(&surface) {
            if let Some(session) = self.sessions.get_mut(&badge) {
                session.pixels -= u64::from(removed.width) * u64::from(removed.height);
            }
            if let Some(act) = self.acts.iter_mut().find(|act| act.surface == surface) {
                act.ghost = Some(removed);
            }
        }
        self.damage.add(area);
        self.forget_tile(surface);
        self.update_activation();
        self.compose();
        Ok(())
    }

    fn forget_tile(&mut self, surface: u32) {
        let now = hxrt::time::monotonic_ns();
        let Some(overview) = &mut self.overview else {
            return;
        };
        if overview.forget(surface, &self.surfaces, now) {
            self.asked = None;
            self.damage.add(self.bounds());
            self.tell_manager(DESKTOP);
            self.wake_animator();
        }
    }

    fn release_desktops(&mut self) {
        self.effects = PLAIN_EFFECTS;
        self.style = Style::default();
        self.desktop = 0;
        self.surfaces.values_mut().for_each(|s| s.desktop = 0);
        let returned = core::mem::take(&mut self.away);
        self.stack.extend(returned);
        self.arrange();
    }

    fn set_layer(&mut self, badge: usize, surface: u32, layer: u8) -> Result<(), Error> {
        if !matches!(layer, LAYER_BACKGROUND | LAYER_NORMAL | LAYER_PANEL | LAYER_OVERLAY) {
            return Err(Error::BadLayer);
        }
        self.owned(badge, surface)?;
        if self.stack.contains(&surface) && !self.may_cover(badge, layer) {
            return Err(Error::NotFocused);
        }
        self.owned(badge, surface)?.layer = layer;
        if self.stack.contains(&surface) {
            self.raise(surface);
            self.compose();
        }
        Ok(())
    }

    fn reserve(&mut self, badge: usize, surface: u32, top: u32, bottom: u32) -> Result<(), Error> {
        let limit = self.size.height / 2;
        if top > limit || bottom > limit {
            return Err(Error::OutOfRange);
        }
        let margins = self.owned(badge, surface)?.reserved.get_or_insert_default();
        (margins.top, margins.bottom) = (top, bottom);
        self.arrange();
        Ok(())
    }

    fn reserve_sides(&mut self, badge: usize, surface: u32, left: u32, right: u32) -> Result<(), Error> {
        let limit = self.size.width / 2;
        if left > limit || right > limit {
            return Err(Error::OutOfRange);
        }
        let margins = self.owned(badge, surface)?.reserved.get_or_insert_default();
        (margins.left, margins.right) = (left, right);
        self.arrange();
        Ok(())
    }

    fn drag_write(&mut self, badge: usize, surface: u32, offset: u32, data: &[u8], last: bool) -> Result<(), Error> {
        self.owned(badge, surface)?;
        let ends = last && offset == 0 && data.is_empty();
        if ends {
            self.forget_carried(surface);
            return Ok(());
        }
        if self.held_on != Some(surface) || self.buttons == 0 {
            return Err(Error::NotPermitted);
        }
        let draft = &mut self.session(badge)?.clip_draft;
        extend(draft, offset, data, DRAG_MAX)?;
        if last {
            let data = core::mem::take(draft);
            self.forget_carried(surface);
            self.carried = Some(Carried {
                source: surface,
                data,
                over: None,
            });
            self.steer_carried();
        }
        Ok(())
    }

    fn forget_carried(&mut self, source: u32) {
        let carried = self.carried.take_if(|carried| carried.source == source);
        if let Some(over) = carried.and_then(|carried| carried.over) {
            self.send(over, DRAG_LEAVE, 0, 0);
        }
    }

    fn steer_carried(&mut self) {
        let under = self.surface_at(self.cursor.0, self.cursor.1);
        let Some(carried) = &mut self.carried else {
            return;
        };
        let source = carried.source;
        let over = under.filter(|&surface| surface != source);
        let before = core::mem::replace(&mut carried.over, over);
        if over.is_some() != before.is_some() {
            self.send(source, DRAG_AWAY, 0, over.is_some().into());
        }
        if let Some(left) = before.filter(|_| before != over) {
            self.send(left, DRAG_LEAVE, 0, 0);
        }
        if let Some(over) = over {
            self.send(over, DRAG_OVER, 0, 0);
        }
    }

    fn drop_carried(&mut self) {
        let Some(carried) = self.carried.take() else {
            return;
        };
        let receiver = carried.over.and_then(|over| Some((over, self.owner_of(Some(over))?)));
        if let Some((over, receiver)) = receiver {
            self.dropped = Some(Dropped {
                source: carried.source,
                receiver,
                data: carried.data,
            });
            self.send(over, DROP, 0, 0);
        }
    }

    fn drop_read(&self, badge: usize, offset: u32) -> Result<Bytes<CLIP_CHUNK>, Error> {
        let dropped = self.dropped.as_ref().filter(|dropped| dropped.receiver == badge);
        chunk_at(&dropped.ok_or(Error::NotPermitted)?.data, offset)
    }

    fn drop_done(&mut self, badge: usize) -> Result<(), Error> {
        let dropped = self.dropped.take_if(|dropped| dropped.receiver == badge);
        let source = dropped.ok_or(Error::NotPermitted)?.source;
        self.send(source, DRAG_DONE, 0, 0);
        Ok(())
    }

    fn set_cursor(&mut self, badge: usize, surface: u32, shape: u8) -> Result<(), Error> {
        if !cursor::known(shape) {
            return Err(Error::BadCursor);
        }
        let owned = self.owned(badge, surface)?;
        if owned.cursor != shape {
            owned.cursor = shape;
            if self.hover == Some(surface) {
                self.damage.add(cursor::area(self.cursor.0, self.cursor.1));
            }
        }
        Ok(())
    }

    fn clip_write(&mut self, badge: usize, offset: u32, data: &[u8], last: bool) -> Result<(), Error> {
        if self.focus_owner() != Some(badge) {
            return Err(Error::NotFocused);
        }
        extend(&mut self.session(badge)?.clip_draft, offset, data, CLIP_MAX)?;
        if last {
            self.clipboard = core::mem::take(&mut self.session(badge)?.clip_draft);
        }
        Ok(())
    }

    fn clip_read(&self, badge: usize, offset: u32) -> Result<Bytes<CLIP_CHUNK>, Error> {
        if self.focus_owner() != Some(badge) {
            return Err(Error::NotFocused);
        }
        chunk_at(&self.clipboard, offset)
    }

    fn work_area(&self) -> Area {
        let shown = self.stack.iter().filter_map(|id| self.surfaces.get(id));
        let margins = shown.filter_map(|surface| surface.reserved);
        margins.fold(Margins::default(), Margins::with).inside(self.size)
    }

    fn place(&mut self, badge: usize, surface: u32, x: i32, y: i32) -> Result<(), Error> {
        self.owned(badge, surface)?;
        let is_leaving = self.acts.iter().any(|act| act.surface == surface);
        self.drop_act(surface);
        let s = self.owned(badge, surface)?;
        let old = s.area();
        let held = Rect::new(x, y, 0, 0).held_within(FARTHEST);
        s.x = held.x;
        s.y = held.y;
        let new = s.area();
        if is_leaving || self.stack.contains(&surface) {
            self.damage.add(old);
            self.damage.add(new);
            self.compose();
        }
        Ok(())
    }

    fn commit(&mut self, badge: usize, surface: u32, area: Rect) -> Result<(), Error> {
        let s = self.owned(badge, surface)?;
        let inside = area.intersect(&Rect::sized(s.width, s.height));
        if inside != area {
            return Err(Error::OutOfRange);
        }
        s.is_solid = s.is_solid && s.is_opaque(inside);
        let on_screen = area.offset(s.x, s.y);
        if self.stack.contains(&surface) {
            self.damage.add(on_screen);
            self.compose();
        }
        self.send(surface, FRAME, 0, 0);
        Ok(())
    }
}

impl Display {
    fn is_toplevel(&self, surface: u32) -> bool {
        self.surfaces.get(&surface).is_some_and(|s| {
            !s.title.is_empty() && (s.minimized || self.stack.contains(&surface) || self.away.contains(&surface))
        })
    }

    fn active_toplevel(&self) -> Option<u32> {
        self.focused_before
            .iter()
            .rev()
            .copied()
            .find(|&s| self.layer_of(s) == LAYER_NORMAL && self.is_toplevel(s))
            .filter(|s| self.stack.contains(s))
    }

    fn manager_session(&self) -> Option<usize> {
        self.surfaces.get(&self.manager?).map(|s| s.owner)
    }

    fn windows_changed(&mut self) {
        self.tell_manager(WINDOWS);
    }

    fn tell_manager(&mut self, kind: u8) {
        let Some(manager) = self.manager else {
            return;
        };
        let Some(session) = self.manager_session().and_then(|b| self.sessions.get_mut(&b)) else {
            return;
        };
        if session.events.iter().any(|e| e.kind == kind) {
            return;
        }
        session.push(Event {
            kind,
            surface: manager,
            ..Event::default()
        });
    }

    fn set_title(&mut self, badge: usize, surface: u32, text: &[u8]) -> Result<(), Error> {
        let titled = self.owned(badge, surface)?;
        titled.title.clear();
        titled.title.extend_from_slice(text);
        self.windows_changed();
        Ok(())
    }

    fn identify(&mut self, badge: usize, surface: u32, app: Bytes<APP_MAX>) -> Result<(), Error> {
        self.owned(badge, surface)?.app = app;
        self.windows_changed();
        Ok(())
    }

    fn identity(&self, badge: usize, surface: u32) -> Result<Bytes<APP_MAX>, Error> {
        self.require_manager(badge)?;
        self.surfaces.get(&surface).map(|s| s.app).ok_or(Error::NoSurface)
    }

    fn minimize(&mut self, badge: usize, surface: u32) -> Result<(), Error> {
        let target = self.owned(badge, surface)?;
        if target.title.is_empty() || target.layer != LAYER_NORMAL {
            return Err(Error::BadLayer);
        }
        target.minimized = true;
        let area = target.area();
        if self.stack.contains(&surface) {
            self.begin(surface, Change::Leave);
        }
        self.hide(surface);
        self.windows_changed();
        self.damage.add(area);
        self.compose();
        Ok(())
    }

    fn manage(&mut self, badge: usize, surface: u32) -> Result<(), Error> {
        self.owned(badge, surface)?;
        let lobby = self.session(badge)?.lobby;
        if !self.shell.admits(lobby) {
            return Err(Error::NotPermitted);
        }
        match self.manager.filter(|&m| m != surface && self.surfaces.contains_key(&m)) {
            Some(_) => Err(Error::Taken),
            None => {
                self.manager = Some(surface);
                self.windows_changed();
                Ok(())
            }
        }
    }

    fn set_keyboard(&mut self, badge: usize, numbers: &[u8], shortcut: u8) -> Result<(), Error> {
        self.require_manager(badge)?;
        self.layouts.set(numbers, shortcut)?;
        self.tell_manager(LAYOUT);
        Ok(())
    }

    fn choose_layout(&mut self, badge: usize, layout: u8) -> Result<(), Error> {
        self.require_manager(badge)?;
        if self.layouts.choose(layout)? {
            self.tell_manager(LAYOUT);
        }
        Ok(())
    }

    fn require_manager(&self, badge: usize) -> Result<(), Error> {
        match self.manager_session() == Some(badge) {
            true => Ok(()),
            false => Err(Error::NotManager),
        }
    }

    fn toplevel(&self, badge: usize, index: u32) -> Result<Option<Toplevel>, Error> {
        self.require_manager(badge)?;
        let listed = self
            .surfaces
            .iter()
            .filter(|&(&id, _)| self.is_toplevel(id))
            .nth(index as usize);
        Ok(listed.map(|(&id, s)| {
            let focused = if self.active_toplevel() == Some(id) {
                TOPLEVEL_FOCUSED
            } else {
                0
            };
            let minimized = if s.minimized { TOPLEVEL_MINIMIZED } else { 0 };
            let end = s.title.len().min(TITLE_MAX);
            Toplevel {
                surface: id,
                state: focused | minimized | s.desktop << TOPLEVEL_DESKTOP_SHIFT,
                title: Bytes::from_slice(&s.title[..end]).unwrap_or_default(),
            }
        }))
    }

    fn activate_toplevel(&mut self, badge: usize, surface: u32) -> Result<(), Error> {
        self.require_manager(badge)?;
        if !self.is_toplevel(surface) {
            return Err(Error::NoSurface);
        }
        let owner = self.surfaces.get(&surface).map(|s| s.owner).ok_or(Error::NoSurface)?;
        if self.overview.is_some() {
            return Ok(());
        }
        if self.active_toplevel() == Some(surface) {
            return self.minimize(owner, surface);
        }
        self.bring(surface);
        Ok(())
    }
}

pub struct Windows(pub Arc<Mutex<Display>>);

impl Server for Windows {
    fn session(&mut self, caller: &Caller) -> Result<Cap, Error> {
        self.0.lock().open_session(caller.badge)
    }

    fn seat(&mut self, caller: &Caller, user: u32) -> Result<(), Error> {
        self.0.lock().assign_seat(caller.badge, user)
    }

    fn appoint_shell(&mut self, caller: &Caller, process: u64) -> Result<(), Error> {
        self.0.lock().appoint_shell(caller.badge, process)
    }

    fn invite(&mut self, caller: &Caller, process: u64) -> Result<(), Error> {
        self.0.lock().invite(caller.badge, process)
    }

    fn keyboard(&mut self, _: &Caller) -> Result<Keyboard, Error> {
        Ok(self.0.lock().layouts.describe())
    }

    fn set_keyboard(&mut self, caller: &Caller, layouts: Bytes<MAX_LAYOUTS>, shortcut: u8) -> Result<(), Error> {
        self.0.lock().set_keyboard(caller.badge, layouts.as_slice(), shortcut)
    }

    fn choose_layout(&mut self, caller: &Caller, layout: u8) -> Result<(), Error> {
        self.0.lock().choose_layout(caller.badge, layout)
    }

    fn set_effects(&mut self, caller: &Caller, effects: Effects) -> Result<(), Error> {
        self.0.lock().set_effects(caller.badge, effects)
    }

    fn set_pointing(&mut self, caller: &Caller, pointing: Pointing) -> Result<(), Error> {
        let mut display = self.0.lock();
        display.require_manager(caller.badge)?;
        display.pointers.set(pointing)
    }

    fn brightness(&mut self, _: &Caller) -> Result<u8, Error> {
        let display = self.0.lock();
        let screen = display.screen.as_ref().ok_or(Error::NoScreen)?;
        screen.canvas.brightness().map_err(|_| Error::Unsupported)
    }

    fn set_brightness(&mut self, caller: &Caller, percent: u8) -> Result<(), Error> {
        let display = self.0.lock();
        if ![display.manager_session(), display.focus_owner()].contains(&Some(caller.badge)) {
            return Err(Error::NotPermitted);
        }
        let screen = display.screen.as_ref().ok_or(Error::NoScreen)?;
        screen.canvas.set_brightness(percent).map_err(|_| Error::Unsupported)
    }

    fn resolution(&mut self, _: &Caller, index: u32) -> Result<Option<Size>, Error> {
        self.0.lock().resolution(index)
    }

    fn set_resolution(&mut self, caller: &Caller, width: u32, height: u32) -> Result<(), Error> {
        self.0.lock().set_resolution(caller.badge, Size { width, height })
    }

    fn set_rest(&mut self, caller: &Caller, idle_seconds: u32) -> Result<(), Error> {
        let mut display = self.0.lock();
        display.require_manager(caller.badge)?;
        display.rest.set(idle_seconds, hxrt::time::monotonic_ns());
        Ok(())
    }

    fn desktops(&mut self, _: &Caller) -> Result<Desktops, Error> {
        Ok(self.0.lock().describe_desktops())
    }

    fn choose_desktop(&mut self, caller: &Caller, desktop: u8) -> Result<(), Error> {
        self.0.lock().choose_desktop(caller.badge, desktop)
    }

    fn replace(&mut self, caller: &Caller, old: u32, new: u32) -> Result<(), Error> {
        self.0.lock().replace(caller.badge, old, new)
    }

    fn show_desktops(&mut self, caller: &Caller) -> Result<(), Error> {
        let mut display = self.0.lock();
        display.require_manager(caller.badge)?;
        if display.overview.is_none() {
            display.open_overview();
            display.tell_manager(DESKTOP);
            display.wake_animator();
            display.compose();
        }
        Ok(())
    }

    fn candidate(&mut self, caller: &Caller, index: u32) -> Result<Option<u32>, Error> {
        self.0.lock().candidate(caller.badge, index)
    }

    fn fill_screen(&mut self, caller: &Caller, surface: u32, is_filling: bool) -> Result<(), Error> {
        self.0.lock().fill_screen(caller.badge, surface, is_filling)
    }

    fn screen(&mut self, _: &Caller) -> Result<Size, Error> {
        Ok(self.0.lock().size)
    }

    fn create(&mut self, caller: &Caller, width: u32, height: u32) -> Result<u32, Error> {
        self.0.lock().create(caller.badge, width, height)
    }

    fn pages(&mut self, caller: &Caller, surface: u32) -> Result<u32, Error> {
        Ok(self.0.lock().owned(caller.badge, surface)?.buffer.pages() as u32)
    }

    fn page(&mut self, caller: &Caller, surface: u32, index: u32) -> Result<Cap, Error> {
        let mut d = self.0.lock();
        let frame = d.owned(caller.badge, surface)?.buffer.frame(index as usize);
        frame.map(Cap::Slot).ok_or(Error::OutOfRange)
    }

    fn place(&mut self, caller: &Caller, surface: u32, x: i32, y: i32) -> Result<(), Error> {
        self.0.lock().place(caller.badge, surface, x, y)
    }

    fn show(&mut self, caller: &Caller, surface: u32, visible: bool) -> Result<(), Error> {
        self.0.lock().show(caller.badge, surface, visible)
    }

    fn commit(&mut self, caller: &Caller, surface: u32, x: u32, y: u32, width: u32, height: u32) -> Result<(), Error> {
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            return Err(Error::OutOfRange);
        };
        self.0
            .lock()
            .commit(caller.badge, surface, Rect::new(x, y, width, height))
    }

    fn destroy(&mut self, caller: &Caller, surface: u32) -> Result<(), Error> {
        self.0.lock().destroy(caller.badge, surface)
    }

    fn notify(&mut self, caller: &Caller, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::BadSignal);
        };
        let mut d = self.0.lock();
        let Ok(session) = d.session(caller.badge) else {
            let _ = space::destroy(signal);
            return Err(Error::NoSession);
        };
        if let Some(old) = session.watcher.replace(Notification(signal)) {
            let _ = space::destroy(old.0);
        }
        if !session.events.is_empty() {
            Notification(signal).signal();
        }
        Ok(())
    }

    fn event(&mut self, caller: &Caller) -> Result<Option<Event>, Error> {
        Ok(self.0.lock().session(caller.badge)?.events.pop_front())
    }

    fn layer(&mut self, caller: &Caller, surface: u32, layer: u8) -> Result<(), Error> {
        self.0.lock().set_layer(caller.badge, surface, layer)
    }

    fn reserve(&mut self, caller: &Caller, surface: u32, top: u32, bottom: u32) -> Result<(), Error> {
        self.0.lock().reserve(caller.badge, surface, top, bottom)
    }

    fn reserve_sides(&mut self, caller: &Caller, surface: u32, left: u32, right: u32) -> Result<(), Error> {
        self.0.lock().reserve_sides(caller.badge, surface, left, right)
    }

    fn drag_write(
        &mut self,
        caller: &Caller,
        surface: u32,
        offset: u32,
        data: Bytes<CLIP_CHUNK>,
        last: bool,
    ) -> Result<(), Error> {
        self.0
            .lock()
            .drag_write(caller.badge, surface, offset, data.as_slice(), last)
    }

    fn drop_read(&mut self, caller: &Caller, offset: u32) -> Result<Bytes<CLIP_CHUNK>, Error> {
        self.0.lock().drop_read(caller.badge, offset)
    }

    fn drop_done(&mut self, caller: &Caller) -> Result<(), Error> {
        self.0.lock().drop_done(caller.badge)
    }

    fn cursor(&mut self, caller: &Caller, surface: u32, shape: u8) -> Result<(), Error> {
        let mut display = self.0.lock();
        display.set_cursor(caller.badge, surface, shape)?;
        display.compose();
        Ok(())
    }

    fn clip_write(&mut self, caller: &Caller, offset: u32, data: Bytes<CLIP_CHUNK>, last: bool) -> Result<(), Error> {
        self.0.lock().clip_write(caller.badge, offset, data.as_slice(), last)
    }

    fn clip_read(&mut self, caller: &Caller, offset: u32) -> Result<Bytes<CLIP_CHUNK>, Error> {
        self.0.lock().clip_read(caller.badge, offset)
    }

    fn title(&mut self, caller: &Caller, surface: u32, text: Bytes<TITLE_MAX>) -> Result<(), Error> {
        self.0.lock().set_title(caller.badge, surface, text.as_slice())
    }

    fn identify(&mut self, caller: &Caller, surface: u32, app: Bytes<APP_MAX>) -> Result<(), Error> {
        self.0.lock().identify(caller.badge, surface, app)
    }

    fn identity(&mut self, caller: &Caller, surface: u32) -> Result<Bytes<APP_MAX>, Error> {
        self.0.lock().identity(caller.badge, surface)
    }

    fn minimize(&mut self, caller: &Caller, surface: u32) -> Result<(), Error> {
        let mut display = self.0.lock();
        let is_managed = display.require_manager(caller.badge).is_ok() && display.is_toplevel(surface);
        let owner = display.owner_of(Some(surface)).filter(|_| is_managed);
        display.minimize(owner.unwrap_or(caller.badge), surface)
    }

    fn manage(&mut self, caller: &Caller, surface: u32) -> Result<(), Error> {
        self.0.lock().manage(caller.badge, surface)
    }

    fn toplevel(&mut self, caller: &Caller, index: u32) -> Result<Option<Toplevel>, Error> {
        self.0.lock().toplevel(caller.badge, index)
    }

    fn activate(&mut self, caller: &Caller, surface: u32) -> Result<(), Error> {
        self.0.lock().activate_toplevel(caller.badge, surface)
    }

    fn work_area(&mut self, _: &Caller) -> Result<Area, Error> {
        Ok(self.0.lock().work_area())
    }

    fn pointer(&mut self, _: &Caller) -> Result<Point, Error> {
        let (x, y) = self.0.lock().cursor;
        Ok(Point { x, y })
    }

    fn outline(&mut self, caller: &Caller, surface: u32, x: i32, y: i32, width: u32, height: u32) -> Result<(), Error> {
        self.0
            .lock()
            .set_outline(caller.badge, surface, Rect::new(x, y, width, height))
    }

    fn confine(&mut self, caller: &Caller, surface: u32, mode: u8) -> Result<(), Error> {
        self.0.lock().set_confinement(caller.badge, surface, mode)
    }
}
