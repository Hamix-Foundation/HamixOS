use alloc::boxed::Box;
use alloc::string::String;

use hxdisplay::{Connection, Window, WindowError};
use hxdraw::Rect;
use hxproto::window::{
    BUTTONS, CLOSE_ASKED, ENTER, Event, FOCUS_IN, FOCUS_OUT, FRAME, KEY, LAYER_PANEL, LEAVE, MOTION, PLAIN_PERCENT,
    RELATIVE, SCREEN, SCROLL, SCROLL_MOVED, SCROLL_RELEASED, SCROLL_UNIT, WHEEL,
};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame, Published};
use nook_ui::ui::{NodeId, Response, Spec};
use wayland_wire::Args;

use crate::client::{Client, Context, Fault, invalid, now_ms};
use crate::input;
use crate::protocol::*;
use crate::surface::Content;

const SHADOW_MARGIN: u32 = 24;
const TITLE_ALLOWANCE: u32 = 40;
const FALLBACK_TITLE: &str = "Wayland";
const ANCHOR_TOP: [u32; 3] = [1, 5, 7];
const ANCHOR_BOTTOM: [u32; 3] = [2, 6, 8];
const ANCHOR_LEFT: [u32; 3] = [3, 5, 6];
const ANCHOR_RIGHT: [u32; 3] = [4, 7, 8];
const FLIP_X: u32 = 4;
const FLIP_Y: u32 = 8;
const FARTHEST: i32 = 32_767;

fn held_within_reach(value: i32) -> i32 {
    value.clamp(-FARTHEST, FARTHEST)
}

#[derive(Clone, Copy, Default)]
pub struct Positioner {
    size: (i32, i32),
    anchor_rect: (i32, i32, i32, i32),
    anchor: u32,
    gravity: u32,
    adjustment: u32,
    offset: (i32, i32),
}

const fn flip_vertical(edge: u32) -> u32 {
    match edge {
        1 => 2,
        2 => 1,
        5 => 6,
        6 => 5,
        7 => 8,
        8 => 7,
        other => other,
    }
}

const fn flip_horizontal(edge: u32) -> u32 {
    match edge {
        3 => 4,
        4 => 3,
        5 => 7,
        7 => 5,
        6 => 8,
        8 => 6,
        other => other,
    }
}

fn has(set: [u32; 3], edge: u32) -> bool {
    set.contains(&edge)
}

impl Positioner {
    fn valid(&self) -> bool {
        self.size.0 > 0 && self.size.1 > 0 && self.anchor_rect.2 >= 0 && self.anchor_rect.3 >= 0
    }

    fn place_with(&self, anchor: u32, gravity: u32) -> Rect {
        let (ax, ay, aw, ah) = self.anchor_rect;
        let (w, h) = self.size;
        let px = match () {
            () if has(ANCHOR_LEFT, anchor) => ax,
            () if has(ANCHOR_RIGHT, anchor) => ax + aw,
            () => ax + aw / 2,
        };
        let py = match () {
            () if has(ANCHOR_TOP, anchor) => ay,
            () if has(ANCHOR_BOTTOM, anchor) => ay + ah,
            () => ay + ah / 2,
        };
        let x = match () {
            () if has(ANCHOR_LEFT, gravity) => px - w,
            () if has(ANCHOR_RIGHT, gravity) => px,
            () => px - w / 2,
        };
        let y = match () {
            () if has(ANCHOR_TOP, gravity) => py - h,
            () if has(ANCHOR_BOTTOM, gravity) => py,
            () => py - h / 2,
        };
        Rect::new(x + self.offset.0, y + self.offset.1, w as u32, h as u32)
    }

    fn place(&self, origin: (i32, i32), screen: (u32, u32)) -> Rect {
        let fits_x = |r: Rect| origin.0 + r.x >= 0 && origin.0 + r.x + r.width as i32 <= screen.0 as i32;
        let fits_y = |r: Rect| origin.1 + r.y >= 0 && origin.1 + r.y + r.height as i32 <= screen.1 as i32;
        let mut place = self.place_with(self.anchor, self.gravity);
        if !fits_x(place) && self.adjustment & FLIP_X != 0 {
            let other = self.place_with(flip_horizontal(self.anchor), flip_horizontal(self.gravity));
            if fits_x(other) {
                place.x = other.x;
            }
        }
        if !fits_y(place) && self.adjustment & FLIP_Y != 0 {
            let other = self.place_with(flip_vertical(self.anchor), flip_vertical(self.gravity));
            if fits_y(other) {
                place.y = other.y;
            }
        }
        let limit = |at: i32, size: u32, start: i32, end: u32| {
            let end = end as i32 - start;
            at.min(end - size as i32).max(-start)
        };
        place.x = limit(place.x, place.width, origin.0, screen.0);
        place.y = limit(place.y, place.height, origin.1, screen.1);
        place
    }
}

struct Framed<'c> {
    window: Box<AppWindow<'c>>,
    view: NodeId,
}

pub struct Toplevel<'c> {
    pub id: u32,
    title: String,
    app: String,
    frame: Option<Framed<'c>>,
    decoration: Option<u32>,
    configured_size: (i32, i32),
    fills_screen: bool,
}

pub struct Popup<'c> {
    pub id: u32,
    parent: u32,
    place: Rect,
    screen: (i32, i32),
    window: Option<Window<'c>>,
    grabbed: bool,
}

