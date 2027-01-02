#![no_std]
#![no_main]

extern crate alloc;

mod adapters;
mod backlight;
mod virtio_gpu;

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use adapters::Adapters;
use alloc::sync::Arc;
use backlight::Backlight;
use hxdraw::{Fit, Rect as Area, screen_sizes};
use hxdriver::{Mmio, pci, virtio};
use hxgpu::{Buffer, Pool};
use hxproto::device;
use hxproto::gpu::{BYTES_PER_PIXEL, Error, MAX_CLIENTS, Mode, Preset, Server, Service};
use hxproto::platform::Framebuffer;
use hxproto::transport::Listener;
use hxproto::{Caller, Cap};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sys::abi::bootinfo::extra::pixel;
use hxrt::{println, space};
use virtio_gpu::{Rect, VirtioGpu};

hxrt::main!(main);

const DEVICES: &str = device::DISPLAY;
const SERVICE: &str = "/svc/gpu";
const MAX_VIRTIO_OUTPUTS: usize = 4;
const LARGEST_VIRTIO: (u32, u32) = (2560, 1600);

struct Client {
    buffer: Buffer,
    width: usize,
    height: usize,
    fit: Option<Fit>,
    resource: u32,
    watcher: Option<Notification>,
}

impl Client {
    const fn size(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            let _ = space::destroy(watcher.0);
        }
    }
}

enum Scanout {
    Framebuffer { memory: Mmio, stride: usize },
    Virtio(Box<VirtioGpu>),
}

struct Output {
    name: &'static str,
    scanout: Scanout,
    width: usize,
    height: usize,
    format: u32,
    clients: BTreeMap<usize, Client>,
    order: Vec<usize>,
    pool: Arc<Pool>,
    backlight: Option<Backlight>,
    is_resting: bool,
}

fn framebuffer(devices: &device::Client, pool: &Arc<Pool>) -> Result<Output, &'static str> {
    let info: Framebuffer = devices.framebuffer().map_err(|_| "no framebuffer")?;
    let (width, height, stride) = (info.width as usize, info.height as usize, info.stride as usize);
    let bytes = usize::try_from(info.size).map_err(|_| "framebuffer too large")?;
    let fits = width > 0
        && height > 0
        && stride.is_multiple_of(BYTES_PER_PIXEL as usize)
        && stride >= width * BYTES_PER_PIXEL as usize
        && stride.checked_mul(height).is_some_and(|n| n <= bytes);
    if !fits {
        return Err("framebuffer geometry is inconsistent");
    }
    let memory = Mmio::screen(devices, &info).map_err(|_| "cannot map the framebuffer")?;
    Ok(Output::new(
        "framebuffer",
        Scanout::Framebuffer { memory, stride },
        width,
        height,
        info.format,
        pool,
    ))
}

fn belongs_to_virtio(devices: &device::Client) -> bool {
    let Ok(screen) = devices.framebuffer() else {
        return false;
    };
    let found = pci::find_all(devices, |f| f.ids() == (virtio::VENDOR, virtio_gpu::DEVICE));
    found.is_ok_and(|functions| functions.iter().any(|f| f.bar(0) == Ok(screen.base)))
}

fn virtio_outputs(devices: &device::Client, pool: &Arc<Pool>) -> Vec<Output> {
    let found = pci::find_all(devices, |f| f.ids() == (virtio::VENDOR, virtio_gpu::DEVICE));
    let functions = found.unwrap_or_default();
    let mut outputs = Vec::new();
    for function in functions.iter().take(MAX_VIRTIO_OUTPUTS) {
        match VirtioGpu::open(devices, function) {
            Ok(gpu) => {
                let (width, height) = (gpu.width as usize, gpu.height as usize);
                outputs.push(Output::new(
                    "virtio-gpu",
                    Scanout::Virtio(Box::new(gpu)),
                    width,
                    height,
                    pixel::BGRX8888,
                    pool,
                ));
            }
            Err(e) => println!("hxgpu: virtio-gpu: {e:?}"),
        }
    }
    outputs
}

impl Output {
    fn new(name: &'static str, scanout: Scanout, width: usize, height: usize, format: u32, pool: &Arc<Pool>) -> Self {
        Self {
            pool: pool.clone(),
            name,
            scanout,
            width,
            height,
            format,
            clients: BTreeMap::new(),
            order: Vec::new(),
            backlight: None,
            is_resting: false,
        }
    }

    fn active(&self) -> Option<usize> {
        self.order.last().copied()
    }

