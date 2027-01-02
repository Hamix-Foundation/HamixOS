use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::ops::Range;

use hxdisplay::Connection;
use hxdraw::{ImageMut, Rect};
use hxproto::genuine::same_object;
use hxproto::vfs::{self, IO_BYTES, READY_READ, READY_WRITE};
use hxproto::window::{Event, Size};
use hxproto::{Bytes, Cap};
use hxrt::ipc::Notification;
use hxrt::println;
use hxrt::space;
use nook_ui::Cursor;
use wayland_wire::{Args, HEADER_BYTES, WireError, Writer, header};

use crate::data::Transfers;
use crate::input::{self, Modifiers};
use crate::keymap::Keymap;
use crate::memory::{Allowance, Mapping};
use crate::protocol::*;
use crate::shell::{Positioner, Shell};
use crate::surface::{Content, Image, Sub};
use crate::watch::{TRANSFER_BIT, Watch};

const MAX_INPUT: usize = 64 * 1024;
const MAX_OBJECTS: usize = 4096;
const MAX_UNREAD_BYTES: usize = 1 << 20;
const MAX_MAPPED_BYTES: usize = 512 << 20;
pub const SERVER_IDS: u32 = 0xff00_0000;
const BYTES_PER_PIXEL: i32 = 4;

#[derive(Debug)]
pub enum Fault {
    Closed,
    Wire(WireError),
    Protocol { object: u32, code: u32, text: &'static str },
}

impl From<WireError> for Fault {
    fn from(e: WireError) -> Self {
        Self::Wire(e)
    }
}

pub const fn invalid(object: u32, text: &'static str) -> Fault {
    Fault::Protocol {
        object,
        code: ERROR_INVALID_METHOD,
        text,
    }
}

pub const fn unsupported(object: u32, text: &'static str) -> Fault {
    Fault::Protocol {
        object,
        code: ERROR_IMPLEMENTATION,
        text,
    }
}

pub struct Context<'c> {
    pub connection: &'c Connection,
    pub keymap: Keymap,
    pub root: &'c vfs::Client,
    serial: u32,
}

impl<'c> Context<'c> {
    pub const fn new(connection: &'c Connection, keymap: Keymap, root: &'c vfs::Client) -> Self {
        Self {
            connection,
            keymap,
            root,
            serial: 0,
        }
    }

    pub const fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }
}

const HELD_BUFFERS_NEEDED: usize = 3;
const COMPARED_RUN: usize = 16;
const OPAQUE_ALPHA: u32 = 0xff00_0000;
const FRAME_NS: u64 = 16_666_667;

pub struct Buffer {
    pool: Rc<Mapping>,
    offset: usize,
    width: u32,
    height: u32,
    stride: usize,
    opaque: bool,
}

fn copy_changed(target: &mut [u32], source: &[[u8; 4]], forced: u32) -> Option<Range<usize>> {
    let mut span: Option<Range<usize>> = None;
    let runs = target.chunks_mut(COMPARED_RUN).zip(source.chunks(COMPARED_RUN));
    for (index, (old, new)) in runs.enumerate() {
        let pixels = || new.iter().map(|&bytes| u32::from_ne_bytes(bytes) | forced);
        let difference = pixels().zip(old.iter()).fold(0, |all, (n, &o)| all | (n ^ o));
        if difference == 0 {
            continue;
        }
        let start = index * COMPARED_RUN;
        let end = start + old.len();
        old.iter_mut().zip(pixels()).for_each(|(o, n)| *o = n);
        span = Some(span.map_or(start, |s| s.start)..end);
    }
    span
}

impl Buffer {
    fn row(&self, y: usize) -> Option<&[[u8; 4]]> {
        let row_bytes = self.width as usize * BYTES_PER_PIXEL as usize;
        let row = self.pool.bytes(self.offset + y * self.stride, row_bytes)?;
        Some(row.as_chunks().0)
    }

    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    const fn forced_alpha(&self) -> u32 {
        if self.opaque { OPAQUE_ALPHA } else { 0 }
    }

    pub fn snapshot(&self) -> Image {
        let mut image = Image::blank(self.width, self.height);
        self.copy_rows(&mut image);
        image
    }

