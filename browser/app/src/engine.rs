use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use hxproto::vfs::{self, IO_BYTES};
use hxrt::ipc::Notification;
use hxrt::sync::Mutex;
use hxweb_wire::{Command, MAX_MESSAGE, Notice, Order, Pointer, Report};
use nook_ui::app::vfs_root;
use nook_ui::session::{Child, Launch, Session};

use crate::error::BrowserError;
use nook_browser_core::Link;

const ENGINE: Program = Program {
    path: "/usr/libexec/hxweb-page",
    name: "hxweb-page",
};
const PLAYER: Program = Program {
    path: "/usr/libexec/hxweb-media",
    name: "hxweb-media",
};
const HEADER: usize = 4;
const MAX_QUEUED: usize = 4096;

struct Program {
    path: &'static str,
    name: &'static str,
}

struct Codec<In> {
    decode: fn(&[u8]) -> Option<In>,
    replaces: fn(&In, &In) -> bool,
}

struct Queue<T> {
    items: VecDeque<T>,
    closed: bool,
}

struct Channel<Out, In> {
    incoming: Arc<Mutex<Queue<In>>>,
    outgoing: Arc<Mutex<Queue<Out>>>,
    ready: Notification,
}

pub struct Engine {
    channel: Channel<Command, Report>,
    player: Channel<Order, Notice>,
    has_player: AtomicBool,
    pub pid: u64,
}

struct Frames {
    stream: vfs::Client,
    bytes: Vec<u8>,
    start: usize,
}

impl Frames {
    fn fill(&mut self, wanted: usize) -> bool {
        if self.start > 0 && self.bytes.len() < self.start + wanted {
            self.bytes.drain(..self.start);
            self.start = 0;
        }
        while self.bytes.len() < self.start + wanted {
            match self.stream.read(IO_BYTES as u32) {
                Ok(data) if !data.as_slice().is_empty() => self.bytes.extend_from_slice(data.as_slice()),
                _ => return false,
            }
        }
        true
    }

    fn next<In>(&mut self, decode: fn(&[u8]) -> Option<In>) -> Option<In> {
        if !self.fill(HEADER) {
            return None;
        }
        let header = self.bytes[self.start..self.start + HEADER].try_into().ok()?;
        let length = u32::from_le_bytes(header) as usize;
        if length > MAX_MESSAGE || !self.fill(HEADER + length) {
            return None;
        }
        let body = self.start + HEADER;
        let message = decode(&self.bytes[body..body + length]);
        self.start = body + length;
        if self.start == self.bytes.len() {
            self.bytes = Vec::new();
            self.start = 0;
        }
        message
    }
}

impl<T> Queue<T> {
    const fn new() -> Self {
        Self {
            items: VecDeque::new(),
            closed: false,
        }
    }
}

fn receive<In>(stream: vfs::Client, incoming: &Mutex<Queue<In>>, waker: Notification, codec: &Codec<In>) {
    let mut frames = Frames {
        stream,
        bytes: Vec::new(),
        start: 0,
    };
    loop {
        let message = frames.next(codec.decode);
        let mut queue = incoming.lock();
        queue.closed = message.is_none();
        if let Some(new) = message {
            queue.items.retain(|old| !(codec.replaces)(&new, old));
            queue.items.push_back(new);
        }
        let closed = queue.closed;
        drop(queue);
        waker.signal();
        if closed {
            let _ = frames.stream.release();
            return;
        }
    }
}

fn transmit<Out>(stream: vfs::Client, outgoing: &Mutex<Queue<Out>>, ready: Notification, encode: fn(&Out) -> Vec<u8>) {
    loop {
        let (messages, closed) = {
            let mut queue = outgoing.lock();
            (core::mem::take(&mut queue.items), queue.closed)
        };
        for message in &messages {
            let body = encode(message);
            let mut frame = Vec::with_capacity(HEADER + body.len());
            frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
            frame.extend_from_slice(&body);
            if stream.write_all(&frame).is_err() {
                outgoing.lock().closed = true;
                break;
            }
        }
        if closed {
            let _ = stream.release();
            return;
        }
        if messages.is_empty() {
            ready.wait();
        }
    }
}

impl<Out: Send + 'static, In: Send + 'static> Channel<Out, In> {
    fn new() -> Result<Self, BrowserError> {
        let no_memory = |_| BrowserError::NoMemory;
        Ok(Self {
            incoming: Arc::new(Mutex::new(Queue::new()).map_err(no_memory)?),
            outgoing: Arc::new(Mutex::new(Queue::new()).map_err(no_memory)?),
            ready: Notification::new().map_err(no_memory)?,
        })
    }

