#![no_std]
#![no_main]

extern crate alloc;

mod client;
mod constraints;
mod data;
mod input;
mod memory;
mod protocol;
mod shell;
mod surface;
mod watch;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::Connection;
use hxproto::proc::{self, STDIN};
use hxproto::vfs::{self, CREATE, READ, READY_READ, TRUNCATE, WRITE};
use hxproto::{Bytes, Cap};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;
use hxrt::time::{self, Timer};

use client::{Client, Context, Fault, Keymap};
use watch::{FIRST_CLIENT_BIT, FRAME_BIT, LISTENER_BIT, TRANSFER_BIT, Watch};

hxrt::main!(main);

const VFS: &str = "/svc/vfs";
const DEFAULT_DISPLAY: &str = "wayland-0";
const SOCKET_MODE: u16 = 0o600;
const BACKLOG: u32 = 16;
const MAX_CLIENTS: usize = 32;
const KEYMAP_PATH: &str = "/usr/share/X11/xkb/keymap/hamixos-us.xkb";
const MAX_KEYMAP_BYTES: usize = 1 << 20;

fn variable(name: &str) -> Option<String> {
    hxrt::environment().find_map(|entry| {
        let text = core::str::from_utf8(entry).ok()?;
        let (key, value) = text.split_once('=')?;
        (key == name && !value.is_empty()).then(|| String::from(value))
    })
}

fn vfs_root() -> Option<vfs::Client> {
    match hxrt::lookup(vfs::ROOT_HANDLE) {
        Some(given) => Some(vfs::Client::adopt(Endpoint(given))),
        None => vfs::attach(Endpoint(hxrt::lookup(VFS)?)).ok(),
    }
}

fn runtime_directory(root: &vfs::Client) -> Option<String> {
    let process = proc::Client::connect(Endpoint(hxrt::start_info()?.parent)).ok()?;
    let owner = process.credentials().ok()?.uid;
    variable("XDG_RUNTIME_DIR").filter(|path| root.is_private_directory(path, owner))
}

fn wire_path(path: &str) -> Option<Bytes<{ vfs::PATH_BYTES }>> {
    Bytes::from_slice(path.as_bytes())
}

struct Server<'c> {
    listener: vfs::Client,
    listener_watch: Watch,
    transfer_waker: Notification,
    frame_timer: Timer,
    clients: Vec<Client<'c>>,
    next: u32,
}

impl<'c> Server<'c> {
    fn free_bit(&self) -> Option<u32> {
        (FIRST_CLIENT_BIT..FIRST_CLIENT_BIT + MAX_CLIENTS as u32)
            .find(|&b| self.clients.iter().all(|c| c.watch_bit() != b))
    }

    fn accept(&mut self, connection: &Connection) {
        while let Ok(socket) = self.listener.accept_connection(false) {
            let waker = self
                .free_bit()
                .map(|bit| connection.waker_for(bit).map(|w| Watch::new(w, bit)));
            let Some(Ok(watch)) = waker else {
                println!("hxwayland: too many clients");
                let _ = socket.release();
                continue;
            };
            self.next += 1;
            println!("hxwayland: client {} connected", self.next);
            self.clients.push(Client::new(self.next, socket, watch));
        }
    }

    fn serve(&mut self, ctx: &mut Context<'c>) {
        let mut index = 0;
        while index < self.clients.len() {
            let client = &mut self.clients[index];
            let outcome = client.receive(ctx).and_then(|()| client.flush());
            match outcome {
                Ok(()) => index += 1,
                Err(fault) => {
                    let gone = self.clients.swap_remove(index);
                    finish(gone, &fault);
                }
            }
        }
    }

    fn route(&mut self, ctx: &mut Context<'c>, connection: &Connection) {
        while let Some(event) = connection.event() {
            let owner = self.clients.iter_mut().find_map(|c| c.owns(&event).map(|s| (c, s)));
            if let Some((client, surface)) = owner {
                client.window_event(ctx, surface, &event);
            }
        }
        let mut next_frame: Option<u64> = None;
        for client in &mut self.clients {
            client.settle_popups();
            let due = client.release_frames();
            next_frame = next_frame.into_iter().chain(due).min();
            let _ = client.flush();
        }
        if let Some(due) = next_frame {
            let wait = due.saturating_sub(time::monotonic_ns());
            self.frame_timer.at(time::ticks() + time::ns_to_ticks(wait));
        }
    }

    fn arm(&mut self) -> bool {
        let mut ready = self.listener_watch.arm(&self.listener, READY_READ);
        for client in &mut self.clients {
            ready |= client.arm(self.transfer_waker);
        }
        ready
    }