    pub fn copy_into(&self, target: &mut ImageMut, area: Rect) -> Option<Rect> {
        let visible = area.intersect(&target.bounds());
        let (left, top) = ((visible.x - area.x) as usize, (visible.y - area.y) as usize);
        let columns = visible.x as usize..visible.x as usize + visible.width as usize;
        let mut changed: Option<Rect> = None;
        for line in 0..visible.height.min(self.height.saturating_sub(top as u32)) {
            let source = self.row(top + line as usize)?.get(left..)?;
            let y = visible.y as u32 + line;
            let Some(span) = copy_changed(&mut target.row_mut(y)[columns.clone()], source, self.forced_alpha()) else {
                continue;
            };
            let row = Rect::new(visible.x + span.start as i32, y as i32, span.len() as u32, 1);
            changed = Some(changed.map_or(row, |c| c.union(&row)));
        }
        changed
    }

    fn update(&self, image: &mut Image) -> Option<Rect> {
        if (image.width, image.height) != (self.width, self.height) {
            *image = Image::blank(self.width, self.height);
            self.copy_rows(image);
            return Some(Rect::sized(self.width, self.height));
        }
        self.copy_rows(image)
    }

    fn copy_rows(&self, image: &mut Image) -> Option<Rect> {
        let forced = self.forced_alpha();
        let mut changed: Option<Rect> = None;
        for (y, target) in image.pixels.chunks_exact_mut(self.width as usize).enumerate() {
            let Some(span) = copy_changed(target, self.row(y)?, forced) else {
                continue;
            };
            let line = Rect::new(span.start as i32, y as i32, span.len() as u32, 1);
            changed = Some(changed.map_or(line, |c| c.union(&line)));
        }
        changed
    }
}

#[derive(Default)]
pub struct Surface<'c> {
    attached: Option<Option<u32>>,
    callbacks: Vec<u32>,
    pub waiting: Vec<u32>,
    pub content: Option<Content>,
    pub composed: Option<Content>,
    pub sub: Option<Sub>,
    pub children: Vec<u32>,
    pub shell: Option<Shell<'c>>,
}

#[derive(Default)]
pub struct Pointer {
    pub on: Option<u32>,
    pub at: (i32, i32),
    pub client_buttons: u32,
    pub cursor: Option<Cursor>,
}

pub struct Client<'c> {
    pub number: u32,
    socket: vfs::Client,
    watch: Watch,
    input: Vec<u8>,
    pub output: Writer,
    objects: BTreeMap<u32, Interface>,
    versions: BTreeMap<u32, u32>,
    pub surfaces: BTreeMap<u32, Surface<'c>>,
    pub roles: BTreeMap<u32, u32>,
    pub positioners: BTreeMap<u32, Positioner>,
    pools: BTreeMap<u32, Rc<Mapping>>,
    buffers: BTreeMap<u32, Rc<Buffer>>,
    pub pointers: Vec<u32>,
    pub relative_pointers: Vec<u32>,
    pub constraint: Option<crate::constraints::Constraint>,
    pub keyboards: Vec<u32>,
    outputs: Vec<(u32, u32)>,
    described: Size,
    pub modifiers: Modifiers,
    pub pointer: Pointer,
    pub focused_window: Option<u32>,
    pub keyboard_on: Option<u32>,
    pub transfers: Transfers,
    next_server_id: u32,
    finished: Vec<u32>,
    mapped: Rc<Allowance>,
    next_frame: u64,
}

const fn following_frame(due: u64, now: u64) -> u64 {
    match now - due < FRAME_NS {
        true => due + FRAME_NS,
        false => now + FRAME_NS,
    }
}

pub fn now_ms() -> u32 {
    (hxrt::time::monotonic_ns() / 1_000_000) as u32
}

impl<'c> Client<'c> {
    pub fn new(number: u32, socket: vfs::Client, watch: Watch) -> Self {
        let mut objects = BTreeMap::new();
        objects.insert(DISPLAY_ID, Interface::Display);
        Self {
            number,
            socket,
            watch,
            input: Vec::new(),
            output: Writer::default(),
            objects,
            versions: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            roles: BTreeMap::new(),
            positioners: BTreeMap::new(),
            pools: BTreeMap::new(),
            buffers: BTreeMap::new(),
            pointers: Vec::new(),
            relative_pointers: Vec::new(),
            constraint: None,
            keyboards: Vec::new(),
            outputs: Vec::new(),
            described: Size::default(),
            modifiers: Modifiers::default(),
            pointer: Pointer::default(),
            focused_window: None,
            keyboard_on: None,
            transfers: Transfers::default(),
            next_server_id: SERVER_IDS,
            finished: Vec::new(),
            mapped: Rc::new(Allowance::new(MAX_MAPPED_BYTES)),
            next_frame: 0,
        }
    }

