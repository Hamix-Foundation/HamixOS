use std::collections::HashMap;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use hxdraw::{Damage, Image, ImageMut, Rect};
use wayland_wire::{Args, HEADER_BYTES, Message, Writer, header};

use crate::Event;
use crate::frame::{Edge, Frame};
use crate::keyboard::State;
use crate::memory::{Mapping, shared_file};
use crate::socket::{receive, send_with_descriptor};

const ACTIVATION_TOKEN: &str = "XDG_ACTIVATION_TOKEN";
const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const FIRST_FREE: u32 = 3;
const FORMAT_ARGB: u32 = 0;
const SCALE_STEPS: f32 = 120.0;
const MARGIN: u32 = 24;
const RADIUS: u32 = 8;
const GRIP: u32 = 8;
const MAX_KEYMAP: usize = 1 << 20;
const KEYMAP_XKB: u32 = 1;
const MAXIMIZED: u32 = 1;
const FULLSCREEN: u32 = 2;
const ACTIVATED: u32 = 4;
const TILED: std::ops::RangeInclusive<u32> = 5..=8;
const OWN_FRAME: u32 = 1;
const SOURCE_WHEEL: u32 = 0;
const BUFFERS: usize = 2;
const MAX_PASTED: u64 = 16 << 20;
const PIXEL: usize = 4;
const READ_BYTES: usize = 16 * 1024;
const TEXT: &str = "text/plain;charset=utf-8";
const TEXTS: [&str; 3] = [TEXT, "UTF8_STRING", "text/plain"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
    Compositor,
    Shm,
    Shell,
    Seat,
    Shapes,
    Clipboards,
    Pointer,
    Keyboard,
    ShapeDevice,
    Clipboard,
    Offer,
    Source,
    Surface,
    ShellSurface,
    Toplevel,
    Buffer,
    Ready,
    Pool,
    Frame,
    Region,
    Viewporter,
    Viewport,
    Scales,
    Scale,
    Inhibitors,
    Inhibitor,
    Selections,
    Selection,
    Picked,
    Picking,
    Activation,
    Decorators,
    Decoration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Arrow = 1,
    Hand = 4,
    Text = 9,
    Right = 18,
    Top = 19,
    TopRight = 20,
    TopLeft = 21,
    Bottom = 22,
    BottomRight = 23,
    BottomLeft = 24,
    Left = 25,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stance {
    pub is_maximized: bool,
    pub is_fullscreen: bool,
    pub is_tiled: bool,
    pub is_active: bool,
    pub is_framed: bool,
}

impl Stance {
    pub const fn floats(self) -> bool {
        !self.is_maximized && !self.is_fullscreen && !self.is_tiled && !self.is_framed
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    pub amount: f32,
    pub is_smooth: bool,
    pub is_over: bool,
}

#[derive(Clone, Debug)]
pub enum Input {
    Ready,
    Resized(u32, u32, Stance),
    Scaled,
    Pointer(i32, i32),
    Left,
    Button(u32, bool),
    Wheel(Scroll),
    Keymap(String),
    Modifiers(State),
    Key(u16, bool),
    Focus(bool),
    Repeat(u32, u32),
    Pasted(String),
    Drawn,
    Closed,
}

#[derive(Default)]
struct Buffer {
    id: u32,
    is_busy: bool,
    stale: Damage,
}

struct Pool {
    memory: Mapping,
    frame: Frame,
    edge: Edge,
    buffers: [Buffer; BUFFERS],
    pending: Damage,
    is_new: bool,
}

pub struct Display {
    socket: UnixStream,
    writer: Writer,
    objects: HashMap<u32, Object>,
    next: u32,
    unused: Vec<u32>,
    pool: Option<Pool>,
    serial: u32,
    pointer_serial: u32,
    offer: Option<u32>,
    picked: Option<u32>,
    kinds: HashMap<u32, Vec<String>>,
    selected: Arc<str>,
    scale: f32,
    stance: Stance,
    is_framed: bool,
    scroll: Scroll,
    has_frames: bool,
    laid: Option<((u32, u32), Frame)>,
    descriptors: VecDeque<OwnedFd>,
    copied: Arc<str>,
    wanted: (u32, u32),
    title: String,
    is_ready: bool,
    asked: Option<Instant>,
    events: Sender<Event>,
}

fn socket_path() -> Option<PathBuf> {
    let name = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into()));
    match name.is_absolute() {
        true => Some(name),
        false => Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(name)),
    }
}

