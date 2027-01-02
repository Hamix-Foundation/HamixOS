use alloc::vec::Vec;

use hxdraw::{ImageMut, Rect};
use hxproto::window::{
    self, ANYONE, APP_MAX, Area, CLIP_CHUNK, Desktops, Effects, Event, Keyboard, Point, Pointing, Size, TITLE_MAX,
    Toplevel,
};
use hxproto::{Bytes, Cap};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::space::{self, PAGE_SIZE};
use hxrt::sys::abi::{CPtr, Rights};

const SERVICE: &str = "/svc/display";
const EVENTS_BADGE: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowError {
    NoService,
    Display(window::Error),
    Transport,
    NoMemory,
    BadBadge,
}

impl From<window::Error> for WindowError {
    fn from(e: window::Error) -> Self {
        Self::Display(e)
    }
}

fn in_chunks(
    data: &[u8],
    mut write: impl FnMut(u32, Bytes<CLIP_CHUNK>, bool) -> Result<(), WindowError>,
) -> Result<(), WindowError> {
    let mut chunks = data.chunks(CLIP_CHUNK).peekable();
    if chunks.peek().is_none() {
        return write(0, Bytes::new(), true);
    }
    let mut offset = 0;
    while let Some(chunk) = chunks.next() {
        let piece = Bytes::from_slice(chunk).ok_or(WindowError::Transport)?;
        write(offset, piece, chunks.peek().is_none())?;
        offset += chunk.len() as u32;
    }
    Ok(())
}

fn whole(read: impl Fn(u32) -> Result<Bytes<CLIP_CHUNK>, WindowError>) -> Result<Vec<u8>, WindowError> {
    let mut data = Vec::new();
    loop {
        let chunk = read(data.len() as u32)?;
        data.extend_from_slice(chunk.as_slice());
        if chunk.as_slice().len() < CLIP_CHUNK {
            return Ok(data);
        }
    }
}

pub struct Connection {
    client: window::Client,
    signal: Notification,
}

impl Connection {
    pub fn open() -> Result<Self, WindowError> {
        let service = hxrt::lookup(SERVICE).ok_or(WindowError::NoService)?;
        let lobby = window::Client::connect(Endpoint(service)).map_err(|_| WindowError::Transport)?;
        let Cap::Slot(own) = lobby.session()? else {
            return Err(WindowError::Transport);
        };
        let client = window::Client::connect(Endpoint(own)).map_err(|_| WindowError::Transport)?;
        let signal = Notification::new().map_err(|_| WindowError::NoMemory)?;
        let minted = signal.mint(EVENTS_BADGE).map_err(|_| WindowError::NoMemory)?;
        client.notify(Cap::Slot(minted.0))?;
        Ok(Self { client, signal })
    }

    pub fn toplevels(&self) -> Result<Vec<Toplevel>, WindowError> {
        let mut listed = Vec::new();
        while let Some(t) = self.client.toplevel(listed.len() as u32)? {
            listed.push(t);
        }
        Ok(listed)
    }

    pub fn identity(&self, surface: u32) -> Result<Vec<u8>, WindowError> {
        Ok(self.client.identity(surface)?.as_slice().to_vec())
    }

    pub fn activate(&self, surface: u32) -> Result<(), WindowError> {
        Ok(self.client.activate(surface)?)
    }

    pub fn minimize(&self, surface: u32) -> Result<(), WindowError> {
        Ok(self.client.minimize(surface)?)
    }

    pub fn pointer(&self) -> Result<Point, WindowError> {
        Ok(self.client.pointer()?)
    }

    pub fn screen(&self) -> Result<Size, WindowError> {
        Ok(self.client.screen()?)
    }