    fn hand_over(&mut self, previous: Option<usize>) {
        let current = self.active();
        if previous == current {
            return;
        }
        self.rest(false);
        self.signal(previous);
        match current {
            Some(badge) => {
                self.signal(Some(badge));
                self.scan_out(badge);
                self.show_all(badge);
            }
            None => {
                if let Scanout::Virtio(gpu) = &mut self.scanout {
                    let _ = gpu.blank();
                }
            }
        }
    }

    fn client(&mut self, badge: usize) -> Result<&mut Client, Error> {
        self.clients.get_mut(&badge).ok_or(Error::NotAttached)
    }

    fn scan_out(&mut self, badge: usize) {
        let Some(client) = self.clients.get(&badge) else {
            return;
        };
        if let Scanout::Virtio(gpu) = &mut self.scanout
            && let Err(e) = gpu.scan_out(client.resource, client.size())
        {
            println!("hxgpu: {}: scanout: {e:?}", self.name);
        }
    }

    fn show_all(&mut self, badge: usize) {
        let Some(client) = self.clients.get(&badge) else {
            return;
        };
        let (width, height) = (client.width, client.height);
        if let Some(fit) = &client.fit {
            self.darken_around(fit.area());
        }
        self.show(badge, 0, 0, width, height);
    }

    fn darken_around(&self, area: Area) {
        let Scanout::Framebuffer { memory, stride } = &self.scanout else {
            return;
        };
        let black = alloc::vec![0; self.width];
        let (left, right) = (area.x as usize, area.x as usize + area.width as usize);
        for line in 0..self.height {
            let start = line * *stride;
            let is_beside = (area.y as usize..area.y as usize + area.height as usize).contains(&line);
            if is_beside {
                memory.copy_in(start, &black[..left]);
                memory.copy_in(start + right * BYTES_PER_PIXEL as usize, &black[right..]);
            } else {
                memory.copy_in(start, &black);
            }
        }
    }

    fn show(&mut self, badge: usize, x: usize, y: usize, width: usize, height: usize) {
        let Some(client) = self.clients.get(&badge).filter(|_| !self.is_resting) else {
            return;
        };
        match &mut self.scanout {
            Scanout::Framebuffer { memory, stride } => {
                let pixels = client.buffer.pixels();
                if let Some(fit) = &client.fit {
                    let changed = Area::new(x as i32, y as i32, width as u32, height as u32);
                    fit.draw(pixels, changed, |x, y, row| {
                        memory.copy_in(y as usize * *stride + x as usize * BYTES_PER_PIXEL as usize, row);
                    });
                    return;
                }
                for line in y..y + height {
                    let start = line * self.width + x;
                    if let Some(span) = pixels.get(start..start + width) {
                        memory.copy_in(line * *stride + x * BYTES_PER_PIXEL as usize, span);
                    }
                }
            }
            Scanout::Virtio(gpu) => {
                let rect = Rect {
                    x: x as u32,
                    y: y as u32,
                    width: width as u32,
                    height: height as u32,
                };
                if let Err(e) = gpu.show(client.resource, client.width as u32, rect) {
                    println!("hxgpu: {}: flush: {e:?}", self.name);
                }
            }
        }
    }

    fn rest(&mut self, is_resting: bool) {
        if core::mem::replace(&mut self.is_resting, is_resting) == is_resting {
            return;
        }
        if let Some(backlight) = &self.backlight {
            backlight.set_dark(is_resting);
        }
        let active = self.active();
        match (&mut self.scanout, active) {
            (Scanout::Framebuffer { memory, stride }, _) if is_resting => {
                let black = alloc::vec![0; self.width];
                for line in 0..self.height {
                    memory.copy_in(line * *stride, &black);
                }
            }
            (Scanout::Virtio(gpu), _) if is_resting => {
                let _ = gpu.blank();
            }
            (_, Some(badge)) => {
                self.scan_out(badge);
                self.show_all(badge);
            }
            _ => {}
        }
        println!("hxgpu: {} is {}", self.name, if is_resting { "off" } else { "on" });
    }

    fn signal(&self, badge: Option<usize>) {
        if let Some(watcher) = badge.and_then(|b| self.clients.get(&b)).and_then(|c| c.watcher) {
            watcher.signal();
        }
    }

    fn capture(&self, buffer: &mut Buffer) {
        let width = self.width;
        let source = self
            .active()
            .and_then(|b| self.clients.get(&b))
            .filter(|c| (c.width, c.height) == (self.width, self.height));
        let pixels = buffer.pixels_mut();
        for line in 0..self.height {
            let Some(row) = pixels.get_mut(line * width..(line + 1) * width) else {
                return;
            };
            match (source, &self.scanout) {
                (Some(active), _) => row.copy_from_slice(&active.buffer.pixels()[line * width..(line + 1) * width]),
                (None, Scanout::Framebuffer { memory, stride }) => memory.copy_out(line * stride, row),
                (None, Scanout::Virtio(_)) => row.fill(0),
            }
        }
    }