fn listen(socket: &UnixStream, events: &Sender<Event>) {
    let mut bytes = Vec::new();
    let mut part = vec![0; READ_BYTES];
    loop {
        let Ok((count @ 1.., descriptors)) = receive(socket, &mut part) else {
            let _ = events.send(Event::Gone);
            return;
        };
        for descriptor in descriptors {
            if events.send(Event::Descriptor(descriptor)).is_err() {
                return;
            }
        }
        bytes.extend_from_slice(&part[..count]);
        let mut at = 0;
        while let Ok(Some(head)) = header(&bytes[at..]) {
            let Some(body) = bytes.get(at + HEADER_BYTES..at + head.size) else {
                break;
            };
            let event = Event::Display(head.object, head.opcode, body.to_vec());
            if events.send(event).is_err() {
                return;
            }
            at += head.size;
        }
        bytes.drain(..at);
    }
}

fn missing(what: &str) -> io::Error {
    io::Error::other(format!("the Wayland server has no {what}"))
}

impl Display {
    pub fn connect(events: Sender<Event>) -> io::Result<Self> {
        let path = socket_path().ok_or_else(|| missing("socket"))?;
        let socket = UnixStream::connect(path)?;
        let (source, listener) = (socket.try_clone()?, events.clone());
        std::thread::spawn(move || listen(&source, &listener));
        let mut display = Self {
            socket,
            writer: Writer::default(),
            objects: HashMap::new(),
            next: FIRST_FREE,
            unused: Vec::new(),
            pool: None,
            serial: 0,
            pointer_serial: 0,
            offer: None,
            picked: None,
            kinds: HashMap::new(),
            selected: Arc::from(""),
            scale: 1.0,
            stance: Stance::default(),
            is_framed: false,
            scroll: Scroll::default(),
            has_frames: false,
            laid: None,
            descriptors: VecDeque::new(),
            copied: Arc::from(""),
            wanted: (0, 0),
            title: String::new(),
            is_ready: false,
            asked: None,
            events,
        };
        display.request(DISPLAY, 1).uint(REGISTRY);
        let ready = display.create(Object::Ready);
        display.request(DISPLAY, 0).uint(ready);
        display.flush()?;
        Ok(display)
    }