    pub fn create(&self, width: u32, height: u32) -> Result<Window<'_>, WindowError> {
        let id = self.client.create(width, height)?;
        let mut window = Window {
            connection: self,
            id,
            width,
            height,
            va: 0,
            bytes: 0,
            frames: Vec::new(),
        };
        window.map()?;
        Ok(window)
    }

    pub fn work_area(&self) -> Result<Area, WindowError> {
        Ok(self.client.work_area()?)
    }

    pub fn set_clipboard(&self, text: &[u8]) -> Result<(), WindowError> {
        in_chunks(text, |offset, data, last| {
            Ok(self.client.clip_write(offset, data, last)?)
        })
    }

    pub fn clipboard(&self) -> Result<Vec<u8>, WindowError> {
        whole(|offset| Ok(self.client.clip_read(offset)?))
    }

    pub fn dropped(&self) -> Result<Vec<u8>, WindowError> {
        whole(|offset| Ok(self.client.drop_read(offset)?))
    }

    pub fn finish_drop(&self) -> Result<(), WindowError> {
        Ok(self.client.drop_done()?)
    }

    pub fn invite(&self, process: u64) -> Result<(), WindowError> {
        Ok(self.client.invite(process)?)
    }

    pub fn invite_anyone(&self) -> Result<(), WindowError> {
        self.invite(ANYONE)
    }

    pub fn keyboard(&self) -> Result<Keyboard, WindowError> {
        Ok(self.client.keyboard()?)
    }

    pub fn set_keyboard(&self, layouts: &[u8], shortcut: u8) -> Result<(), WindowError> {
        let layouts = Bytes::from_slice(layouts).ok_or(WindowError::Transport)?;
        Ok(self.client.set_keyboard(layouts, shortcut)?)
    }

    pub fn choose_layout(&self, layout: u8) -> Result<(), WindowError> {
        Ok(self.client.choose_layout(layout)?)
    }

    pub fn set_effects(&self, effects: Effects) -> Result<(), WindowError> {
        Ok(self.client.set_effects(effects)?)
    }

    pub fn set_pointing(&self, pointing: Pointing) -> Result<(), WindowError> {
        Ok(self.client.set_pointing(pointing)?)
    }

    pub fn resolutions(&self) -> Result<Vec<Size>, WindowError> {
        let mut listed = Vec::new();
        while let Some(size) = self.client.resolution(listed.len() as u32)? {
            listed.push(size);
        }
        Ok(listed)
    }

    pub fn set_resolution(&self, size: Size) -> Result<(), WindowError> {
        Ok(self.client.set_resolution(size.width, size.height)?)
    }

    pub fn brightness(&self) -> Option<u8> {
        self.client.brightness().ok()
    }

    pub fn set_brightness(&self, percent: u8) -> Result<(), WindowError> {
        Ok(self.client.set_brightness(percent)?)
    }

    pub fn set_rest(&self, idle_seconds: u32) -> Result<(), WindowError> {
        Ok(self.client.set_rest(idle_seconds)?)
    }

    pub fn desktops(&self) -> Result<Desktops, WindowError> {
        Ok(self.client.desktops()?)
    }

    pub fn show_desktops(&self) -> Result<(), WindowError> {
        Ok(self.client.show_desktops()?)
    }

    pub fn candidates(&self) -> Result<Vec<u32>, WindowError> {
        let mut listed = Vec::new();
        while let Some(surface) = self.client.candidate(listed.len() as u32)? {
            listed.push(surface);
        }
        Ok(listed)
    }

    pub fn choose_desktop(&self, desktop: u8) -> Result<(), WindowError> {
        Ok(self.client.choose_desktop(desktop)?)
    }

    pub fn waker(&self) -> Result<Notification, WindowError> {
        self.signal.mint(EVENTS_BADGE).map_err(|_| WindowError::NoMemory)
    }

    pub fn event(&self) -> Option<Event> {
        self.client.event().ok().flatten()
    }

    pub fn wait(&self) {
        self.signal.wait();
    }

    pub fn waker_for(&self, bit: u32) -> Result<Notification, WindowError> {
        let badge = 1usize
            .checked_shl(bit)
            .filter(|&b| b != EVENTS_BADGE)
            .ok_or(WindowError::BadBadge)?;
        self.signal.mint(badge).map_err(|_| WindowError::NoMemory)
    }

    pub fn wait_for_badges(&self) -> usize {
        self.signal.wait()
    }
}

pub struct Window<'c> {
    connection: &'c Connection,
    id: u32,
    width: u32,
    height: u32,
    va: usize,
    bytes: usize,
    frames: Vec<CPtr>,
}