    fn launch(
        &self,
        program: &Program,
        session: &Session,
        waker: Notification,
        encode: fn(&Out) -> Vec<u8>,
        codec: Codec<In>,
    ) -> Result<Child, BrowserError> {
        let root = vfs_root().ok_or(BrowserError::NoService)?;
        let (order_end, orders) = root.open_pipe()?;
        let (answers, answer_end) = root.open_pipe()?;
        let argv = [String::from(program.name)];
        let environment = session.environment(&[]);
        let launch = Launch {
            path: program.path,
            argv: &argv,
            environment: &environment,
            directory: None,
            stdio: [Some(order_end.endpoint().0), Some(answer_end.endpoint().0), None],
        };
        let mut child = match session.spawn(&launch) {
            Ok(child) => child,
            Err(e) => {
                let _ = order_end.release();
                let _ = answer_end.release();
                return Err(BrowserError::Spawn(e));
            }
        };
        child.lend(order_end);
        child.lend(answer_end);
        let no_memory = |_| BrowserError::NoMemory;
        let (filled, drained, ready) = (self.incoming.clone(), self.outgoing.clone(), self.ready);
        hxrt::thread::spawn(move || receive(answers, &filled, waker, &codec)).map_err(no_memory)?;
        hxrt::thread::spawn(move || transmit(orders, &drained, ready, encode)).map_err(no_memory)?;
        Ok(child)
    }

    fn send(&self, message: Out, replaces: fn(&Out, &Out) -> bool) {
        let mut queue = self.outgoing.lock();
        if queue.closed || queue.items.len() >= MAX_QUEUED {
            return;
        }
        if queue.items.back().is_some_and(|last| replaces(&message, last)) {
            queue.items.pop_back();
        }
        queue.items.push_back(message);
        drop(queue);
        self.ready.signal();
    }

    fn take(&self) -> (Vec<In>, bool) {
        let mut queue = self.incoming.lock();
        (core::mem::take(&mut queue.items).into(), queue.closed)
    }
}

impl<Out, In> Drop for Channel<Out, In> {
    fn drop(&mut self) {
        self.outgoing.lock().closed = true;
        self.ready.signal();
    }
}

fn is_newer_frame(new: &Notice, old: &Notice) -> bool {
    matches!((new, old), (Notice::Frame { film, .. }, Notice::Frame { film: other, .. }) if film == other)
}

fn is_newer_place(new: &Command, old: &Command) -> bool {
    let is_move = |c: &Command| {
        matches!(
            c,
            Command::Pointer {
                action: Pointer::Move,
                ..
            }
        )
    };
    is_move(new) && is_move(old) || matches!((new, old), (Command::Scrolled { .. }, Command::Scrolled { .. }))
}

pub fn has_player() -> bool {
    let Some(Ok(file)) = vfs_root().map(|root| root.open_path(PLAYER.path, vfs::READ, 0)) else {
        return false;
    };
    let _ = file.release();
    true
}

impl Engine {
    pub fn start(session: &Session, waker: Notification) -> Result<(Self, Child), BrowserError> {
        let (channel, player) = (Channel::new()?, Channel::new()?);
        let codec = Codec {
            decode: Report::decode,
            replaces: |_, _| false,
        };
        let child = channel.launch(&ENGINE, session, waker, Command::encode, codec)?;
        let engine = Self {
            channel,
            player,
            has_player: AtomicBool::new(false),
            pid: child.pid,
        };
        Ok((engine, child))
    }

    pub fn needs_player(&self) -> bool {
        !self.has_player.load(Ordering::Relaxed) && !self.player.outgoing.lock().items.is_empty()
    }

    pub fn start_player(&self, session: &Session, waker: Notification) -> Result<Child, BrowserError> {
        self.has_player.store(true, Ordering::Relaxed);
        let codec = Codec {
            decode: Notice::decode,
            replaces: is_newer_frame,
        };
        self.player.launch(&PLAYER, session, waker, Order::encode, codec)
    }
}

impl Link for Engine {
    fn send(&self, command: Command) {
        self.channel.send(command, is_newer_place);
    }

    fn take_reports(&self) -> (Vec<Report>, bool) {
        self.channel.take()
    }

    fn play(&self, order: Order) {
        if !matches!(order, Order::Render { .. }) {
            self.player.send(order, |_, _| false);
        }
    }

    fn take_notices(&self) -> Vec<Notice> {
        self.player.take().0
    }
}