pub enum Kind<'c> {
    Bare,
    Toplevel(Toplevel<'c>),
    Popup(Popup<'c>),
}

pub struct Shell<'c> {
    pub xdg: u32,
    pub configured: Option<u32>,
    pub acked: bool,
    pub awaiting_ack: bool,
    pub kind: Kind<'c>,
}

impl Shell<'_> {
    pub fn owns(&self, event: &Event) -> bool {
        match &self.kind {
            Kind::Toplevel(t) => t.frame.as_ref().is_some_and(|f| f.window.owns(event)),
            Kind::Popup(p) => p.window.as_ref().is_some_and(|w| w.id() == event.surface),
            Kind::Bare => false,
        }
    }
}

fn open_frame<'c>(connection: &'c Connection, title: &str, width: u32, height: u32) -> Result<Framed<'c>, WindowError> {
    let frame = Frame {
        class: "wayland",
        title: Some(if title.is_empty() { FALLBACK_TITLE } else { title }),
        width,
        height: height + TITLE_ALLOWANCE,
        margin: SHADOW_MARGIN,
        resizable: true,
    };
    let mut window = AppWindow::open(connection, frame)?;
    window.set_raw_input(true);
    window.set_animated(false);
    let content = window.content();
    let view = window
        .ui()
        .add(content, Spec::new("box").class("wayland-surface").grow(1));
    window.redraw()?;
    let area = window.frame_of(view);
    let (dw, dh) = (width as i32 - area.width as i32, height as i32 - area.height as i32);
    if (dw, dh) != (0, 0) {
        let outer = window.outer();
        let target = Rect::new(
            outer.x - dw / 2,
            outer.y - dh / 2,
            (outer.width as i32 + dw).max(1) as u32,
            (outer.height as i32 + dh).max(1) as u32,
        );
        window.reshape(inside_work_area(connection, target))?;
        window.redraw()?;
    }
    Ok(Framed {
        window: Box::new(window),
        view,
    })
}

fn inside_work_area(connection: &Connection, target: Rect) -> Rect {
    let Ok(work) = connection.work_area() else {
        return target;
    };
    let width = target.width.min(work.width).max(1);
    let height = target.height.min(work.height).max(1);
    let x = target.x.clamp(work.x, work.x + (work.width - width) as i32);
    let y = target.y.clamp(work.y, work.y + (work.height - height) as i32);
    Rect::new(x, y, width, height)
}

fn fit_content(connection: &Connection, framed: &mut Framed, width: u32, height: u32) -> bool {
    let window = &mut framed.window;
    let area = window.frame_of(framed.view);
    if window.is_maximized()
        || window.is_fullscreen()
        || window.is_dragging()
        || (area.width, area.height) == (width, height)
    {
        return false;
    }
    let outer = window.outer();
    let target = Rect::new(
        outer.x,
        outer.y,
        (outer.width as i32 + width as i32 - area.width as i32).max(1) as u32,
        (outer.height as i32 + height as i32 - area.height as i32).max(1) as u32,
    );
    let target = inside_work_area(connection, target);
    if target == outer {
        return false;
    }
    window.reshape(target).is_ok()
}

fn redraw(framed: &mut Framed, shown: Option<&Content>) -> bool {
    let view = framed.view;
    committed(framed.window.redraw_with(|image, ui| {
        if let Some(content) = shown {
            content.draw_into(image, ui.frame(view));
        }
    }))
}

fn update(framed: &mut Framed, shown: &Content, changed: Rect) -> bool {
    let view = framed.view;
    if framed.window.needs_redraw() {
        return redraw(framed, Some(shown));
    }
    committed(
        framed
            .window
            .publish_node(view, |front, area| shown.publish_into(front, area, changed)),
    )
}

fn committed(drawn: Result<Published, WindowError>) -> bool {
    match drawn {
        Ok(published) => published == Published::Committed,
        Err(e) => {
            println!("hxwayland: cannot draw a window: {e:?}");
            false
        }
    }
}