    fn fired(&mut self, badges: usize) {
        self.listener_watch.fired(badges);
        for client in &mut self.clients {
            client.fired(badges);
        }
    }
}

fn finish(client: Client, fault: &Fault) {
    let number = client.number;
    let mut client = client;
    match fault {
        Fault::Closed => println!("hxwayland: client {number} disconnected"),
        other => {
            println!("hxwayland: client {number} broke the protocol: {other:?}");
            client.report(other);
        }
    }
    client.close();
}

fn inherited_listener() -> Option<vfs::Client> {
    let given = vfs::Client::adopt(Endpoint(hxrt::lookup(STDIN)?));
    match given.stat().map(|s| s.kind) {
        Ok(vfs::KIND_SOCKET) => Some(given),
        _ => None,
    }
}

fn listen(root: &vfs::Client, path: &str) -> Option<vfs::Client> {
    let wire = wire_path(path)?;
    let _ = root.remove(wire, false);
    let listener = root.open_socket().ok()?;
    let bound = root.bind_socket(Cap::Slot(listener.endpoint().0), wire, SOCKET_MODE);
    if let Err(e) = bound.and_then(|()| listener.listen(BACKLOG)) {
        println!("hxwayland: cannot listen on {path}: {e:?}");
        let _ = listener.release();
        return None;
    }
    Some(listener)
}

fn read_whole(root: &vfs::Client, path: &str) -> Option<Vec<u8>> {
    let file = root.open_path(path, READ, 0).ok()?;
    let mut text = Vec::new();
    let complete = loop {
        match file.read(vfs::IO_BYTES as u32) {
            Ok(chunk) if chunk.as_slice().is_empty() => break true,
            Ok(chunk) if text.len() + chunk.as_slice().len() <= MAX_KEYMAP_BYTES => {
                text.extend_from_slice(chunk.as_slice())
            }
            _ => break false,
        }
    };
    let _ = file.release();
    complete.then_some(text)
}

fn keymap(root: &vfs::Client, runtime: &str) -> Option<Keymap> {
    let path = format!("{runtime}/.hxwayland-keymap");
    let file = root
        .open_path(&path, READ | WRITE | CREATE | TRUNCATE, SOCKET_MODE)
        .ok()?;
    let _ = root.remove(wire_path(&path)?, false);
    let Some(mut text) = read_whole(root, KEYMAP_PATH) else {
        println!("hxwayland: no keymap at {KEYMAP_PATH}, clients get none");
        return Some(Keymap::none(file));
    };
    text.push(0);
    match file.write_all(&text) {
        Ok(()) => Some(Keymap::xkb(file, text.len() as u32)),
        Err(_) => Some(Keymap::none(file)),
    }
}

fn main() -> i32 {
    hxproto::proc::grow_from_parent();
    let display = variable("WAYLAND_DISPLAY").unwrap_or_else(|| String::from(DEFAULT_DISPLAY));
    let Some(root) = vfs_root() else {
        println!("hxwayland: no file system");
        return 1;
    };
    let Some(runtime) = runtime_directory(&root) else {
        println!("hxwayland: XDG_RUNTIME_DIR must be a directory only this user can open");
        return 1;
    };
    let path = format!("{runtime}/{display}");
    let connection = match Connection::open() {
        Ok(c) => c,
        Err(e) => {
            println!("hxwayland: no display: {e:?}");
            return 1;
        }
    };
    let listener = inherited_listener().or_else(|| listen(&root, &path));
    let wakers = (
        connection.waker_for(LISTENER_BIT),
        connection.waker_for(TRANSFER_BIT),
        connection.waker_for(FRAME_BIT).map(Timer::new),
    );
    let (Some(listener), Some(keymap), (Ok(listener_waker), Ok(transfer_waker), Ok(Ok(frame_timer)))) =
        (listener, keymap(&root, &runtime), wakers)
    else {
        println!("hxwayland: cannot start");
        return 1;
    };
    println!("hxwayland: listening on {path}");
    let mut ctx = Context::new(&connection, &keymap, &root);
    let mut server = Server {
        listener,
        listener_watch: Watch::new(listener_waker, LISTENER_BIT),
        transfer_waker,
        frame_timer,
        clients: Vec::new(),
        next: 0,
    };
    loop {
        server.accept(&connection);
        server.serve(&mut ctx);
        server.route(&mut ctx, &connection);
        if !server.arm() {
            server.fired(connection.wait_for_badges());
        }
    }
}