    pub const fn watch_bit(&self) -> u32 {
        self.watch.bit()
    }

    pub fn arm(&mut self, transfer_waker: Notification) -> bool {
        let wanted = READY_READ | if self.output.is_empty() { 0 } else { READY_WRITE };
        let socket_ready = self.watch.arm(&self.socket, wanted);
        let transfer_ready = self.transfers.arm(transfer_waker);
        socket_ready || transfer_ready
    }

    pub fn fired(&mut self, badges: usize) {
        self.watch.fired(badges);
        if badges & 1 << TRANSFER_BIT != 0 {
            self.transfers.fired();
        }
    }

    pub fn receive(&mut self, ctx: &mut Context<'c>) -> Result<(), Fault> {
        loop {
            match self.socket.read_now(IO_BYTES as u32) {
                Ok(data) if data.as_slice().is_empty() => return Err(Fault::Closed),
                Ok(data) => {
                    self.input.extend_from_slice(data.as_slice());
                    if self.input.len() > MAX_INPUT {
                        return Err(Fault::Wire(WireError::BadSize));
                    }
                }
                Err(vfs::Error::WouldBlock) => break,
                Err(_) => return Err(Fault::Closed),
            }
        }
        let mut at = 0;
        while let Some(h) = header(&self.input[at..])? {
            if self.input.len() - at < h.size {
                break;
            }
            let body: Vec<u8> = self.input[at + HEADER_BYTES..at + h.size].to_vec();
            at += h.size;
            self.request(ctx, h.object, h.opcode, &body)?;
        }
        self.input.drain(..at);
        self.transfers.pump(ctx.connection);
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), Fault> {
        while !self.output.is_empty() {
            let chunk = &self.output.bytes()[..self.output.bytes().len().min(IO_BYTES)];
            let wire = Bytes::from_slice(chunk).ok_or(Fault::Closed)?;
            match self.socket.write_now(wire) {
                Ok(0) | Err(vfs::Error::WouldBlock) => break,
                Ok(n) => self.output.consume(n as usize),
                Err(_) => return Err(Fault::Closed),
            }
        }
        match self.output.bytes().len() > MAX_UNREAD_BYTES {
            true => Err(Fault::Closed),
            false => Ok(()),
        }
    }

    pub fn report(&mut self, fault: &Fault) {
        let malformed;
        let fault = match fault {
            Fault::Wire(e) => {
                malformed = invalid(DISPLAY_ID, wire_text(*e));
                &malformed
            }
            other => other,
        };
        if let Fault::Protocol { object, code, text } = fault {
            drop(
                self.output
                    .message(DISPLAY_ID, DISPLAY_ERROR)
                    .uint(*object)
                    .uint(*code)
                    .string(text),
            );
            let _ = self.flush();
        }
    }

    pub fn close(self) {
        let _ = self.socket.release();
        self.transfers.release();
        self.watch.release();
    }

    pub fn kind(&self, object: u32) -> Result<Interface, Fault> {
        self.objects.get(&object).copied().ok_or(Fault::Protocol {
            object,
            code: ERROR_INVALID_OBJECT,
            text: "unknown object",
        })
    }

    pub fn create(&mut self, id: u32, interface: Interface) -> Result<(), Fault> {
        if id >= SERVER_IDS || self.objects.contains_key(&id) || self.objects.len() >= MAX_OBJECTS {
            return Err(Fault::Protocol {
                object: DISPLAY_ID,
                code: ERROR_INVALID_OBJECT,
                text: "bad new object id",
            });
        }
        self.objects.insert(id, interface);
        Ok(())
    }

    pub fn create_server_object(&mut self, interface: Interface) -> Option<u32> {
        if self.objects.len() >= MAX_OBJECTS {
            return None;
        }
        let id = self.next_server_id;
        self.next_server_id = self.next_server_id.checked_add(1)?;
        self.objects.insert(id, interface);
        Some(id)
    }