    fn attach(&mut self, badge: usize) -> Result<u32, Error> {
        if let Some(client) = self.clients.get(&badge) {
            return Ok(client.buffer.pages() as u32);
        }
        if self.clients.len() >= MAX_CLIENTS {
            return Err(Error::TooManyClients);
        }
        let (mut buffer, resource) = self.picture(self.width, self.height)?;
        self.capture(&mut buffer);
        let pages = buffer.pages() as u32;
        self.clients.insert(
            badge,
            Client {
                buffer,
                width: self.width,
                height: self.height,
                fit: None,
                resource,
                watcher: None,
            },
        );
        Ok(pages)
    }

    fn picture(&mut self, width: usize, height: usize) -> Result<(Buffer, u32), Error> {
        let mut buffer = Buffer::new(&self.pool, width * height).map_err(|e| {
            println!("hxgpu: {}: buffer: {e:?}", self.name);
            Error::NoMemory
        })?;
        let resource = match &mut self.scanout {
            Scanout::Framebuffer { .. } => 0,
            Scanout::Virtio(gpu) => {
                let pages = buffer.physical().map_err(|_| Error::NoMemory)?;
                gpu.create(&pages, (width as u32, height as u32)).map_err(|e| {
                    println!("hxgpu: {}: resource: {e:?}", self.name);
                    Error::NoMemory
                })?
            }
        };
        Ok((buffer, resource))
    }

    const fn is_stretching(&self) -> bool {
        matches!(self.scanout, Scanout::Framebuffer { .. })
    }

    fn sizes(&self) -> Vec<(u32, u32)> {
        let native = (self.width as u32, self.height as u32);
        let largest = match self.is_stretching() {
            true => native,
            false => LARGEST_VIRTIO,
        };
        screen_sizes(native, largest)
    }

    fn resize(&mut self, badge: usize, size: (u32, u32)) -> Result<(), Error> {
        if self.client(badge)?.size() == size {
            return Ok(());
        }
        if !self.sizes().contains(&size) {
            return Err(Error::OutOfRange);
        }
        let (width, height) = (size.0 as usize, size.1 as usize);
        let native = (self.width as u32, self.height as u32);
        let fit = match self.is_stretching() && size != native {
            true => Some(Fit::new(size, native).ok_or(Error::OutOfRange)?),
            false => None,
        };
        let (buffer, resource) = self.picture(width, height)?;
        let client = self.client(badge)?;
        let old_buffer = core::mem::replace(&mut client.buffer, buffer);
        let old = core::mem::replace(&mut client.resource, resource);
        (client.width, client.height, client.fit) = (width, height, fit);
        if self.active() == Some(badge) && !self.is_resting {
            self.scan_out(badge);
            self.show_all(badge);
        }
        if let Scanout::Virtio(gpu) = &mut self.scanout {
            let _ = gpu.destroy(old);
        }
        drop(old_buffer);
        println!("hxgpu: {} shows {width}x{height}", self.name);
        Ok(())
    }

    fn detach(&mut self, badge: usize) -> Result<(), Error> {
        let previous = self.active();
        self.order.retain(|&b| b != badge);
        self.hand_over(previous);
        let client = self.clients.remove(&badge).ok_or(Error::NotAttached)?;
        if let Scanout::Virtio(gpu) = &mut self.scanout {
            let _ = gpu.destroy(client.resource);
        }
        Ok(())
    }
}

struct Gpu {
    outputs: Vec<Output>,
}

impl Gpu {
    fn output(&mut self, output: u8) -> Result<&mut Output, Error> {
        self.outputs.get_mut(usize::from(output)).ok_or(Error::NoOutput)
    }
}

impl Server for Gpu {
    fn outputs(&mut self, _: &Caller) -> Result<u8, Error> {
        Ok(self.outputs.len() as u8)
    }

    fn mode(&mut self, _: &Caller, output: u8) -> Result<Mode, Error> {
        let o = self.output(output)?;
        Ok(Mode {
            width: o.width as u32,
            height: o.height as u32,
            format: o.format,
        })
    }

    fn attach(&mut self, caller: &Caller, output: u8) -> Result<u32, Error> {
        self.output(output)?.attach(caller.badge)
    }

    fn page(&mut self, caller: &Caller, output: u8, index: u32) -> Result<Cap, Error> {
        let client = self.output(output)?.client(caller.badge)?;
        let frame = client.buffer.frame(index as usize).ok_or(Error::OutOfRange)?;
        Ok(Cap::Slot(frame))
    }