impl Window<'_> {
    fn map(&mut self) -> Result<(), WindowError> {
        let client = &self.connection.client;
        let pages = client.pages(self.id)? as usize;
        let needed = self.width as usize * self.height as usize * size_of::<u32>();
        if pages * PAGE_SIZE < needed {
            return Err(WindowError::Transport);
        }
        self.bytes = pages * PAGE_SIZE;
        self.va = space::reserve(self.bytes).map_err(|_| WindowError::NoMemory)?;
        for index in 0..pages {
            let Cap::Slot(frame) = client.page(self.id, index as u32)? else {
                return Err(WindowError::Transport);
            };
            self.frames.push(frame);
            space::map_frame(frame, self.va + index * PAGE_SIZE, Rights::RW).map_err(|_| WindowError::NoMemory)?;
        }
        Ok(())
    }

    pub const fn id(&self) -> u32 {
        self.id
    }

    pub fn pixels(&mut self) -> Result<ImageMut<'_>, WindowError> {
        let count = self.width as usize * self.height as usize;
        let pixels = unsafe { core::slice::from_raw_parts_mut(self.va as *mut u32, count) };
        ImageMut::new(pixels, self.width, self.height, self.width as usize).map_err(|_| WindowError::NoMemory)
    }

    pub fn place(&self, x: i32, y: i32) -> Result<(), WindowError> {
        Ok(self.connection.client.place(self.id, x, y)?)
    }

    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn layer(&self, layer: u8) -> Result<(), WindowError> {
        Ok(self.connection.client.layer(self.id, layer)?)
    }

    pub fn cursor(&self, shape: u8) -> Result<(), WindowError> {
        Ok(self.connection.client.cursor(self.id, shape)?)
    }

    pub fn set_title(&self, text: &str) -> Result<(), WindowError> {
        let mut end = text.len().min(TITLE_MAX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let bytes = Bytes::from_slice(&text.as_bytes()[..end]).ok_or(WindowError::Transport)?;
        Ok(self.connection.client.title(self.id, bytes)?)
    }

    pub fn identify(&self, app: &str) -> Result<(), WindowError> {
        let bytes = Bytes::<APP_MAX>::from_slice(app.as_bytes()).ok_or(WindowError::Transport)?;
        Ok(self.connection.client.identify(self.id, bytes)?)
    }

    pub fn minimize(&self) -> Result<(), WindowError> {
        Ok(self.connection.client.minimize(self.id)?)
    }

    pub fn succeed(&self, old: &Self) -> Result<(), WindowError> {
        Ok(self.connection.client.replace(old.id, self.id)?)
    }

    pub fn fill_screen(&self, is_filling: bool) -> Result<(), WindowError> {
        Ok(self.connection.client.fill_screen(self.id, is_filling)?)
    }

    pub fn manage(&self) -> Result<(), WindowError> {
        Ok(self.connection.client.manage(self.id)?)
    }

    pub fn outline(&self, frame: Rect) -> Result<(), WindowError> {
        Ok(self
            .connection
            .client
            .outline(self.id, frame.x, frame.y, frame.width, frame.height)?)
    }

    pub fn confine(&self, mode: u8) -> Result<(), WindowError> {
        Ok(self.connection.client.confine(self.id, mode)?)
    }

    pub fn reserve(&self, top: u32, bottom: u32) -> Result<(), WindowError> {
        Ok(self.connection.client.reserve(self.id, top, bottom)?)
    }

    pub fn reserve_sides(&self, left: u32, right: u32) -> Result<(), WindowError> {
        Ok(self.connection.client.reserve_sides(self.id, left, right)?)
    }

    pub fn offer(&self, data: &[u8]) -> Result<(), WindowError> {
        let client = &self.connection.client;
        in_chunks(data, |offset, data, last| {
            Ok(client.drag_write(self.id, offset, data, last)?)
        })
    }

    pub fn show(&self, visible: bool) -> Result<(), WindowError> {
        Ok(self.connection.client.show(self.id, visible)?)
    }

    pub fn commit(&self, area: Rect) -> Result<(), WindowError> {
        let area = area.intersect(&Rect::sized(self.width, self.height));
        Ok(self
            .connection
            .client
            .commit(self.id, area.x as u32, area.y as u32, area.width, area.height)?)
    }

    pub fn commit_all(&self) -> Result<(), WindowError> {
        self.commit(Rect::sized(self.width, self.height))
    }
}

impl Drop for Window<'_> {
    fn drop(&mut self) {
        for &frame in &self.frames {
            let _ = hxrt::sys::invoke::frame_unmap(frame);
            let _ = space::destroy(frame);
        }
        if self.bytes != 0 {
            space::release(self.va, self.bytes);
        }
        let _ = self.connection.client.destroy(self.id);
    }
}