    fn request(&mut self, object: u32, opcode: u16) -> Message<'_> {
        self.writer.message(object, opcode)
    }

    fn create(&mut self, object: Object) -> u32 {
        let id = self.unused.pop().unwrap_or_else(|| {
            self.next += 1;
            self.next - 1
        });
        self.objects.insert(id, object);
        id
    }

    fn find(&self, object: Object) -> Option<u32> {
        self.objects.iter().find(|(_, o)| **o == object).map(|(id, _)| *id)
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.socket.write_all(self.writer.bytes())?;
        self.writer = Writer::default();
        Ok(())
    }

    pub fn open(&mut self, title: &str, least: (u32, u32)) -> io::Result<()> {
        let compositor = self.find(Object::Compositor).ok_or_else(|| missing("compositor"))?;
        let shell = self.find(Object::Shell).ok_or_else(|| missing("xdg-shell"))?;
        self.find(Object::Shm).ok_or_else(|| missing("shared memory"))?;
        let surface = self.create(Object::Surface);
        self.request(compositor, 0).uint(surface);
        let shell_surface = self.create(Object::ShellSurface);
        self.request(shell, 2).uint(shell_surface).uint(surface);
        let toplevel = self.create(Object::Toplevel);
        self.request(shell_surface, 1).uint(toplevel);
        self.request(toplevel, 3).string("nook-browser");
        self.request(toplevel, 8).int(least.0 as i32).int(least.1 as i32);
        self.set_title(title);
        if let Some(manager) = self.find(Object::Decorators) {
            let decoration = self.create(Object::Decoration);
            self.request(manager, 1).uint(decoration).uint(toplevel);
            self.request(decoration, 1).uint(OWN_FRAME);
        }
        self.request(surface, 6);
        if let Some(seat) = self.find(Object::Seat) {
            for (manager, device) in [
                (Object::Clipboards, Object::Clipboard),
                (Object::Selections, Object::Selection),
            ] {
                if let Some(manager) = self.find(manager) {
                    let device = self.create(device);
                    self.request(manager, 1).uint(device).uint(seat);
                }
            }
        }
        if let Some(viewporter) = self.find(Object::Viewporter) {
            for (manager, made) in [
                (Some(viewporter), Object::Viewport),
                (self.find(Object::Scales), Object::Scale),
            ] {
                if let Some(manager) = manager {
                    let made = self.create(made);
                    self.request(manager, 1).uint(made).uint(surface);
                }
            }
        }
        if let (Some(activation), Ok(token)) = (self.find(Object::Activation), std::env::var(ACTIVATION_TOKEN)) {
            self.request(activation, 2).string(&token).uint(surface);
        }
        self.flush()
    }

    pub fn set_title(&mut self, title: &str) {
        if self.title == title {
            return;
        }
        if let Some(toplevel) = self.find(Object::Toplevel) {
            self.title = title.into();
            let end = title.char_indices().nth(200).map_or(title.len(), |(at, _)| at);
            self.request(toplevel, 2).string(&title[..end].replace('\0', ""));
        }
    }

    pub fn set_cursor(&mut self, shape: Shape) {
        if let Some(device) = self.find(Object::ShapeDevice) {
            let serial = self.pointer_serial;
            self.request(device, 1).uint(serial).uint(shape as u32);
        }
    }

    pub fn drag(&mut self) {
        if let (Some(toplevel), Some(seat)) = (self.find(Object::Toplevel), self.find(Object::Seat)) {
            let serial = self.serial;
            self.request(toplevel, 5).uint(seat).uint(serial);
        }
    }

    pub fn resize_from(&mut self, edges: u32) {
        if let (Some(toplevel), Some(seat)) = (self.find(Object::Toplevel), self.find(Object::Seat)) {
            let serial = self.serial;
            self.request(toplevel, 6).uint(seat).uint(serial).uint(edges);
        }
    }

    pub fn set_maximized(&mut self, is_maximized: bool) {
        if let Some(toplevel) = self.find(Object::Toplevel) {
            self.request(toplevel, if is_maximized { 9 } else { 10 });
        }
    }

    pub fn set_fullscreen(&mut self, is_fullscreen: bool) {
        if let Some(toplevel) = self.find(Object::Toplevel) {
            match is_fullscreen {
                true => drop(self.request(toplevel, 11).uint(0)),
                false => drop(self.request(toplevel, 12)),
            }
        }
    }

    pub fn show_window_menu(&mut self, (x, y): (i32, i32)) {
        if let (Some(toplevel), Some(seat)) = (self.find(Object::Toplevel), self.find(Object::Seat)) {
            let serial = self.serial;
            self.request(toplevel, 4).uint(seat).uint(serial).int(x).int(y);
        }
    }

    pub fn keep_awake(&mut self, is_awake: bool) {
        match (self.find(Object::Inhibitor), is_awake) {
            (Some(inhibitor), false) => {
                self.request(inhibitor, 0);
                self.objects.remove(&inhibitor);
            }
            (None, true) => {
                if let (Some(manager), Some(surface)) = (self.find(Object::Inhibitors), self.find(Object::Surface)) {
                    let inhibitor = self.create(Object::Inhibitor);
                    self.request(manager, 1).uint(inhibitor).uint(surface);
                }
            }
            _ => {}
        }
    }

    pub const fn scale(&self) -> f32 {
        self.scale
    }

    fn margin(&self) -> u32 {
        if self.stance.floats() { MARGIN } else { 0 }
    }

    fn scaled(&self, length: u32) -> u32 {
        (length as f32 * self.scale).round() as u32
    }

    fn frame(&self, size: (u32, u32)) -> Frame {
        let margin = self.margin();
        let inner = |length: u32| (self.scaled(length + 2 * margin) - 2 * self.scaled(margin)).max(1);
        Frame {
            size: (inner(size.0), inner(size.1)),
            margin: self.scaled(margin),
            radius: if margin > 0 { self.scaled(RADIUS) } else { 0 },
        }
    }

    pub fn pixels(&self, size: (u32, u32)) -> (u32, u32) {
        self.frame(size).size
    }

    fn region(&mut self, inset: i32, size: (u32, u32)) -> Option<u32> {
        let compositor = self.find(Object::Compositor)?;
        let region = self.create(Object::Region);
        self.request(compositor, 1).uint(region);
        let extent = |length: u32| (length as i32 - 2 * inset).max(1);
        self.request(region, 1)
            .int(inset)
            .int(inset)
            .int(extent(size.0))
            .int(extent(size.1));
        Some(region)
    }

    fn lay_out(&mut self, surface: u32, size: (u32, u32), frame: Frame) {
        if self.laid.replace((size, frame)) == Some((size, frame)) {
            return;
        }
        let margin = self.margin();
        let outer = (size.0 + 2 * margin, size.1 + 2 * margin);
        if let Some(shell) = self.find(Object::ShellSurface) {
            self.request(shell, 3)
                .int(margin as i32)
                .int(margin as i32)
                .int(size.0 as i32)
                .int(size.1 as i32);
        }
        if let Some(viewport) = self.find(Object::Viewport) {
            self.request(viewport, 2).int(outer.0 as i32).int(outer.1 as i32);
        }
        let rounded = if margin > 0 { RADIUS } else { 0 };
        for (request, inset) in [(4, margin + rounded), (5, margin.saturating_sub(GRIP))] {
            if let Some(region) = self.region(inset as i32, outer) {
                self.request(surface, request).uint(region);
                self.request(region, 0);
                self.objects.remove(&region);
            }
        }
    }

    pub fn minimize(&mut self) {
        if let Some(toplevel) = self.find(Object::Toplevel) {
            self.request(toplevel, 13);
        }
    }

    pub fn keep_descriptor(&mut self, descriptor: OwnedFd) {
        self.descriptors.push_back(descriptor);
    }

    pub fn copy(&mut self, text: &str) -> io::Result<()> {
        self.copied = Arc::from(text);
        self.offer_text((Object::Clipboards, Object::Clipboard, Object::Source), 1)
    }

    pub fn select(&mut self, text: &str) -> io::Result<()> {
        self.selected = Arc::from(text);
        self.offer_text((Object::Selections, Object::Selection, Object::Picking), 0)
    }

    fn offer_text(&mut self, (manager, device, source): (Object, Object, Object), request: u16) -> io::Result<()> {
        let (Some(manager), Some(device)) = (self.find(manager), self.find(device)) else {
            return Ok(());
        };
        let source = self.create(source);
        self.request(manager, 0).uint(source);
        for kind in TEXTS {
            self.request(source, 0).string(kind);
        }
        let serial = self.serial;
        self.request(device, request).uint(source).uint(serial);
        self.flush()
    }

    pub fn paste(&mut self) -> io::Result<()> {
        self.receive(self.offer, 1)
    }

    pub fn paste_selection(&mut self) -> io::Result<()> {
        self.receive(self.picked, 0)
    }

    fn receive(&mut self, offer: Option<u32>, request: u16) -> io::Result<()> {
        let kinds = offer.and_then(|offer| self.kinds.get(&offer));
        let kind = TEXTS
            .into_iter()
            .find(|kind| kinds.is_some_and(|all| all.iter().any(|k| k == kind)));
        let (Some(offer), Some(kind)) = (offer, kind) else {
            return Ok(());
        };
        self.flush()?;
        let (mut reader, writer) = io::pipe()?;
        self.request(offer, request).string(kind);
        let sent = send_with_descriptor(&self.socket, self.writer.bytes(), &writer)?;
        self.writer.consume(sent);
        drop(writer);
        let events = self.events.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if reader.by_ref().take(MAX_PASTED).read_to_end(&mut bytes).is_ok() {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let _ = events.send(Event::Input(Input::Pasted(text)));
            }
        });
        self.flush()
    }

    fn give(&mut self, text: Arc<str>) {
        if let Some(descriptor) = self.descriptors.pop_front() {
            std::thread::spawn(move || File::from(descriptor).write_all(text.as_bytes()));
        }
    }

    fn choose(&mut self, chosen: Option<u32>, old: Option<u32>, destroy: u16) -> Option<u32> {
        if let Some(old) = old.filter(|old| Some(*old) != chosen) {
            self.request(old, destroy);
            self.objects.remove(&old);
            self.kinds.remove(&old);
        }
        chosen
    }

    fn keymap(&mut self, format: u32, size: usize) -> Option<Input> {
        let file = File::from(self.descriptors.pop_front()?);
        if format != KEYMAP_XKB || size > MAX_KEYMAP {
            return None;
        }
        let mut bytes = vec![0; size];
        file.read_exact_at(&mut bytes, 0).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        Some(Input::Keymap(text.trim_end_matches('\0').into()))
    }

    fn take_scroll(&mut self) -> Option<Input> {
        let scroll = std::mem::take(&mut self.scroll);
        (scroll.amount != 0.0 || scroll.is_over).then_some(Input::Wheel(scroll))
    }

    fn make_pool(&mut self, frame: Frame) -> io::Result<Pool> {
        let size = frame.outer();
        let shm = self.find(Object::Shm).ok_or_else(|| missing("shared memory"))?;
        if let Some(old) = self.pool.take() {
            for buffer in old.buffers {
                self.request(buffer.id, 0);
            }
        }
        let bytes = size.0 as usize * size.1 as usize * PIXEL;
        let file = shared_file(bytes * BUFFERS)?;
        self.flush()?;
        let pool = self.create(Object::Pool);
        self.request(shm, 0).uint(pool).int((bytes * BUFFERS) as i32);
        let sent = send_with_descriptor(&self.socket, self.writer.bytes(), &file)?;
        self.writer.consume(sent);
        let mut buffers = <[Buffer; BUFFERS]>::default();
        let whole = Rect::sized(frame.size.0, frame.size.1);
        let mut pending = Damage::new();
        pending.add(whole);
        for (index, buffer) in buffers.iter_mut().enumerate() {
            buffer.stale.add(whole);
            buffer.id = self.create(Object::Buffer);
            let (width, height) = (size.0 as i32, size.1 as i32);
            self.request(pool, 0)
                .uint(buffer.id)
                .int((index * bytes) as i32)
                .int(width)
                .int(height)
                .int(width * PIXEL as i32)
                .uint(FORMAT_ARGB);
        }
        self.request(pool, 1);
        let mut memory = Mapping::new(&file, bytes / PIXEL * BUFFERS)?;
        let (first, second) = memory.pixels().split_at_mut(bytes / PIXEL);
        let mut target = ImageMut::new(first, size.0, size.1, size.0 as usize)
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let edge = Edge::paint(frame, &mut target);
        second.copy_from_slice(first);
        Ok(Pool {
            memory,
            frame,
            edge,
            buffers,
            pending,
            is_new: true,
        })
    }

    pub fn can_show(&self) -> bool {
        let has_room = self.pool.as_ref().is_none_or(|p| p.buffers.iter().any(|b| !b.is_busy));
        self.is_ready && self.asked.is_none() && has_room
    }

    pub fn waits_for(&self) -> Option<Duration> {
        self.asked.map(|asked| asked.elapsed())
    }

    pub fn show(&mut self, image: &Image, damage: &Damage, logical: (u32, u32)) -> io::Result<()> {
        let Some(surface) = self.find(Object::Surface).filter(|_| self.is_ready) else {
            return Ok(());
        };
        let frame = self.frame(logical);
        if image.bounds() != Rect::sized(frame.size.0, frame.size.1) {
            return Ok(());
        }
        let size = frame.outer();
        let mut pool = match self.pool.take() {
            Some(pool) if pool.frame == frame => pool,
            old => {
                self.pool = old;
                self.make_pool(frame)?
            }
        };
        for rect in damage.rects() {
            pool.pending.add(*rect);
            pool.buffers.iter_mut().for_each(|b| b.stale.add(*rect));
        }
        let free = pool.buffers.iter().position(|b| !b.is_busy);
        if let Some(index) = free {
            let buffer = &mut pool.buffers[index];
            let length = size.0 as usize * size.1 as usize;
            let pixels = &mut pool.memory.pixels()[index * length..(index + 1) * length];
            if let Ok(mut target) = ImageMut::new(pixels, size.0, size.1, size.0 as usize) {
                for rect in buffer.stale.rects() {
                    pool.edge.put(&mut target, image, *rect);
                }
            }
            buffer.stale.clear();
            buffer.is_busy = true;
            let id = buffer.id;
            self.lay_out(surface, logical, frame);
            self.request(surface, 1).uint(id).int(0).int(0);
            if pool.is_new {
                pool.pending.add(Rect::sized(size.0, size.1));
                pool.is_new = false;
            }
            for rect in pool.pending.rects() {
                self.request(surface, 9)
                    .int(rect.x + frame.margin as i32)
                    .int(rect.y + frame.margin as i32)
                    .int(rect.width as i32)
                    .int(rect.height as i32);
            }
            pool.pending.clear();
            let frame = self.create(Object::Frame);
            self.request(surface, 3).uint(frame);
            self.request(surface, 6);
            self.asked = Some(Instant::now());
        }
        self.pool = Some(pool);
        self.flush()
    }

    fn bind(&mut self, name: u32, interface: &str, version: u32) {
        let (object, wanted) = match interface {
            "wl_compositor" => (Object::Compositor, 4),
            "wl_shm" => (Object::Shm, 1),
            "xdg_wm_base" => (Object::Shell, 2),
            "wl_seat" => (Object::Seat, 5),
            "wp_cursor_shape_manager_v1" => (Object::Shapes, 1),
            "wl_data_device_manager" => (Object::Clipboards, 1),
            "wp_viewporter" => (Object::Viewporter, 1),
            "wp_fractional_scale_manager_v1" => (Object::Scales, 1),
            "zwp_idle_inhibit_manager_v1" => (Object::Inhibitors, 1),
            "zwp_primary_selection_device_manager_v1" => (Object::Selections, 1),
            "xdg_activation_v1" => (Object::Activation, 1),
            "zxdg_decoration_manager_v1" => (Object::Decorators, 1),
            _ => return,
        };
        if self.find(object).is_some() {
            return;
        }
        self.has_frames |= object == Object::Seat && version >= 5;
        let id = self.create(object);
        self.request(REGISTRY, 0)
            .uint(name)
            .string(interface)
            .uint(version.min(wanted))
            .uint(id);
    }

    fn take_devices(&mut self, seat: u32, capabilities: u32) {
        const POINTER: u32 = 1;
        const KEYBOARD: u32 = 2;
        if capabilities & POINTER != 0 && self.find(Object::Pointer).is_none() {
            let pointer = self.create(Object::Pointer);
            self.request(seat, 0).uint(pointer);
            if let Some(shapes) = self.find(Object::Shapes) {
                let device = self.create(Object::ShapeDevice);
                self.request(shapes, 1).uint(device).uint(pointer);
            }
        }
        if capabilities & KEYBOARD != 0 && self.find(Object::Keyboard).is_none() {
            let keyboard = self.create(Object::Keyboard);
            self.request(seat, 1).uint(keyboard);
        }
        for (bit, object, release) in [
            (POINTER, Object::ShapeDevice, 0),
            (POINTER, Object::Pointer, 1),
            (KEYBOARD, Object::Keyboard, 0),
        ] {
            if let Some(gone) = self.find(object).filter(|_| capabilities & bit == 0) {
                self.request(gone, release);
                self.objects.remove(&gone);
            }
        }
    }

    pub fn handle(&mut self, object: u32, opcode: u16, body: &[u8]) -> io::Result<Option<Input>> {
        let bad = |_| io::Error::from(io::ErrorKind::InvalidData);
        let mut args = Args::new(body);
        let known = self.objects.get(&object).copied();
        let input = match (object, known, opcode) {
            (DISPLAY, _, 0) => {
                args.uint().and_then(|_| args.uint()).map_err(bad)?;
                let text = args.string().map_err(bad)?.unwrap_or_default();
                return Err(io::Error::other(format!("the Wayland server says: {text}")));
            }
            (DISPLAY, _, 1) => {
                let id = args.uint().map_err(bad)?;
                self.objects.remove(&id);
                self.unused.push(id);
                None
            }
            (REGISTRY, _, 0) => {
                let name = args.uint().map_err(bad)?;
                let interface = args.string().map_err(bad)?.unwrap_or_default();
                let version = args.uint().map_err(bad)?;
                self.bind(name, interface, version);
                None
            }
            (_, Some(Object::Ready), 0) => Some(Input::Ready),
            (_, Some(Object::Shell), 0) => {
                let serial = args.uint().map_err(bad)?;
                self.request(object, 3).uint(serial);
                None
            }
            (_, Some(Object::Seat), 0) => {
                self.take_devices(object, args.uint().map_err(bad)?);
                None
            }
            (_, Some(Object::Toplevel), 0) => {
                self.wanted = (args.uint().map_err(bad)?, args.uint().map_err(bad)?);
                let states: Vec<u32> = args
                    .array()
                    .map_err(bad)?
                    .as_chunks()
                    .0
                    .iter()
                    .map(|state| u32::from_ne_bytes(*state))
                    .collect();
                self.stance = Stance {
                    is_maximized: states.contains(&MAXIMIZED),
                    is_fullscreen: states.contains(&FULLSCREEN),
                    is_tiled: states.iter().any(|state| TILED.contains(state)),
                    is_active: states.contains(&ACTIVATED),
                    is_framed: self.is_framed,
                };
                None
            }
            (_, Some(Object::Toplevel), 1) => Some(Input::Closed),
            (_, Some(Object::ShellSurface), 0) => {
                let serial = args.uint().map_err(bad)?;
                self.request(object, 4).uint(serial);
                self.is_ready = true;
                self.stance.is_framed = self.is_framed;
                Some(Input::Resized(self.wanted.0, self.wanted.1, self.stance))
            }
            (_, Some(Object::Decoration), 0) => {
                self.is_framed = args.uint().map_err(bad)? != OWN_FRAME;
                None
            }
            (_, Some(Object::Scale), 0) => {
                let scale = args.uint().map_err(bad)? as f32 / SCALE_STEPS;
                self.scale = scale.clamp(1.0, 4.0);
                Some(Input::Scaled)
            }
            (_, Some(Object::Buffer), 0) => {
                let buffers = self.pool.iter_mut().flat_map(|p| &mut p.buffers);
                buffers.filter(|b| b.id == object).for_each(|b| b.is_busy = false);
                Some(Input::Drawn)
            }
            (_, Some(Object::Frame), 0) => {
                self.asked = None;
                Some(Input::Drawn)
            }
            (_, Some(Object::Pointer), 0) => {
                self.pointer_serial = args.uint().map_err(bad)?;
                args.uint().map_err(bad)?;
                let (x, y) = (args.int().map_err(bad)? >> 8, args.int().map_err(bad)? >> 8);
                let margin = self.margin() as i32;
                Some(Input::Pointer(x - margin, y - margin))
            }
            (_, Some(Object::Pointer), 1) => Some(Input::Left),
            (_, Some(Object::Pointer), 2) => {
                args.uint().map_err(bad)?;
                let (x, y) = (args.int().map_err(bad)? >> 8, args.int().map_err(bad)? >> 8);
                let margin = self.margin() as i32;
                Some(Input::Pointer(x - margin, y - margin))
            }
            (_, Some(Object::Pointer), 3) => {
                self.serial = args.uint().map_err(bad)?;
                args.uint().map_err(bad)?;
                Some(Input::Button(args.uint().map_err(bad)?, args.uint().map_err(bad)? != 0))
            }
            (_, Some(Object::Pointer), 4) => {
                args.uint().map_err(bad)?;
                let is_vertical = args.uint().map_err(bad)? == 0;
                if is_vertical {
                    self.scroll.amount += args.int().map_err(bad)? as f32 / 256.0;
                }
                if self.has_frames { None } else { self.take_scroll() }
            }
            (_, Some(Object::Pointer), 5) => self.take_scroll(),
            (_, Some(Object::Pointer), 6) => {
                self.scroll.is_smooth = args.uint().map_err(bad)? != SOURCE_WHEEL;
                None
            }
            (_, Some(Object::Pointer), 7) => {
                self.scroll.is_over = true;
                None
            }
            (_, Some(Object::Keyboard), 0) => {
                let format = args.uint().map_err(bad)?;
                self.keymap(format, args.uint().map_err(bad)? as usize)
            }
            (_, Some(Object::Keyboard), 4) => {
                args.uint().map_err(bad)?;
                Some(Input::Modifiers(State {
                    depressed: args.uint().map_err(bad)?,
                    latched: args.uint().map_err(bad)?,
                    locked: args.uint().map_err(bad)?,
                    group: args.uint().map_err(bad)?,
                }))
            }
            (_, Some(Object::Source), 1) => {
                self.give(self.copied.clone());
                None
            }
            (_, Some(Object::Picking), 0) => {
                self.give(self.selected.clone());
                None
            }
            (_, Some(Object::Picking), 1) => {
                self.request(object, 1);
                self.objects.remove(&object);
                None
            }
            (_, Some(Object::Offer | Object::Picked), 0) => {
                let kind = args.string().map_err(bad)?.unwrap_or_default().into();
                self.kinds.entry(object).or_default().push(kind);
                None
            }
            (_, Some(Object::Selection), 0) => {
                self.objects.insert(args.uint().map_err(bad)?, Object::Picked);
                None
            }
            (_, Some(Object::Selection), 1) => {
                let chosen = args.object().map_err(bad)?;
                self.picked = self.choose(chosen, self.picked, 1);
                None
            }
            (_, Some(Object::Source), 2) => {
                self.request(object, 1);
                self.objects.remove(&object);
                None
            }
            (_, Some(Object::Keyboard), 1) => Some(Input::Focus(true)),
            (_, Some(Object::Keyboard), 2) => Some(Input::Focus(false)),
            (_, Some(Object::Keyboard), 3) => {
                self.serial = args.uint().map_err(bad)?;
                args.uint().map_err(bad)?;
                let code = args.uint().map_err(bad)? as u16;
                Some(Input::Key(code, args.uint().map_err(bad)? != 0))
            }
            (_, Some(Object::Keyboard), 5) => Some(Input::Repeat(args.uint().map_err(bad)?, args.uint().map_err(bad)?)),
            (_, Some(Object::Clipboard), 0) => {
                self.objects.insert(args.uint().map_err(bad)?, Object::Offer);
                None
            }
            (_, Some(Object::Clipboard), 5) => {
                let chosen = args.object().map_err(bad)?;
                self.offer = self.choose(chosen, self.offer, 2);
                None
            }
            _ => None,
        };
        self.flush()?;
        Ok(input)
    }
}