    fn present(&mut self, caller: &Caller, output: u8) -> Result<(), Error> {
        let o = self.output(output)?;
        o.client(caller.badge)?;
        let previous = o.active();
        o.order.retain(|&b| b != caller.badge);
        o.order.push(caller.badge);
        match previous == Some(caller.badge) {
            true => o.show_all(caller.badge),
            false => o.hand_over(previous),
        }
        Ok(())
    }

    fn flush(&mut self, caller: &Caller, output: u8, x: u32, y: u32, width: u32, height: u32) -> Result<(), Error> {
        let o = self.output(output)?;
        let client = o.client(caller.badge)?;
        let (wide, tall) = (client.width, client.height);
        let (x, y, width, height) = (x as usize, y as usize, width as usize, height as usize);
        let inside =
            x.checked_add(width).is_some_and(|r| r <= wide) && y.checked_add(height).is_some_and(|b| b <= tall);
        if !inside {
            return Err(Error::OutOfRange);
        }
        if o.active() != Some(caller.badge) {
            return Err(Error::NotActive);
        }
        o.show(caller.badge, x, y, width, height);
        Ok(())
    }

    fn notify(&mut self, caller: &Caller, output: u8, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::OutOfRange);
        };
        let client = match self.output(output).and_then(|o| o.client(caller.badge)) {
            Ok(client) => client,
            Err(e) => {
                let _ = space::destroy(signal);
                return Err(e);
            }
        };
        if let Some(old) = client.watcher.replace(Notification(signal)) {
            let _ = space::destroy(old.0);
        }
        Ok(())
    }

    fn active(&mut self, caller: &Caller, output: u8) -> Result<bool, Error> {
        Ok(self.output(output)?.active() == Some(caller.badge))
    }

    fn brightness(&mut self, _: &Caller, output: u8) -> Result<u8, Error> {
        let backlight = self.output(output)?.backlight.as_ref();
        backlight.map(Backlight::percent).ok_or(Error::Unsupported)
    }

    fn set_brightness(&mut self, caller: &Caller, output: u8, percent: u8) -> Result<(), Error> {
        let output = self.output(output)?;
        output.client(caller.badge)?;
        let backlight = output.backlight.as_mut().ok_or(Error::Unsupported)?;
        backlight.set_percent(percent);
        Ok(())
    }

    fn rest(&mut self, caller: &Caller, output: u8, is_resting: bool) -> Result<(), Error> {
        let output = self.output(output)?;
        if output.active() != Some(caller.badge) {
            return Err(Error::NotActive);
        }
        output.rest(is_resting);
        Ok(())
    }

    fn preset(&mut self, _: &Caller, output: u8, index: u8) -> Result<Option<Preset>, Error> {
        let output = self.output(output)?;
        let native = (output.width as u32, output.height as u32);
        let describe = |&(width, height): &(u32, u32)| Preset {
            width,
            height,
            is_stretched: output.is_stretching() && (width, height) != native,
        };
        Ok(output.sizes().get(usize::from(index)).map(describe))
    }

    fn resize(&mut self, caller: &Caller, output: u8, width: u32, height: u32) -> Result<(), Error> {
        self.output(output)?.resize(caller.badge, (width, height))
    }

    fn detach(&mut self, caller: &Caller, output: u8) -> Result<(), Error> {
        self.output(output)?.detach(caller.badge)
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let (Some(devices), Some(service)) = (hxrt::lookup(DEVICES), hxrt::lookup(SERVICE)) else {
        println!("hxgpu: needs {DEVICES} and {SERVICE}");
        return 1;
    };
    let Ok(devices) = device::Client::connect(Endpoint(devices)) else {
        println!("hxgpu: cannot reach {DEVICES}");
        return 1;
    };
    let Ok(pool) = Pool::new() else {
        println!("hxgpu: cannot reach hxroot for memory");
        return 1;
    };
    Adapters::find(&devices).serve();
    let mut outputs = virtio_outputs(&devices, &pool);
    if outputs.is_empty() || !belongs_to_virtio(&devices) {
        match framebuffer(&devices, &pool) {
            Ok(mut screen) => {
                screen.backlight = Backlight::find(&devices);
                if let Some(backlight) = &screen.backlight {
                    println!("hxgpu: backlight at {}%", backlight.percent());
                }
                outputs.insert(0, screen);
            }
            Err(e) => println!("hxgpu: {e}"),
        }
    }
    for (i, o) in outputs.iter().enumerate() {
        println!("hxgpu: output {i}: {} {}x{}", o.name, o.width, o.height);
    }
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => {
            listener.serve(&mut Service(Gpu { outputs }), |_| false);
            0
        }
        Err(e) => {
            println!("hxgpu: {e:?}");
            1
        }
    }
}
