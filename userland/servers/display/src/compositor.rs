use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxdraw::{Color, Damage, Image, ImageMut, Rect};
use hxkeymap::Pass;

use hxgpu::{Buffer, Canvas, Pool};
use hxproto::holder::Holder;
use hxproto::input::{self, ABSOLUTE_MAX, KeyEvent, PointerEvent};
use hxproto::window::{
    ANYONE, APP_MAX, Area, BUTTONS, CLIP_CHUNK, CLIP_MAX, CONFINE_AREA, CONFINE_LOCK, CONFINE_NONE, CURSOR_DEFAULT,
    ENTER, Error, Event, FOCUS_IN, FOCUS_OUT, FRAME, Keyboard, LAYER_BACKGROUND, LAYER_NORMAL, LAYER_OVERLAY,
    LAYER_PANEL, LAYOUT, LEAVE, MAX_EDGE, MAX_LAYOUTS, MAX_SESSIONS, MAX_SURFACES, MOTION, Point, RELATIVE, Server,
    Size, TITLE_MAX, TOPLEVEL_FOCUSED, TOPLEVEL_MINIMIZED, Toplevel, WHEEL, WINDOWS,
};
use hxproto::{Bytes, Caller, Cap, gpu, role};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;
use hxrt::space;
use hxrt::sync::Mutex;
use hxrt::sys::abi::Rights;
use hxrt::sys::abi::bootinfo::extra::pixel;

use crate::cursor;
use crate::layouts::Layouts;
use crate::outline;

const SESSION_BASE: usize = 1 << 40;
const QUEUE_LIMIT: usize = 256;
const SCREENS_PER_SESSION: u64 = 4;
const SESSION_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);
const DARKEN_NS: u64 = 450_000_000;
const REVEAL_NS: u64 = 550_000_000;
const OPAQUE: u32 = 255;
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
    fn push(&mut self, event: Event) {
        let coalesced = event.kind == MOTION
            && self
                .events
                .back()
                .is_some_and(|last| last.kind == MOTION && last.surface == event.surface);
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

struct Surface {
    owner: usize,
    buffer: Buffer,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    layer: u8,
    reserved: (u32, u32),
    cursor: u8,
    title: Vec<u8>,
    app: Bytes<APP_MAX>,
    minimized: bool,
}

impl Surface {
    fn area(&self) -> Rect {
        Rect::new(self.x, self.y, self.width, self.height)
    }

    fn image(&self) -> Option<Image<'_>> {
        Image::new(self.buffer.pixels(), self.width, self.height, self.width as usize).ok()
    }
}

struct Screen {
    canvas: Canvas,
    background: Vec<u32>,
}