impl<'c> Client<'c> {
    fn shell_mut(&mut self, surface: u32) -> Result<&mut Shell<'c>, Fault> {
        self.surface_mut(surface)?
            .shell
            .as_mut()
            .ok_or(invalid(surface, "no xdg_surface"))
    }

    fn toplevel_of(&mut self, surface: u32) -> Option<&mut Toplevel<'c>> {
        match &mut self.surfaces.get_mut(&surface)?.shell.as_mut()?.kind {
            Kind::Toplevel(t) => Some(t),
            _ => None,
        }
    }

    fn popup_of(&mut self, surface: u32) -> Option<&mut Popup<'c>> {
        match &mut self.surfaces.get_mut(&surface)?.shell.as_mut()?.kind {
            Kind::Popup(p) => Some(p),
            _ => None,
        }
    }

    pub fn check_configured(&self, id: u32, attached: Option<Option<u32>>) -> Result<(), Fault> {
        match self.surfaces.get(&id).and_then(|s| s.shell.as_ref()) {
            Some(shell) if !shell.acked && matches!(attached, Some(Some(_))) => Err(Fault::Protocol {
                object: shell.xdg,
                code: XDG_SURFACE_UNCONFIGURED_BUFFER,
                text: "buffer before the first configure",
            }),
            _ => Ok(()),
        }
    }

    fn repaint(&mut self, surface: u32) {
        let Some(s) = self.surfaces.get_mut(&surface) else {
            return;
        };
        let shown = s.composed.as_ref().or(s.content.as_ref());
        if let Some(Kind::Toplevel(t)) = s.shell.as_mut().map(|s| &mut s.kind)
            && let Some(framed) = t.frame.as_mut()
        {
            redraw(framed, shown);
        }
    }

    pub fn present(&mut self, ctx: &mut Context<'c>, root: u32, changed: Option<Rect>) -> bool {
        let has_children = self.surfaces.get(&root).is_some_and(|s| !s.children.is_empty());
        let composed = has_children.then(|| self.compose(root)).flatten().map(Content::Copied);
        let number = self.number;
        let Some(surface) = self.surfaces.get_mut(&root) else {
            return false;
        };
        let layered = surface.composed.is_some() || composed.is_some();
        surface.composed = composed;
        let shown = surface.composed.as_ref().or(surface.content.as_ref());
        let Some(shell) = surface.shell.as_mut() else {
            return false;
        };
        let awaiting_ack = shell.awaiting_ack;
        let toplevel = match &mut shell.kind {
            Kind::Toplevel(t) => t,
            Kind::Popup(_) => return self.present_popup(ctx, root),
            Kind::Bare => return false,
        };
        let Some(image) = shown else {
            toplevel.frame = None;
            return false;
        };
        let (width, height) = image.size();
        let changed = match layered {
            true => Some(Rect::sized(width, height)),
            false => changed,
        };
        if toplevel.frame.is_some() && changed.is_none() {
            return false;
        }
        let opened = match toplevel.frame {
            Some(_) => false,
            None => match open_frame(ctx.connection, &toplevel.title, width, height) {
                Ok(mut framed) => {
                    framed.window.identify(&toplevel.app);
                    if toplevel.fills_screen
                        && let Err(e) = framed.window.set_fullscreen(true)
                    {
                        println!("hxwayland: cannot fill the screen: {e:?}");
                    }
                    toplevel.frame = Some(framed);
                    true
                }
                Err(e) => {
                    println!("hxwayland: no window for client {number}: {e:?}");
                    return false;
                }
            },
        };
        let Some(framed) = toplevel.frame.as_mut() else {
            return false;
        };
        let refitted = !opened && !awaiting_ack && fit_content(ctx.connection, framed, width, height);
        let committed = match changed {
            Some(area) if !opened && !refitted => update(framed, image, area),
            _ => redraw(framed, Some(image)),
        };
        if opened {
            if let Err(e) = framed.window.show() {
                println!("hxwayland: cannot show a window: {e:?}");
            }
            redraw(framed, Some(image));
            println!(
                "hxwayland: client {number} shows {:?} at {width}x{height}",
                toplevel.title
            );
        }
        let area = framed.window.frame_of(framed.view);
        if refitted {
            println!("hxwayland: client {number} resized to {}x{}", area.width, area.height);
        }
        if (opened || refitted)
            && let Some(close) = framed.window.close_button()
        {
            let (x, y) = (close.x + close.width as i32 / 2, close.y + close.height as i32 / 2);
            println!("hxwayland: client {number} close button at {x},{y}");
        }
        let size = (area.width as i32, area.height as i32);
        let mismatch = (area.width, area.height) != (width, height);
        let news = size != toplevel.configured_size;
        if opened {
            self.enter_outputs(root);
        }
        if mismatch && (opened || (news && !awaiting_ack)) {
            self.configure_toplevel(ctx, root);
        }
        committed || opened
    }

    fn present_popup(&mut self, ctx: &mut Context<'c>, root: u32) -> bool {
        let Some(surface) = self.surfaces.get_mut(&root) else {
            return false;
        };
        let shown = surface.composed.as_ref().or(surface.content.as_ref());
        let Some(Kind::Popup(popup)) = surface.shell.as_mut().map(|s| &mut s.kind) else {
            return false;
        };
        let Some(image) = shown else {
            popup.window = None;
            return false;
        };
        let (width, height) = image.size();
        let fresh = popup.window.as_ref().map(Window::size) != Some((width, height));
        if fresh {
            let window = ctx
                .connection
                .create(width, height)
                .and_then(|w| w.layer(LAYER_PANEL).map(|()| w));
            match window {
                Ok(w) => popup.window = Some(w),
                Err(e) => {
                    println!("hxwayland: no popup window: {e:?}");
                    return false;
                }
            }
        }
        let (x, y) = popup.screen;
        let grabbed = popup.grabbed;
        let Some(window) = popup.window.as_mut() else {
            return false;
        };
        let _ = window.place(x, y);
        if let Ok(mut pixels) = window.pixels() {
            image.draw_into(&mut pixels, Rect::sized(width, height));
        }
        let committed = window.commit_all().is_ok();
        let id = window.id();
        if fresh {
            let _ = window.show(true);
            if grabbed {
                self.focused_window = Some(id);
            }
            self.enter_outputs(root);
        }
        committed
    }

    pub fn configure_toplevel(&mut self, ctx: &mut Context<'c>, surface: u32) {
        let serial = ctx.next_serial();
        let Some(shell) = self.surfaces.get_mut(&surface).and_then(|s| s.shell.as_mut()) else {
            return;
        };
        let Kind::Toplevel(toplevel) = &mut shell.kind else {
            return;
        };
        let screen = ctx.connection.screen().unwrap_or_default();
        let (size, focused, maximized) = match &mut toplevel.frame {
            Some(framed) => {
                let area = framed.window.frame_of(framed.view);
                (
                    (area.width as i32, area.height as i32),
                    framed.window.is_focused(),
                    framed.window.is_maximized(),
                )
            }
            None if toplevel.fills_screen => ((screen.width as i32, screen.height as i32), true, false),
            None => ((0, 0), true, false),
        };
        let fills_screen = match &toplevel.frame {
            Some(framed) => framed.window.is_fullscreen(),
            None => toplevel.fills_screen,
        };
        let mut states = [0u8; 12];
        let mut count = 0;
        for (on, state) in [
            (maximized, TOPLEVEL_STATE_MAXIMIZED),
            (fills_screen, TOPLEVEL_STATE_FULLSCREEN),
            (focused, TOPLEVEL_STATE_ACTIVATED),
        ] {
            if on {
                states[count * 4..count * 4 + 4].copy_from_slice(&state.to_ne_bytes());
                count += 1;
            }
        }
        toplevel.configured_size = size;
        let (id, xdg, decoration) = (toplevel.id, shell.xdg, toplevel.decoration);
        shell.configured = Some(serial);
        shell.awaiting_ack = true;
        if let Some(d) = decoration {
            drop(
                self.output
                    .message(d, DECORATION_CONFIGURE)
                    .uint(DECORATION_SERVER_SIDE),
            );
        }
        drop(
            self.output
                .message(id, TOPLEVEL_CONFIGURE)
                .int(size.0)
                .int(size.1)
                .array(&states[..count * 4]),
        );
        drop(self.output.message(xdg, XDG_SURFACE_CONFIGURE).uint(serial));
    }

    fn configure_popup(&mut self, ctx: &mut Context<'c>, surface: u32, token: Option<u32>) {
        let serial = ctx.next_serial();
        let Some(shell) = self.surfaces.get_mut(&surface).and_then(|s| s.shell.as_mut()) else {
            return;
        };
        let Kind::Popup(popup) = &shell.kind else {
            return;
        };
        let (id, place, xdg) = (popup.id, popup.place, shell.xdg);
        shell.configured = Some(serial);
        if let Some(token) = token {
            drop(self.output.message(id, POPUP_REPOSITIONED).uint(token));
        }
        drop(
            self.output
                .message(id, POPUP_CONFIGURE)
                .int(place.x)
                .int(place.y)
                .int(place.width as i32)
                .int(place.height as i32),
        );
        drop(self.output.message(xdg, XDG_SURFACE_CONFIGURE).uint(serial));
    }

    fn content_origin(&mut self, surface: u32) -> (i32, i32) {
        match self
            .surfaces
            .get_mut(&surface)
            .and_then(|s| s.shell.as_mut())
            .map(|s| &mut s.kind)
        {
            Some(Kind::Toplevel(Toplevel { frame: Some(f), .. })) => {
                let area = f.window.on_screen(f.window.frame_of(f.view));
                (area.x, area.y)
            }
            Some(Kind::Popup(p)) => p.screen,
            _ => (0, 0),
        }
    }

    pub fn wm_base(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => self.forget(object),
            1 => {
                let id = args.new_id()?;
                self.create(id, Interface::Positioner)?;
                self.positioners.insert(id, Positioner::default());
            }
            2 => {
                let id = args.new_id()?;
                let surface = args.object()?.ok_or(invalid(object, "no surface"))?;
                if self.kind(surface)? != Interface::Surface {
                    return Err(invalid(object, "not a surface"));
                }
                let taken = self
                    .surfaces
                    .get(&surface)
                    .is_some_and(|s| s.shell.is_some() || s.sub.is_some());
                if taken {
                    return Err(Fault::Protocol {
                        object,
                        code: XDG_ERROR_ROLE,
                        text: "the surface already has a role",
                    });
                }
                self.create(id, Interface::XdgSurface)?;
                self.roles.insert(id, surface);
                self.surface_mut(surface)?.shell = Some(Shell {
                    xdg: id,
                    configured: None,
                    acked: false,
                    awaiting_ack: false,
                    kind: Kind::Bare,
                });
            }
            3 => {
                let _serial = args.uint()?;
            }
            _ => return Err(invalid(object, "unknown xdg_wm_base request")),
        }
        Ok(())
    }

    pub fn positioner(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        let p = self
            .positioners
            .get_mut(&object)
            .ok_or(invalid(object, "no positioner"))?;
        match opcode {
            0 => {
                self.positioners.remove(&object);
                self.forget(object);
            }
            1 => {
                p.size = (held_within_reach(args.int()?), held_within_reach(args.int()?));
                if p.size.0 <= 0 || p.size.1 <= 0 {
                    return Err(invalid(object, "positioner size must be positive"));
                }
            }
            2 => {
                p.anchor_rect = (
                    held_within_reach(args.int()?),
                    held_within_reach(args.int()?),
                    held_within_reach(args.int()?),
                    held_within_reach(args.int()?),
                );
                if p.anchor_rect.2 < 0 || p.anchor_rect.3 < 0 {
                    return Err(invalid(object, "anchor rectangle must not be negative"));
                }
            }
            3 => p.anchor = args.uint()?.min(8),
            4 => p.gravity = args.uint()?.min(8),
            5 => p.adjustment = args.uint()?,
            6 => p.offset = (held_within_reach(args.int()?), held_within_reach(args.int()?)),
            7 => {}
            8 => {
                let _size = (args.int()?, args.int()?);
            }
            9 => {
                let _serial = args.uint()?;
            }
            _ => return Err(invalid(object, "unknown positioner request")),
        }
        Ok(())
    }

    fn placed_popup(&mut self, ctx: &Context<'c>, parent: u32, positioner: u32) -> Result<(Rect, (i32, i32)), Fault> {
        let p = self
            .positioners
            .get(&positioner)
            .copied()
            .filter(Positioner::valid)
            .ok_or(Fault::Protocol {
                object: positioner,
                code: XDG_ERROR_INVALID_POSITIONER,
                text: "incomplete positioner",
            })?;
        let origin = self.content_origin(parent);
        let screen = ctx.connection.screen().unwrap_or_default();
        let place = p.place(origin, (screen.width, screen.height));
        Ok((place, (origin.0 + place.x, origin.1 + place.y)))
    }

    pub fn xdg_surface(
        &mut self,
        ctx: &mut Context<'c>,
        object: u32,
        opcode: u16,
        args: &mut Args,
    ) -> Result<(), Fault> {
        let surface = self
            .roles
            .get(&object)
            .copied()
            .ok_or(invalid(object, "no xdg_surface"))?;
        match opcode {
            0 => {
                if self.shell_mut(surface).is_ok_and(|s| !matches!(s.kind, Kind::Bare)) {
                    return Err(invalid(object, "destroy the role object first"));
                }
                self.roles.remove(&object);
                if let Ok(s) = self.surface_mut(surface) {
                    s.shell = None;
                }
                self.forget(object);
            }
            1 => {
                let id = args.new_id()?;
                if !matches!(self.shell_mut(surface)?.kind, Kind::Bare) {
                    return Err(invalid(object, "the xdg_surface already has a role"));
                }
                self.create(id, Interface::Toplevel)?;
                self.roles.insert(id, surface);
                self.shell_mut(surface)?.kind = Kind::Toplevel(Toplevel {
                    id,
                    title: String::new(),
                    app: String::new(),
                    frame: None,
                    decoration: None,
                    configured_size: (0, 0),
                    fills_screen: false,
                });
                self.configure_toplevel(ctx, surface);
            }
            2 => {
                let id = args.new_id()?;
                let parent = args.object()?;
                let positioner = args.object()?.ok_or(invalid(object, "no positioner"))?;
                if self.kind(positioner)? != Interface::Positioner {
                    return Err(invalid(object, "get_popup needs an xdg_positioner"));
                }
                if !matches!(self.shell_mut(surface)?.kind, Kind::Bare) {
                    return Err(invalid(object, "the xdg_surface already has a role"));
                }
                let parent = match parent {
                    Some(p) if self.kind(p)? == Interface::XdgSurface => {
                        self.roles.get(&p).copied().ok_or(invalid(object, "no parent"))?
                    }
                    Some(_) => return Err(invalid(object, "the parent must be an xdg_surface")),
                    None => return Err(invalid(object, "popups need a parent here")),
                };
                let (place, screen) = self.placed_popup(ctx, parent, positioner)?;
                self.create(id, Interface::Popup)?;
                self.roles.insert(id, surface);
                self.shell_mut(surface)?.kind = Kind::Popup(Popup {
                    id,
                    parent,
                    place,
                    screen,
                    window: None,
                    grabbed: false,
                });
                self.configure_popup(ctx, surface, None);
            }
            3 => {
                let _geometry = (args.int()?, args.int()?, args.int()?, args.int()?);
            }
            4 => {
                let serial = args.uint()?;
                let shell = self.shell_mut(surface)?;
                if shell.configured == Some(serial) {
                    shell.acked = true;
                    shell.awaiting_ack = false;
                }
            }
            _ => return Err(invalid(object, "unknown xdg_surface request")),
        }
        Ok(())
    }

    pub fn toplevel(&mut self, ctx: &mut Context<'c>, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        let surface = self.roles.get(&object).copied().ok_or(invalid(object, "no toplevel"))?;
        match opcode {
            0 => {
                self.forget_constraint_on(surface);
                self.roles.remove(&object);
                if self.pointer.on == Some(surface) {
                    self.pointer.on = None;
                }
                if let Ok(shell) = self.shell_mut(surface) {
                    shell.kind = Kind::Bare;
                    shell.acked = false;
                    shell.awaiting_ack = false;
                    shell.configured = None;
                }
                self.forget(object);
            }
            2 => {
                let title = String::from(args.string()?.unwrap_or(""));
                if let Some(t) = self.toplevel_of(surface) {
                    if let Some(f) = t.frame.as_mut() {
                        f.window
                            .set_title(if title.is_empty() { FALLBACK_TITLE } else { &title });
                    }
                    t.title = title;
                }
                self.repaint(surface);
            }
            3 => {
                let app = String::from(args.string()?.unwrap_or(""));
                if let Some(t) = self.toplevel_of(surface) {
                    if let Some(f) = t.frame.as_mut() {
                        f.window.identify(&app);
                    }
                    t.app = app;
                }
            }
            5 => {
                let (_seat, _serial) = (args.object()?, args.uint()?);
                self.begin_frame_drag(ctx, surface, None);
            }
            6 => {
                let (_seat, _serial) = (args.object()?, args.uint()?);
                let edges = args.uint()?;
                self.begin_frame_drag(ctx, surface, Some(edges));
            }
            9 => self.set_maximized(ctx, surface, true),
            10 => self.set_maximized(ctx, surface, false),
            11 => self.set_fullscreen(ctx, surface, true),
            12 => self.set_fullscreen(ctx, surface, false),
            13 => {
                if let Some(f) = self.toplevel_of(surface).and_then(|t| t.frame.as_mut()) {
                    f.window.minimize();
                }
            }
            1 | 4 | 7 | 8 => {}
            _ => return Err(invalid(object, "unknown xdg_toplevel request")),
        }
        Ok(())
    }

    fn set_maximized(&mut self, ctx: &mut Context<'c>, surface: u32, wanted: bool) {
        let Some(t) = self.toplevel_of(surface) else {
            return;
        };
        let changed = match t.frame.as_mut() {
            Some(f) if f.window.is_maximized() != wanted => f.window.toggle_maximize().is_some(),
            _ => false,
        };
        if changed {
            self.repaint(surface);
        }
        self.configure_toplevel(ctx, surface);
    }

    fn set_fullscreen(&mut self, ctx: &mut Context<'c>, surface: u32, wanted: bool) {
        let Some(t) = self.toplevel_of(surface) else {
            return;
        };
        t.fills_screen = wanted;
        let changed = match t.frame.as_mut() {
            Some(f) if f.window.is_fullscreen() != wanted => f.window.set_fullscreen(wanted).is_ok(),
            _ => false,
        };
        if changed {
            self.repaint(surface);
        }
        self.configure_toplevel(ctx, surface);
    }

    fn begin_frame_drag(&mut self, ctx: &mut Context<'c>, surface: u32, edges: Option<u32>) {
        let at = self.pointer.at;
        if self.pointer.on == Some(surface) {
            self.pointer_leave(ctx);
        }
        self.pointer.client_buttons = 0;
        let Some(f) = self.toplevel_of(surface).and_then(|t| t.frame.as_mut()) else {
            return;
        };
        f.window.set_cursor_override(None);
        match edges {
            Some(e) => f.window.begin_resize(input::resize_sides(e), at.0, at.1),
            None => f.window.begin_move(at.0, at.1),
        }
    }

    pub fn popup(&mut self, ctx: &mut Context<'c>, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        let surface = self.roles.get(&object).copied().ok_or(invalid(object, "no popup"))?;
        match opcode {
            0 => {
                self.roles.remove(&object);
                if self.pointer.on == Some(surface) {
                    self.pointer.on = None;
                }
                if self.keyboard_on == Some(surface) {
                    self.keyboard_on = None;
                }
                if let Ok(shell) = self.shell_mut(surface) {
                    shell.kind = Kind::Bare;
                    shell.acked = false;
                    shell.awaiting_ack = false;
                    shell.configured = None;
                }
                self.forget(object);
            }
            1 => {
                let (_seat, _serial) = (args.object()?, args.uint()?);
                let shown = self.popup_of(surface).map(|p| {
                    p.grabbed = true;
                    p.window.as_ref().map(Window::id)
                });
                if let Some(Some(id)) = shown {
                    self.focused_window = Some(id);
                }
            }
            2 => {
                let positioner = args.object()?.ok_or(invalid(object, "no positioner"))?;
                let token = args.uint()?;
                let parent = self
                    .popup_of(surface)
                    .map(|p| p.parent)
                    .ok_or(invalid(object, "no popup"))?;
                let (place, screen) = self.placed_popup(ctx, parent, positioner)?;
                if let Some(p) = self.popup_of(surface) {
                    p.place = place;
                    p.screen = screen;
                }
                self.configure_popup(ctx, surface, Some(token));
            }
            _ => return Err(invalid(object, "unknown xdg_popup request")),
        }
        Ok(())
    }

    pub fn settle_popups(&mut self) {
        let windows: alloc::vec::Vec<(u32, u32, bool)> = self
            .surfaces
            .values()
            .filter_map(|s| match &s.shell.as_ref()?.kind {
                Kind::Popup(p) => Some((p.id, p.window.as_ref().map_or(0, Window::id), p.grabbed)),
                _ => None,
            })
            .collect();
        let grabbed = windows.iter().any(|&(_, w, g)| g && w != 0);
        let inside = windows.iter().any(|&(_, w, _)| Some(w) == self.focused_window);
        if !grabbed || inside {
            return;
        }
        for surface in self.surfaces.values_mut() {
            if let Some(Shell {
                kind: Kind::Popup(p), ..
            }) = surface.shell.as_mut()
            {
                p.window = None;
                p.grabbed = false;
                drop(self.output.message(p.id, POPUP_DONE));
            }
        }
    }

    pub fn decoration_manager(
        &mut self,
        ctx: &mut Context<'c>,
        object: u32,
        opcode: u16,
        args: &mut Args,
    ) -> Result<(), Fault> {
        match opcode {
            0 => {
                self.forget(object);
                Ok(())
            }
            1 => {
                let id = args.new_id()?;
                let toplevel = args.object()?.ok_or(invalid(object, "no toplevel"))?;
                if self.kind(toplevel)? != Interface::Toplevel {
                    return Err(invalid(object, "decorations need an xdg_toplevel"));
                }
                let surface = self
                    .roles
                    .get(&toplevel)
                    .copied()
                    .ok_or(invalid(object, "no toplevel"))?;
                self.create(id, Interface::Decoration)?;
                self.roles.insert(id, surface);
                if let Some(t) = self.toplevel_of(surface) {
                    t.decoration = Some(id);
                }
                self.configure_toplevel(ctx, surface);
                Ok(())
            }
            _ => Err(invalid(object, "unknown decoration manager request")),
        }
    }

    pub fn decoration(
        &mut self,
        ctx: &mut Context<'c>,
        object: u32,
        opcode: u16,
        args: &mut Args,
    ) -> Result<(), Fault> {
        let surface = self
            .roles
            .get(&object)
            .copied()
            .ok_or(invalid(object, "no decoration"))?;
        match opcode {
            0 => {
                self.roles.remove(&object);
                if let Some(t) = self.toplevel_of(surface)
                    && t.decoration == Some(object)
                {
                    t.decoration = None;
                }
                self.forget(object);
            }
            1 => {
                let _mode = args.uint()?;
                self.configure_toplevel(ctx, surface);
            }
            2 => self.configure_toplevel(ctx, surface),
            _ => return Err(invalid(object, "unknown decoration request")),
        }
        Ok(())
    }

    pub fn window_event(&mut self, ctx: &mut Context<'c>, surface: u32, event: &Event) {
        if event.kind == FRAME {
            let done = self.surfaces.get_mut(&surface).map(|s| core::mem::take(&mut s.waiting));
            self.finish_frames(done.unwrap_or_default());
            return;
        }
        if event.kind == RELATIVE {
            self.relative_motion(event);
            return;
        }
        match event.kind {
            FOCUS_IN => {
                self.focused_window = Some(event.surface);
                self.keyboard_focus(ctx, Some(surface));
                self.offer_selection(ctx);
                self.activate_constraint();
            }
            FOCUS_OUT => {
                if self.focused_window == Some(event.surface) {
                    self.focused_window = None;
                }
                if self.keyboard_on == Some(surface) {
                    self.suspend_constraint();
                    self.keyboard_focus(ctx, None);
                }
            }
            _ => {}
        }
        match self.toplevel_of(surface).is_some() {
            true => self.toplevel_event(ctx, surface, event),
            false => self.popup_event(ctx, surface, event),
        }
    }

    fn toplevel_event(&mut self, ctx: &mut Context<'c>, surface: u32, event: &Event) {
        let response = match event.kind {
            ENTER | MOTION | BUTTONS | WHEEL | SCROLL | LEAVE => self.toplevel_pointer(ctx, surface, event),
            KEY => {
                let windowing = self.modifiers.logo();
                if !windowing || input::is_modifier(event.code) {
                    self.key(ctx, event);
                }
                if event.code == input::FULL_SCREEN_KEY {
                    return;
                }
                self.toplevel_of(surface)
                    .and_then(|t| t.frame.as_mut())
                    .and_then(|f| f.window.handle(*event))
            }
            FOCUS_IN | FOCUS_OUT | SCREEN => {
                if event.kind == SCREEN {
                    self.follow_screen(ctx);
                }
                let response = self
                    .toplevel_of(surface)
                    .and_then(|t| t.frame.as_mut())
                    .and_then(|f| f.window.handle(*event));
                self.configure_toplevel(ctx, surface);
                response
            }
            CLOSE_ASKED => Some(Response::Close),
            _ => None,
        };
        let resized = matches!(response, Some(Response::Resized(..)));
        match response {
            Some(Response::Close) => {
                if let Some(id) = self.toplevel_of(surface).map(|t| t.id) {
                    drop(self.output.message(id, TOPLEVEL_CLOSE));
                }
            }
            Some(Response::Resized(..)) => self.configure_toplevel(ctx, surface),
            _ => {}
        }
        let stale = self
            .toplevel_of(surface)
            .and_then(|t| t.frame.as_mut())
            .is_some_and(|f| resized || f.window.ui().is_dirty());
        if stale {
            self.repaint(surface);
        }
    }

    fn toplevel_pointer(&mut self, ctx: &mut Context<'c>, surface: u32, event: &Event) -> Option<Response> {
        let (x, y) = (event.x, event.y);
        self.pointer.at = (x, y);
        let held = self.pointer.client_buttons != 0;
        let entering = self.pointer.on != Some(surface);
        let framed = self.toplevel_of(surface)?.frame.as_mut()?;
        let area = framed.window.frame_of(framed.view);
        let busy = framed.window.is_dragging();
        let inside = event.kind != LEAVE && area.contains(x, y) && !framed.window.grips_edge(x, y);
        if busy || !(held || inside) {
            if !entering {
                self.pointer_leave(ctx);
            }
            let framed = self.toplevel_of(surface)?.frame.as_mut()?;
            framed.window.set_cursor_override(None);
            return framed.window.handle(*event);
        }
        if entering {
            let leave = Event { kind: LEAVE, ..*event };
            framed.window.handle(leave);
            self.pointer_enter(ctx, surface, (x - area.x, y - area.y));
        }
        self.pointer_input(ctx, event, (x - area.x, y - area.y));
        if event.kind == BUTTONS
            && let Some(f) = self.toplevel_of(surface).and_then(|t| t.frame.as_mut())
        {
            f.window.track_buttons(event.value);
        }
        None
    }

    fn popup_event(&mut self, ctx: &mut Context<'c>, surface: u32, event: &Event) {
        match event.kind {
            ENTER | MOTION | BUTTONS | WHEEL | SCROLL => {
                self.pointer.at = (event.x, event.y);
                if self.pointer.on != Some(surface) {
                    self.pointer_enter(ctx, surface, (event.x, event.y));
                }
                self.pointer_input(ctx, event, (event.x, event.y));
            }
            LEAVE => {
                if self.pointer.on == Some(surface) && self.pointer.client_buttons == 0 {
                    self.pointer_leave(ctx);
                }
            }
            KEY => self.key(ctx, event),
            _ => {}
        }
    }

    fn pointer_enter(&mut self, ctx: &mut Context<'c>, surface: u32, (x, y): (i32, i32)) {
        if self.pointer.on.is_some() {
            self.pointer_leave(ctx);
        }
        self.pointer.on = Some(surface);
        let serial = ctx.next_serial();
        for p in self.pointers.clone() {
            drop(
                self.output
                    .message(p, POINTER_ENTER)
                    .uint(serial)
                    .uint(surface)
                    .fixed(x as f32)
                    .fixed(y as f32),
            );
            self.pointer_frame(p);
        }
        self.apply_cursor();
    }

    pub fn pointer_leave(&mut self, ctx: &mut Context<'c>) {
        let Some(surface) = self.pointer.on.take() else {
            return;
        };
        self.pointer.client_buttons = 0;
        let serial = ctx.next_serial();
        for p in self.pointers.clone() {
            drop(self.output.message(p, POINTER_LEAVE).uint(serial).uint(surface));
            self.pointer_frame(p);
        }
    }

    fn pointer_input(&mut self, ctx: &mut Context<'c>, event: &Event, (x, y): (i32, i32)) {
        let time = now_ms();
        match event.kind {
            ENTER | MOTION => {
                for p in self.pointers.clone() {
                    drop(
                        self.output
                            .message(p, POINTER_MOTION)
                            .uint(time)
                            .fixed(x as f32)
                            .fixed(y as f32),
                    );
                    self.pointer_frame(p);
                }
            }
            BUTTONS => {
                let changed = event.value ^ self.pointer.client_buttons;
                self.pointer.client_buttons = event.value;
                for (bit, code) in input::BUTTON_CODES {
                    if changed & bit == 0 {
                        continue;
                    }
                    let serial = ctx.next_serial();
                    let state = u32::from(event.value & bit != 0);
                    for p in self.pointers.clone() {
                        drop(
                            self.output
                                .message(p, POINTER_BUTTON)
                                .uint(serial)
                                .uint(time)
                                .uint(code)
                                .uint(state),
                        );
                        self.pointer_frame(p);
                    }
                }
            }
            WHEEL => {
                let lines = event.value as i32 * event.wheel_percent();
                for p in self.pointers.clone() {
                    self.axis_source(p, AXIS_SOURCE_WHEEL);
                    drop(
                        self.output
                            .message(p, POINTER_AXIS)
                            .uint(time)
                            .uint(AXIS_VERTICAL)
                            .fixed(-(lines as f32) * input::WHEEL_STEP / PLAIN_PERCENT as f32),
                    );
                    self.pointer_frame(p);
                }
            }
            SCROLL => self.finger_scroll(event, time),
            _ => {}
        }
    }

    fn axis_source(&mut self, pointer: u32, source: u32) {
        if self.version(pointer) >= POINTER_FRAME_SINCE {
            drop(self.output.message(pointer, POINTER_AXIS_SOURCE).uint(source));
        }
    }

    fn finger_scroll(&mut self, event: &Event, time: u32) {
        let (dx, dy) = event.scroll();
        let axes = [(AXIS_VERTICAL, dy), (AXIS_HORIZONTAL, dx)];
        let phase = event.scroll_phase();
        for p in self.pointers.clone() {
            let can_stop = self.version(p) >= POINTER_FRAME_SINCE;
            let is_ending = phase == SCROLL_RELEASED && can_stop;
            if !is_ending && phase != SCROLL_MOVED {
                continue;
            }
            self.axis_source(p, AXIS_SOURCE_FINGER);
            for (axis, moved) in axes {
                if is_ending {
                    drop(self.output.message(p, POINTER_AXIS_STOP).uint(time).uint(axis));
                } else if moved != 0 {
                    let distance = moved as f32 / SCROLL_UNIT as f32;
                    drop(
                        self.output
                            .message(p, POINTER_AXIS)
                            .uint(time)
                            .uint(axis)
                            .fixed(distance),
                    );
                }
            }
            self.pointer_frame(p);
        }
    }

    pub fn confine_window(&mut self, surface: u32, mode: u8) -> bool {
        match self.toplevel_of(surface) {
            Some(Toplevel { frame: Some(f), .. }) => f.window.confine_pointer(mode).is_ok(),
            _ => false,
        }
    }

    pub fn apply_cursor(&mut self) {
        let (Some(surface), Some(cursor)) = (self.pointer.on, self.pointer.cursor) else {
            return;
        };
        match self
            .surfaces
            .get_mut(&surface)
            .and_then(|s| s.shell.as_mut())
            .map(|s| &mut s.kind)
        {
            Some(Kind::Toplevel(Toplevel { frame: Some(f), .. })) => f.window.set_cursor_override(Some(cursor)),
            Some(Kind::Popup(Popup { window: Some(w), .. })) => {
                let _ = w.cursor(cursor.code());
            }
            _ => {}
        }
    }

    fn keyboard_focus(&mut self, ctx: &mut Context<'c>, surface: Option<u32>) {
        if self.keyboard_on == surface {
            return;
        }
        if let Some(old) = self.keyboard_on.take() {
            let serial = ctx.next_serial();
            for k in self.keyboards.clone() {
                drop(self.output.message(k, KEYBOARD_LEAVE).uint(serial).uint(old));
            }
        }
        if let Some(new) = surface {
            self.keyboard_on = Some(new);
            let serial = ctx.next_serial();
            for k in self.keyboards.clone() {
                drop(self.output.message(k, KEYBOARD_ENTER).uint(serial).uint(new).array(&[]));
            }
            self.send_modifiers(ctx);
        }
    }
}