    pub fn forget(&mut self, id: u32) {
        self.objects.remove(&id);
        self.versions.remove(&id);
        if id < SERVER_IDS {
            drop(self.output.message(DISPLAY_ID, DISPLAY_DELETE_ID).uint(id));
        }
    }

    pub fn version(&self, id: u32) -> u32 {
        self.versions.get(&id).copied().unwrap_or(1)
    }

    pub fn take_descriptor(&self, object: u32, missing: &'static str) -> Result<vfs::Client, Fault> {
        match self.socket.take_right() {
            Ok(Some(Cap::Slot(cap))) if !same_object(cap, self.socket.endpoint().0) => {
                let _ = space::destroy(cap);
                Err(invalid(object, "not a file"))
            }
            Ok(Some(cap)) => vfs::handle(cap).map_err(|_| invalid(object, "bad descriptor")),
            _ => Err(invalid(object, missing)),
        }
    }

    pub fn send_descriptor(&self, file: &vfs::Client) -> bool {
        self.socket.send_right(Cap::Slot(file.endpoint().0)).is_ok()
    }

    fn request(&mut self, ctx: &mut Context<'c>, object: u32, opcode: u16, body: &[u8]) -> Result<(), Fault> {
        let mut args = Args::new(body);
        match self.kind(object)? {
            Interface::Display => self.display(object, opcode, &mut args),
            Interface::Registry => self.registry(ctx, object, opcode, &mut args),
            Interface::Compositor => self.compositor(object, opcode, &mut args),
            Interface::Region => self.region(object, opcode),
            Interface::Surface => self.surface(ctx, object, opcode, &mut args),
            Interface::Shm => self.shm(object, opcode, &mut args),
            Interface::Pool => self.pool(object, opcode, &mut args),
            Interface::Buffer => self.destroy_only(object, opcode, |c| {
                c.buffers.remove(&object);
            }),
            Interface::Seat => self.seat(ctx, object, opcode, &mut args),
            Interface::Pointer => self.pointer_request(object, opcode, &mut args),
            Interface::Keyboard => self.destroy_only(object, opcode, |c| c.keyboards.retain(|&k| k != object)),
            Interface::Output => self.destroy_only(object, opcode, |c| c.outputs.retain(|&(o, _)| o != object)),
            Interface::WmBase => self.wm_base(object, opcode, &mut args),
            Interface::Positioner => self.positioner(object, opcode, &mut args),
            Interface::XdgSurface => self.xdg_surface(ctx, object, opcode, &mut args),
            Interface::Toplevel => self.toplevel(ctx, object, opcode, &mut args),
            Interface::Popup => self.popup(ctx, object, opcode, &mut args),
            Interface::Subcompositor => self.subcompositor(object, opcode, &mut args),
            Interface::Subsurface => self.subsurface(ctx, object, opcode, &mut args),
            Interface::DataDeviceManager => self.data_device_manager(ctx, object, opcode, &mut args),
            Interface::DataSource => self.data_source(object, opcode, &mut args),
            Interface::DataDevice => self.data_device(ctx, object, opcode, &mut args),
            Interface::DataOffer => self.data_offer(object, opcode, &mut args),
            Interface::DecorationManager => self.decoration_manager(ctx, object, opcode, &mut args),
            Interface::Decoration => self.decoration(ctx, object, opcode, &mut args),
            Interface::CursorShapeManager => self.cursor_shape_manager(object, opcode, &mut args),
            Interface::CursorShapeDevice => self.cursor_shape_device(object, opcode, &mut args),
            Interface::RelativePointerManager => self.relative_pointer_manager(object, opcode, &mut args),
            Interface::RelativePointer => self.relative_pointer(object, opcode),
            Interface::PointerConstraints => self.pointer_constraints(object, opcode, &mut args),
            Interface::LockedPointer | Interface::ConfinedPointer => {
                self.constrained_pointer(object, opcode, &mut args)
            }
            Interface::Callback => Err(invalid(object, "callbacks take no requests")),
        }
    }

    pub fn destroy_only(&mut self, object: u32, opcode: u16, cleanup: impl FnOnce(&mut Self)) -> Result<(), Fault> {
        self.destroy_from(object, opcode, 0, cleanup)
    }