pub struct Display {
    pool: Arc<Pool>,
    gpu: Endpoint,
    input: input::Client,
    service: Endpoint,
    size: Size,
    swap: bool,
    screen: Option<Screen>,
    sessions: BTreeMap<usize, Session>,
    surfaces: BTreeMap<u32, Surface>,
    stack: Vec<u32>,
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
    outline: Option<(u32, Rect)>,
    confined: Option<(u32, u8)>,
    raw: (i32, i32),
    layouts: Layouts,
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
        Ok(Self {
            pool: Pool::new().map_err(|_| "cannot reach hxroot for memory")?,
            gpu: Endpoint(gpu),
            input,
            service,
            size: Size {
                width: mode.width,
                height: mode.height,
            },
            swap,
            screen: None,
            sessions: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            stack: Vec::new(),
            focus: None,
            focused_before: Vec::new(),
            manager: None,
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
        })
    }

    pub const fn size(&self) -> Size {
        self.size
    }

    fn bounds(&self) -> Rect {
        Rect::sized(self.size.width, self.size.height)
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
        Ok(Screen { canvas, background })
    }

    fn update_activation(&mut self) {
        match (self.stack.is_empty(), self.screen.is_some()) {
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
                self.damage.clear();
                let _ = self.input.release();
                self.buttons = 0;
                println!("hxdisplay: gave the screen back");
            }
            _ => {}
        }
    }

    pub fn compose(&mut self) {
        if self.transition.is_some() {
            return;
        }
        let Self {
            screen,
            damage,
            surfaces,
            stack,
            cursor,
            swap,
            size,
            hover,
            outline,
            ..
        } = self;
        let Some(screen) = screen else {
            damage.clear();
            return;
        };
        let shape = hover
            .and_then(|h| surfaces.get(&h))
            .map_or(CURSOR_DEFAULT, |s| s.cursor);
        for &area in damage.rects() {
            let pointer = Pointer { at: *cursor, shape };
            let frame = outline.map(|(_, frame)| frame);
            paint(
                screen,
                surfaces,
                stack,
                *size,
                area,
                frame,
                Some(pointer),
                *swap,
                OPAQUE,
            );
        }
        damage.clear();
    }

    pub fn animate(&mut self) -> bool {
        let Some(started) = self.transition else {
            return false;
        };
        let full = self.bounds();
        let Self {
            screen,
            surfaces,
            stack,
            swap,
            size,
            ..
        } = self;
        let Some(screen) = screen else {
            return false;
        };
        match phase(hxrt::time::monotonic_ns().saturating_sub(started)) {
            Phase::Darken(alpha) => paint(screen, surfaces, &[], *size, full, None, None, *swap, alpha),
            Phase::Reveal(alpha) => paint(screen, surfaces, stack, *size, full, None, None, *swap, alpha),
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
        let layer = self.layer_of(surface);
        let before = self.stack.clone();
        self.stack.retain(|&s| s != surface);
        let at = self
            .stack
            .iter()
            .rposition(|&s| self.layer_of(s) <= layer)
            .map_or(0, |i| i + 1);
        self.stack.insert(at, surface);
        if self.stack != before
            && let Some(s) = self.surfaces.get(&surface)
        {
            self.damage.add(s.area());
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        if key.action != hxproto::input::RELEASED {
            self.invitation.take_if(|i| i.guest == Guest::Anyone);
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
        let old = self.cursor;
        let (width, height) = (self.size.width, self.size.height);
        let delta = match event.absolute {
            true => {
                let raw = (scale(event.x, width), scale(event.y, height));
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
        }
        if event.buttons != self.buttons {
            if self.buttons == 0 {
                self.held_on = under;
                if let Some(s) = under {
                    self.raise(s);
                }
                self.set_focus(under.or(self.focus));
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
            self.send(t, WHEEL, 0, event.wheel as u32);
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
        let budget = SCREENS_PER_SESSION * Rect::sized(self.size.width, self.size.height).area();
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
                reserved: (0, 0),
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
        let shown = self.owned(badge, surface)?;
        let area = shown.area();
        let listed = !shown.title.is_empty();
        shown.minimized = false;
        if listed {
            self.windows_changed();
        }
        match visible {
            true => {
                self.raise(surface);
                let takes_focus = match self.layer_of(surface) {
                    LAYER_OVERLAY => false,
                    LAYER_BACKGROUND => self.focus.is_none(),
                    _ => true,
                };
                if takes_focus && focusable {
                    self.set_focus(Some(surface));
                }
            }
            false => self.hide(surface),
        }
        self.damage.add(area);
        self.update_activation();
        self.compose();
        Ok(())
    }

    fn hide(&mut self, surface: u32) {
        self.stack.retain(|&s| s != surface);
        if self.hover == Some(surface) {
            self.hover = None;
        }
        if self.held_on == Some(surface) {
            self.held_on = None;
        }
        if self.focus == Some(surface) {
            self.focus = None;
            self.set_focus(self.previous_focus());
        }
    }

    fn set_outline(&mut self, badge: usize, surface: u32, frame: Rect) -> Result<(), Error> {
        self.owned(badge, surface)?;
        let shown = (!frame.is_empty()).then_some((surface, frame));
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
        }
        self.hide(surface);
        self.focused_before.retain(|&s| s != surface);
        if let Some(removed) = self.surfaces.remove(&surface)
            && let Some(session) = self.sessions.get_mut(&badge)
        {
            session.pixels -= u64::from(removed.width) * u64::from(removed.height);
        }
        self.damage.add(area);
        self.update_activation();
        self.compose();
        Ok(())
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
        self.owned(badge, surface)?.reserved = (top, bottom);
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
        let session = self.session(badge)?;
        if offset == 0 {
            session.clip_draft.clear();
        }
        let end = (offset as usize).checked_add(data.len()).ok_or(Error::ClipTooLarge)?;
        if offset as usize != session.clip_draft.len() || end > CLIP_MAX {
            session.clip_draft.clear();
            return Err(Error::ClipTooLarge);
        }
        session
            .clip_draft
            .try_reserve(data.len())
            .map_err(|_| Error::NoMemory)?;
        session.clip_draft.extend_from_slice(data);
        if last {
            self.clipboard = core::mem::take(&mut self.session(badge)?.clip_draft);
        }
        Ok(())
    }

    fn clip_read(&self, badge: usize, offset: u32) -> Result<Bytes<CLIP_CHUNK>, Error> {
        if self.focus_owner() != Some(badge) {
            return Err(Error::NotFocused);
        }
        let start = (offset as usize).min(self.clipboard.len());
        let end = (start + CLIP_CHUNK).min(self.clipboard.len());
        Bytes::from_slice(&self.clipboard[start..end]).ok_or(Error::OutOfRange)
    }

    fn work_area(&self) -> Area {
        let shown = self.stack.iter().filter_map(|id| self.surfaces.get(id));
        let (top, bottom) = shown.fold((0, 0), |(t, b), s| (t.max(s.reserved.0), b.max(s.reserved.1)));
        Area {
            x: 0,
            y: top as i32,
            width: self.size.width,
            height: self.size.height.saturating_sub(top + bottom),
        }
    }

    fn place(&mut self, badge: usize, surface: u32, x: i32, y: i32) -> Result<(), Error> {
        let s = self.owned(badge, surface)?;
        let old = s.area();
        s.x = x;
        s.y = y;
        let new = s.area();
        if self.stack.contains(&surface) {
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
        self.surfaces
            .get(&surface)
            .is_some_and(|s| !s.title.is_empty() && (s.minimized || self.stack.contains(&surface)))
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
        self.hide(surface);
        self.windows_changed();
        self.damage.add(area);
        self.compose();
        Ok(())
    }

    fn manage(&mut self, badge: usize, surface: u32) -> Result<(), Error> {
        self.owned(badge, surface)?;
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
                state: focused | minimized,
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
        match self.active_toplevel() == Some(surface) {
            true => self.minimize(owner, surface),
            false => self.set_visible(owner, surface, true, true),
        }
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
        self.0.lock().minimize(caller.badge, surface)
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

#[derive(Clone, Copy)]
struct Pointer {
    at: (i32, i32),
    shape: u8,
}

fn paint(
    screen: &mut Screen,
    surfaces: &BTreeMap<u32, Surface>,
    stack: &[u32],
    size: Size,
    area: Rect,
    frame: Option<Rect>,
    pointer: Option<Pointer>,
    swap: bool,
    alpha: u32,
) {
    let (width, height) = (size.width, size.height);
    let area = area.intersect(&Rect::sized(width, height));
    if area.is_empty() {
        return;
    }
    let Ok(background) = Image::new(&screen.background, width, height, width as usize) else {
        return;
    };
    let Ok(mut target) = ImageMut::new(&mut screen.canvas, width, height, width as usize) else {
        return;
    };
    target.copy(&background, area, area.x, area.y);
    for surface in stack.iter().filter_map(|id| surfaces.get(id)) {
        let visible = surface.area().intersect(&area);
        if let (false, Some(image)) = (visible.is_empty(), surface.image()) {
            let from = visible.offset(-surface.x, -surface.y);
            target.blend(&image, from, visible.x, visible.y);
        }
    }
    if let Some(frame) = frame {
        outline::draw(&mut target, frame, area);
    }
    if let Some(Pointer { at: (cx, cy), shape }) = pointer {
        cursor::draw(&mut target, shape, cx, cy, area);
    }
    match (alpha == OPAQUE, swap) {
        (true, false) => {}
        (true, true) => target.map(area, Color::swap_red_blue),
        (false, false) => target.map(area, |c| c.fade(alpha)),
        (false, true) => target.map(area, |c| c.fade(alpha).swap_red_blue()),
    }
    let _ = screen
        .canvas
        .flush_rect(area.x as u32, area.y as u32, area.width, area.height);
}
