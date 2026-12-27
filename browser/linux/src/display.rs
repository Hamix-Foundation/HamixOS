use std::collections::HashMap;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use hxdraw::{Damage, Image, ImageMut, Rect};
use wayland_wire::{Args, HEADER_BYTES, Message, Writer, header};

use crate::Event;
use crate::memory::Mapping;
use crate::socket::{receive, send_with_descriptor};

const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const FIRST_FREE: u32 = 3;
const FORMAT_XRGB: u32 = 1;
const BUFFERS: usize = 2;
const PIXEL: usize = 4;
const READ_BYTES: usize = 16 * 1024;
const TEXT: &str = "text/plain;charset=utf-8";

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Arrow = 1,
    Hand = 4,
    Text = 9,
}

#[derive(Clone, Debug)]
pub enum Input {
    Ready,
    Resized(u32, u32),
    Pointer(i32, i32),
    Left,
    Button(u32, bool),
    Wheel(f32),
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
    size: (u32, u32),
    buffers: [Buffer; BUFFERS],
    pending: Damage,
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
        self.request(toplevel, 3).string("org.hamixos.nook-browser");
        self.request(toplevel, 8).int(least.0 as i32).int(least.1 as i32);
        self.set_title(title);
        self.request(surface, 6);
        if let (Some(manager), Some(seat)) = (self.find(Object::Clipboards), self.find(Object::Seat)) {
            let clipboard = self.create(Object::Clipboard);
            self.request(manager, 1).uint(clipboard).uint(seat);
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

    pub fn minimize(&mut self) {
        if let Some(toplevel) = self.find(Object::Toplevel) {
            self.request(toplevel, 13);
        }
    }

    pub fn keep_descriptor(&mut self, descriptor: OwnedFd) {
        self.descriptors.push_back(descriptor);
    }

    pub fn copy(&mut self, text: &str) -> io::Result<()> {
        let (Some(manager), Some(device)) = (self.find(Object::Clipboards), self.find(Object::Clipboard)) else {
            return Ok(());
        };
        self.copied = Arc::from(text);
        let source = self.create(Object::Source);
        self.request(manager, 0).uint(source);
        self.request(source, 0).string(TEXT);
        let serial = self.serial;
        self.request(device, 1).uint(source).uint(serial);
        self.flush()
    }

    pub fn paste(&mut self) -> io::Result<()> {
        let Some(offer) = self.offer else {
            return Ok(());
        };
        self.flush()?;
        let (mut reader, writer) = io::pipe()?;
        self.request(offer, 1).string(TEXT);
        let sent = send_with_descriptor(&self.socket, self.writer.bytes(), &writer)?;
        self.writer.consume(sent);
        drop(writer);
        let events = self.events.clone();
        std::thread::spawn(move || {
            let mut text = String::new();
            if reader.read_to_string(&mut text).is_ok() {
                let _ = events.send(Event::Input(Input::Pasted(text)));
            }
        });
        self.flush()
    }

    fn make_pool(&mut self, size: (u32, u32)) -> io::Result<Pool> {
        let shm = self.find(Object::Shm).ok_or_else(|| missing("shared memory"))?;
        if let Some(old) = self.pool.take() {
            for buffer in old.buffers {
                self.request(buffer.id, 0);
            }
        }
        let directory = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| missing("runtime directory"))?;
        let path = PathBuf::from(directory).join(format!("nook-browser-linux-{}-{}", std::process::id(), self.next));
        let file = File::options().read(true).write(true).create_new(true).open(&path)?;
        std::fs::remove_file(&path)?;
        let bytes = size.0 as usize * size.1 as usize * PIXEL;
        file.set_len((bytes * BUFFERS) as u64)?;
        self.flush()?;
        let pool = self.create(Object::Pool);
        self.request(shm, 0).uint(pool).int((bytes * BUFFERS) as i32);
        let sent = send_with_descriptor(&self.socket, self.writer.bytes(), &file)?;
        self.writer.consume(sent);
        let mut buffers = <[Buffer; BUFFERS]>::default();
        let whole = Rect::sized(size.0, size.1);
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
                .uint(FORMAT_XRGB);
        }
        self.request(pool, 1);
        Ok(Pool {
            memory: Mapping::new(&file, bytes / PIXEL * BUFFERS)?,
            size,
            buffers,
            pending,
        })
    }

    pub fn can_show(&self) -> bool {
        let has_room = self.pool.as_ref().is_none_or(|p| p.buffers.iter().any(|b| !b.is_busy));
        self.is_ready && self.asked.is_none() && has_room
    }

    pub fn waits_for(&self) -> Option<Duration> {
        self.asked.map(|asked| asked.elapsed())
    }

    pub fn show(&mut self, image: &Image, damage: &Damage) -> io::Result<()> {
        let Some(surface) = self.find(Object::Surface).filter(|_| self.is_ready) else {
            return Ok(());
        };
        let whole = image.bounds();
        let size = (whole.width, whole.height);
        let mut pool = match self.pool.take() {
            Some(pool) if pool.size == size => pool,
            old => {
                self.pool = old;
                self.make_pool(size)?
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
                    target.copy(image, *rect, rect.x, rect.y);
                }
            }
            buffer.stale.clear();
            buffer.is_busy = true;
            self.request(surface, 1).uint(buffer.id).int(0).int(0);
            for rect in pool.pending.rects() {
                self.request(surface, 2)
                    .int(rect.x)
                    .int(rect.y)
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
            "wl_compositor" => (Object::Compositor, 1),
            "wl_shm" => (Object::Shm, 1),
            "xdg_wm_base" => (Object::Shell, 1),
            "wl_seat" => (Object::Seat, 4),
            "wp_cursor_shape_manager_v1" => (Object::Shapes, 1),
            "wl_data_device_manager" => (Object::Clipboards, 1),
            _ => return,
        };
        if self.find(object).is_some() {
            return;
        }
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
                None
            }
            (_, Some(Object::Toplevel), 1) => Some(Input::Closed),
            (_, Some(Object::ShellSurface), 0) => {
                let serial = args.uint().map_err(bad)?;
                self.request(object, 4).uint(serial);
                self.is_ready = true;
                Some(Input::Resized(self.wanted.0, self.wanted.1))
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
                Some(Input::Pointer(
                    args.int().map_err(bad)? >> 8,
                    args.int().map_err(bad)? >> 8,
                ))
            }
            (_, Some(Object::Pointer), 1) => Some(Input::Left),
            (_, Some(Object::Pointer), 2) => {
                args.uint().map_err(bad)?;
                Some(Input::Pointer(
                    args.int().map_err(bad)? >> 8,
                    args.int().map_err(bad)? >> 8,
                ))
            }
            (_, Some(Object::Pointer), 3) => {
                self.serial = args.uint().map_err(bad)?;
                args.uint().map_err(bad)?;
                Some(Input::Button(args.uint().map_err(bad)?, args.uint().map_err(bad)? != 0))
            }
            (_, Some(Object::Pointer), 4) => {
                args.uint().map_err(bad)?;
                let is_vertical = args.uint().map_err(bad)? == 0;
                let amount = args.int().map_err(bad)? as f32 / 256.0;
                is_vertical.then_some(Input::Wheel(amount))
            }
            (_, Some(Object::Keyboard), 0) => {
                self.descriptors.pop_front();
                None
            }
            (_, Some(Object::Source), 1) => {
                if let Some(descriptor) = self.descriptors.pop_front() {
                    let text = self.copied.clone();
                    std::thread::spawn(move || File::from(descriptor).write_all(text.as_bytes()));
                }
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
                if let Some(old) = std::mem::replace(&mut self.offer, chosen).filter(|old| Some(*old) != chosen) {
                    self.request(old, 2);
                    self.objects.remove(&old);
                }
                None
            }
            _ => None,
        };
        self.flush()?;
        Ok(input)
    }
}