    fn destroy_from(
        &mut self,
        object: u32,
        opcode: u16,
        destroy: u16,
        cleanup: impl FnOnce(&mut Self),
    ) -> Result<(), Fault> {
        match opcode {
            o if o == destroy => {
                cleanup(self);
                self.forget(object);
                Ok(())
            }
            o if o < destroy => Ok(()),
            _ => Err(invalid(object, "unknown request")),
        }
    }

    fn display(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        let id = args.new_id()?;
        match opcode {
            0 => {
                self.create(id, Interface::Callback)?;
                drop(self.output.message(id, CALLBACK_DONE).uint(0));
                self.forget(id);
            }
            1 => {
                self.create(id, Interface::Registry)?;
                for g in &GLOBALS {
                    drop(
                        self.output
                            .message(id, REGISTRY_GLOBAL)
                            .uint(g.name)
                            .string(g.text)
                            .uint(g.version),
                    );
                }
            }
            _ => return Err(invalid(object, "unknown display request")),
        }
        Ok(())
    }

    fn registry(&mut self, ctx: &mut Context<'c>, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        if opcode != 0 {
            return Err(invalid(object, "unknown registry request"));
        }
        let name = args.uint()?;
        let text = args.string()?.unwrap_or("");
        let version = args.uint()?;
        let id = args.new_id()?;
        let global = GLOBALS
            .iter()
            .find(|g| g.name == name && g.text == text && (1..=g.version).contains(&version))
            .ok_or(invalid(object, "no such global or version"))?;
        self.create(id, global.interface)?;
        self.versions.insert(id, version);
        match global.interface {
            Interface::Shm => {
                for format in [FORMAT_ARGB8888, FORMAT_XRGB8888] {
                    drop(self.output.message(id, SHM_FORMAT).uint(format));
                }
            }
            Interface::Seat => {
                drop(
                    self.output
                        .message(id, SEAT_CAPABILITIES)
                        .uint(SEAT_POINTER | SEAT_KEYBOARD),
                );
                if version >= 2 {
                    drop(self.output.message(id, SEAT_NAME).string("seat0"));
                }
            }
            Interface::Output => {
                self.outputs.push((id, version));
                self.described = ctx.connection.screen().unwrap_or_default();
                self.describe_output(id, version);
            }
            _ => {}
        }
        Ok(())
    }

    pub fn follow_screen(&mut self, ctx: &Context<'c>) {
        let Ok(size) = ctx.connection.screen() else {
            return;
        };
        if size == self.described {
            return;
        }
        self.described = size;
        for (id, version) in self.outputs.clone() {
            self.describe_output(id, version);
        }
        println!("hxwayland: client {} sees {}x{}", self.number, size.width, size.height);
    }

    fn describe_output(&mut self, id: u32, version: u32) {
        let size = self.described;
        drop(
            self.output
                .message(id, OUTPUT_GEOMETRY)
                .int(0)
                .int(0)
                .int(0)
                .int(0)
                .int(0)
                .string("HamixOS")
                .string("hxdisplay")
                .int(0),
        );
        drop(
            self.output
                .message(id, OUTPUT_MODE)
                .uint(MODE_CURRENT)
                .int(size.width as i32)
                .int(size.height as i32)
                .int(REFRESH_MILLIHERTZ),
        );
        if version >= 2 {
            drop(self.output.message(id, OUTPUT_SCALE).int(1));
            drop(self.output.message(id, OUTPUT_DONE));
        }
    }

    pub fn enter_outputs(&mut self, surface: u32) {
        for (output, _) in self.outputs.clone() {
            drop(self.output.message(surface, SURFACE_ENTER).uint(output));
        }
    }

    fn compositor(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        let id = args.new_id()?;
        match opcode {
            0 => {
                self.create(id, Interface::Surface)?;
                self.surfaces.insert(id, Surface::default());
            }
            1 => self.create(id, Interface::Region)?,
            _ => return Err(invalid(object, "unknown compositor request")),
        }
        Ok(())
    }

    fn region(&mut self, object: u32, opcode: u16) -> Result<(), Fault> {
        match opcode {
            0 => {
                self.forget(object);
                Ok(())
            }
            1 | 2 => Ok(()),
            _ => Err(invalid(object, "unknown region request")),
        }
    }

    fn surface(&mut self, ctx: &mut Context<'c>, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                let surface = self.surfaces.get(&object);
                if surface.is_some_and(|s| s.shell.is_some() || s.sub.is_some()) {
                    return Err(invalid(object, "destroy the role first"));
                }
                if let Some(gone) = self.surfaces.remove(&object) {
                    for child in gone.children {
                        if let Some(s) = self.surfaces.get_mut(&child) {
                            s.sub = None;
                        }
                    }
                }
                if self.pointer.on == Some(object) {
                    self.pointer.on = None;
                }
                self.forget(object);
            }
            1 => {
                let buffer = args.object()?;
                if let Some(b) = buffer
                    && self.kind(b)? != Interface::Buffer
                {
                    return Err(invalid(object, "attach needs a wl_buffer"));
                }
                self.surface_mut(object)?.attached = Some(buffer);
            }
            3 => {
                let id = args.new_id()?;
                self.create(id, Interface::Callback)?;
                self.surface_mut(object)?.callbacks.push(id);
            }
            6 => self.commit(ctx, object)?,
            2 | 4 | 5 | 7 | 9 => {}
            8 => {
                if args.int()? != 1 {
                    return Err(unsupported(object, "only buffer scale 1 is supported"));
                }
            }
            _ => return Err(invalid(object, "unknown surface request")),
        }
        Ok(())
    }

    pub fn surface_mut(&mut self, id: u32) -> Result<&mut Surface<'c>, Fault> {
        self.surfaces.get_mut(&id).ok_or(invalid(id, "no such surface"))
    }

    fn commit(&mut self, ctx: &mut Context<'c>, id: u32) -> Result<(), Fault> {
        let surface = self.surface_mut(id)?;
        let attached = surface.attached.take();
        let callbacks = core::mem::take(&mut surface.callbacks);
        let children = surface.children.clone();
        for child in children {
            if let Some(sub) = self.surfaces.get_mut(&child).and_then(|s| s.sub.as_mut()) {
                sub.at = sub.pending;
            }
        }
        self.check_configured(id, attached)?;
        let mut changed = None;
        match attached {
            Some(Some(buffer)) => {
                changed = self.show_buffer(id, buffer);
            }
            Some(None) => {
                let previous = self.surface_mut(id)?.content.take();
                self.release_held(previous);
            }
            None => {}
        }
        let root = self.root_of(id);
        let shown = match self.surfaces.get(&root).and_then(|s| s.shell.as_ref()) {
            Some(shell) if shell.acked => self.present(ctx, root, changed),
            _ => false,
        };
        match shown && root == id {
            true => self.surface_mut(id)?.waiting.extend(callbacks),
            false => self.finish_frames(callbacks),
        }
        Ok(())
    }

    fn show_buffer(&mut self, surface: u32, id: u32) -> Option<Rect> {
        let buffer = self.buffers.get(&id)?.clone();
        let alternatives = self.buffers.values().filter(|b| b.size() == buffer.size()).count();
        let shown = self.surfaces.get_mut(&surface)?;
        if alternatives >= HELD_BUFFERS_NEEDED {
            let (width, height) = buffer.size();
            let previous = shown.content.replace(Content::Held(id, buffer.clone()));
            if !matches!(&previous, Some(Content::Held(_, old)) if Rc::ptr_eq(old, &buffer)) {
                self.release_held(previous);
            }
            return Some(Rect::sized(width, height));
        }
        let (previous, mut image) = match shown.content.take() {
            Some(Content::Copied(image)) => (None, image),
            other => (other, Image::default()),
        };
        let changed = buffer.update(&mut image);
        shown.content = Some(Content::Copied(image));
        drop(self.output.message(id, BUFFER_RELEASE));
        self.release_held(previous);
        changed
    }

    fn release_held(&mut self, content: Option<Content>) {
        if let Some(Content::Held(id, buffer)) = content
            && self.buffers.get(&id).is_some_and(|b| Rc::ptr_eq(b, &buffer))
        {
            drop(self.output.message(id, BUFFER_RELEASE));
        }
    }

    pub fn root_of(&self, mut id: u32) -> u32 {
        for _ in 0..MAX_OBJECTS {
            match self.surfaces.get(&id).and_then(|s| s.sub.as_ref()) {
                Some(sub) => id = sub.parent,
                None => break,
            }
        }
        id
    }

    pub fn finish_frames(&mut self, callbacks: Vec<u32>) {
        self.finished.extend(callbacks);
    }

    pub fn release_frames(&mut self) -> Option<u64> {
        if self.finished.is_empty() {
            return None;
        }
        let now = hxrt::time::monotonic_ns();
        if now < self.next_frame {
            return Some(self.next_frame);
        }
        self.next_frame = following_frame(self.next_frame, now);
        let time = now_ms();
        for callback in core::mem::take(&mut self.finished) {
            drop(self.output.message(callback, CALLBACK_DONE).uint(time));
            self.forget(callback);
        }
        None
    }

    fn shm(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        if opcode != 0 {
            return Err(invalid(object, "unknown shm request"));
        }
        let id = args.new_id()?;
        let size = args.int()?;
        let file = self.take_descriptor(object, "create_pool needs a descriptor")?;
        let size = usize::try_from(size).map_err(|_| invalid(object, "negative pool size"))?;
        let mapping = Mapping::map(file, size, &self.mapped).map_err(|e| {
            println!("hxwayland: cannot map a pool of {size} bytes: {e:?}");
            invalid(object, "cannot map the pool")
        })?;
        self.create(id, Interface::Pool)?;
        self.pools.insert(id, Rc::new(mapping));
        Ok(())
    }

    fn pool(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                let id = args.new_id()?;
                let (offset, width, height, stride) = (args.int()?, args.int()?, args.int()?, args.int()?);
                let format = args.uint()?;
                let pool = self.pools.get(&object).cloned().ok_or(invalid(object, "no pool"))?;
                if !matches!(format, FORMAT_ARGB8888 | FORMAT_XRGB8888) {
                    return Err(invalid(object, "unsupported format"));
                }
                let valid = offset >= 0
                    && width > 0
                    && height > 0
                    && stride >= width.saturating_mul(BYTES_PER_PIXEL)
                    && i64::from(offset) + i64::from(stride) * i64::from(height) <= pool.size() as i64;
                if !valid {
                    return Err(invalid(object, "buffer outside the pool"));
                }
                self.create(id, Interface::Buffer)?;
                self.buffers.insert(
                    id,
                    Rc::new(Buffer {
                        pool,
                        offset: offset as usize,
                        width: width as u32,
                        height: height as u32,
                        stride: stride as usize,
                        opaque: format == FORMAT_XRGB8888,
                    }),
                );
            }
            1 => {
                self.pools.remove(&object);
                self.forget(object);
            }
            2 => {
                let size = usize::try_from(args.int()?).map_err(|_| invalid(object, "negative size"))?;
                let old = self.pools.get(&object).ok_or(invalid(object, "no pool"))?;
                if size < old.size() {
                    return Err(invalid(object, "pools only grow"));
                }
                let grown = old.grow(size).map_err(|_| invalid(object, "cannot grow the pool"))?;
                self.pools.insert(object, Rc::new(grown));
            }
            _ => return Err(invalid(object, "unknown pool request")),
        }
        Ok(())
    }

    fn send_keymap(&mut self, keymap: &Keymap, keyboard: u32) {
        let Ok(copy) = keymap.file.dup() else {
            return;
        };
        let sent = self.send_descriptor(&copy);
        let _ = copy.release();
        if sent {
            let message = self.output.message(keyboard, KEYBOARD_KEYMAP);
            drop(message.uint(keymap.format).uint(keymap.size));
        }
    }

    pub fn keymap_changed(&mut self, keymap: &Keymap) {
        for keyboard in self.keyboards.clone() {
            self.send_keymap(keymap, keyboard);
        }
    }

    fn seat(&mut self, ctx: &mut Context<'c>, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                let id = args.new_id()?;
                self.create(id, Interface::Pointer)?;
                self.versions.insert(id, self.version(object));
                self.pointers.push(id);
            }
            1 => {
                let id = args.new_id()?;
                self.create(id, Interface::Keyboard)?;
                self.versions.insert(id, self.version(object));
                self.keyboards.push(id);
                self.send_keymap(&ctx.keymap, id);
                if self.version(id) >= KEYBOARD_REPEAT_SINCE {
                    drop(
                        self.output
                            .message(id, KEYBOARD_REPEAT_INFO)
                            .int(REPEAT_RATE)
                            .int(REPEAT_DELAY),
                    );
                }
                if let Some(surface) = self.keyboard_on {
                    let serial = ctx.next_serial();
                    drop(
                        self.output
                            .message(id, KEYBOARD_ENTER)
                            .uint(serial)
                            .uint(surface)
                            .array(&[]),
                    );
                }
            }
            2 => return Err(unsupported(object, "no touch device")),
            3 => self.forget(object),
            _ => return Err(invalid(object, "unknown seat request")),
        }
        Ok(())
    }

    fn pointer_request(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                let _serial = args.uint()?;
                let surface = args.object()?;
                if let Some(s) = surface
                    && self.kind(s)? != Interface::Surface
                {
                    return Err(invalid(object, "set_cursor needs a wl_surface"));
                }
                let cursor = match surface {
                    Some(_) => Cursor::Default,
                    None => Cursor::Hidden,
                };
                self.pointer.cursor = Some(cursor);
                self.apply_cursor();
                Ok(())
            }
            1 => {
                self.pointers.retain(|&p| p != object);
                self.forget(object);
                Ok(())
            }
            _ => Err(invalid(object, "unknown pointer request")),
        }
    }

    fn cursor_shape_manager(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                self.forget(object);
                Ok(())
            }
            1 => {
                let id = args.new_id()?;
                let pointer = args.object()?.ok_or(invalid(object, "no pointer"))?;
                if self.kind(pointer)? != Interface::Pointer {
                    return Err(invalid(object, "get_pointer needs a wl_pointer"));
                }
                self.create(id, Interface::CursorShapeDevice)
            }
            2 => Err(unsupported(object, "no tablets")),
            _ => Err(invalid(object, "unknown cursor shape manager request")),
        }
    }

    fn cursor_shape_device(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                self.forget(object);
                Ok(())
            }
            1 => {
                let _serial = args.uint()?;
                let cursor = input::shape_cursor(args.uint()?).ok_or(invalid(object, "unknown cursor shape"))?;
                self.pointer.cursor = Some(cursor);
                self.apply_cursor();
                Ok(())
            }
            _ => Err(invalid(object, "unknown cursor shape device request")),
        }
    }

    pub fn owns(&self, event: &Event) -> Option<u32> {
        self.surfaces
            .iter()
            .find_map(|(&id, s)| s.shell.as_ref().filter(|shell| shell.owns(event)).map(|_| id))
    }

    pub fn pointer_frame(&mut self, pointer: u32) {
        if self.version(pointer) >= POINTER_FRAME_SINCE {
            drop(self.output.message(pointer, POINTER_FRAME));
        }
    }

    pub fn key(&mut self, ctx: &mut Context<'c>, event: &Event) {
        let (code, time) = (event.code, now_ms());
        let pressed = event.value != 0;
        if event.value == input::REPEAT {
            return;
        }
        if self.modifiers.set_layout(event.layout(), &ctx.keymap) {
            self.send_modifiers(ctx);
        }
        let serial = ctx.next_serial();
        for k in self.keyboards.clone() {
            drop(
                self.output
                    .message(k, KEYBOARD_KEY)
                    .uint(serial)
                    .uint(time)
                    .uint(u32::from(code))
                    .uint(u32::from(pressed)),
            );
        }
        if self.modifiers.update(code, pressed) {
            self.send_modifiers(ctx);
        }
    }

    pub fn send_modifiers(&mut self, ctx: &mut Context<'c>) {
        let serial = ctx.next_serial();
        let (depressed, locked) = (self.modifiers.depressed(), self.modifiers.locked());
        for k in self.keyboards.clone() {
            drop(
                self.output
                    .message(k, KEYBOARD_MODIFIERS)
                    .uint(serial)
                    .uint(depressed)
                    .uint(0)
                    .uint(locked)
                    .uint(self.modifiers.group()),
            );
        }
    }
}

const fn wire_text(e: WireError) -> &'static str {
    match e {
        WireError::Truncated => "truncated message",
        WireError::BadSize => "bad message size",
        WireError::BadString => "bad string",
        WireError::NullObject => "null new object",
    }
}
