#![no_std]
#![no_main]

extern crate alloc;

mod shapes;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use hxproto::{Message, Protocol, Structure, audio, battery, gpu_info, net, proc, setup, slot, swap, vfs, window};
use hxrt::ipc::{Endpoint, Msg, Notification};
use hxrt::println;
use hxrt::space;
use hxrt::sync::Mutex;
use hxrt::sys::abi::message::{MSG_MAX_LENGTH, receive_window};
use hxrt::sys::abi::syscall::MSG_REGS_IN_CPU;
use hxrt::sys::abi::{CPtr, MessageInfo};

use shapes::{Body, Random};

hxrt::main!(main);

const SERVICES: [(&str, &str, &Protocol); 11] = [
    ("vfs", vfs::ROOT_HANDLE, &vfs::PROTOCOL),
    ("proc", proc::SERVICE, &proc::PROTOCOL),
    ("net", net::SERVICE, &net::PROTOCOL),
    ("display", window::SERVICE, &window::PROTOCOL),
    ("audio", audio::SERVICE, &audio::PROTOCOL),
    ("swap", swap::SERVICE, &swap::PROTOCOL),
    ("time", "/svc/time", &hxproto::time::PROTOCOL),
    ("battery", battery::SERVICE, &battery::PROTOCOL),
    ("gpu-info", gpu_info::SERVICE, &gpu_info::PROTOCOL),
    ("setup", setup::SERVICE, &setup::PROTOCOL),
    ("slot", slot::SERVICE, &slot::PROTOCOL),
];
const SUICIDAL: [&str; 16] = [
    "exit",
    "terminate",
    "kill",
    "signal",
    "signal_group",
    "signal_all",
    "queue_signal",
    "report_stop",
    "pledge",
    "exec_staged",
    "replace",
    "fork_start",
    "seat",
    "appoint_shell",
    "set_rest",
    "sync_all",
];
const PATIENT: [&str; 4] = ["read", "write", "read_window", "drain"];
const PATIENT_SHARE: usize = 64;
const TYPICAL_ROUNDS: usize = 20_000;
const CAPS_KEPT: usize = 48;
const REPLY_SLOTS: usize = 3;
const WORKERS_MAX: usize = 48;
const IDLE: usize = usize::MAX;
const LOOK_NS: u64 = 100_000_000;
const PATIENCE_LOOKS: usize = 4;

struct Storm {
    protocol: &'static Protocol,
    messages: Vec<&'static Message>,
    structures: Vec<&'static Structure>,
    service: CPtr,
    gifts: [CPtr; 2],
    held: Mutex<Vec<CPtr>>,
    done: AtomicUsize,
    accepted: AtomicUsize,
    rounds: usize,
    asking: [AtomicUsize; WORKERS_MAX],
}

fn call(target: CPtr, label: usize, body: &Body) -> (bool, Vec<CPtr>) {
    let _deferral = hxrt::signal::defer();
    let Ok(slots) = space::alloc_slots(REPLY_SLOTS) else {
        return (false, Vec::new());
    };
    let buffer = hxrt::sys::ipc_buffer();
    let length = body.words.len().min(MSG_MAX_LENGTH);
    let mut registers = [0; MSG_REGS_IN_CPU];
    for (at, &word) in body.words[..length].iter().enumerate() {
        match registers.get_mut(at) {
            Some(register) => *register = word,
            None => buffer.msg[at] = word,
        }
    }
    let caps = body.caps.len().min(buffer.caps_or_badges.len());
    buffer.caps_or_badges[..caps].copy_from_slice(&body.caps[..caps]);
    buffer.receive_cnode = space::cnode();
    buffer.receive_index = slots;
    buffer.receive_depth = receive_window(usize::BITS as usize, REPLY_SLOTS);
    let reply = Endpoint(target).call(&Msg {
        info: MessageInfo::new(label, 0, caps, length),
        badge: 0,
        mr: registers,
    });
    buffer.receive_cnode = 0;
    buffer.receive_index = 0;
    buffer.receive_depth = 0;
    let unwrapped = reply.info.caps_unwrapped();
    let filled = (0..reply.info.extra_caps())
        .filter(|at| unwrapped & 1 << at == 0)
        .count()
        .min(REPLY_SLOTS);
    (filled..REPLY_SLOTS).for_each(|at| space::free_slot(slots + at));
    let is_accepted = reply.label() == hxproto::REPLY;
    (is_accepted, (slots..slots + filled).collect())
}

impl Storm {
    fn pick_cap(&self, random: &mut Random) -> CPtr {
        let held = self.held.lock();
        match random.below(4) {
            0 => self.gifts[random.below(self.gifts.len())],
            1 => self.service,
            _ if held.is_empty() => self.service,
            _ => held[random.below(held.len())],
        }
    }

    fn keep(&self, caps: Vec<CPtr>, random: &mut Random) {
        let mut held = self.held.lock();
        for cap in caps {
            if held.len() >= CAPS_KEPT {
                let at = random.below(held.len());
                let old = held.swap_remove(at);
                let _ = space::destroy(old);
            }
            held.push(cap);
        }
    }

    fn round(&self, worker: usize, random: &mut Random) {
        let chosen = random.below(self.messages.len());
        let message = self.messages[chosen];
        if PATIENT.contains(&message.name) && random.below(PATIENT_SHARE) != 0 {
            return;
        }
        self.asking[worker].store(chosen, Ordering::Relaxed);
        let body = shapes::body(message, &self.structures, random, |random| self.pick_cap(random));
        let target = match random.below(3) {
            0 => self.service,
            _ => self.pick_cap(random),
        };
        let target = if self.gifts.contains(&target) {
            self.service
        } else {
            target
        };
        let (is_accepted, caps) = call(target, message.ordinal, &body);
        self.accepted.fetch_add(usize::from(is_accepted), Ordering::Relaxed);
        self.keep(caps, random);
    }

    fn work(&self, worker: usize, seed: u64) {
        let mut random = Random::new(seed);
        while self.done.fetch_add(1, Ordering::Relaxed) < self.rounds {
            self.round(worker, &mut random);
        }
        self.asking[worker].store(IDLE, Ordering::Relaxed);
    }
}

fn number(text: Option<&[u8]>) -> Option<usize> {
    core::str::from_utf8(text?).ok()?.parse().ok()
}

fn rage(storm: Arc<Storm>, seed: u64) -> usize {
    let mut workers = 0;
    let mut seen = 0;
    let mut quiet = PATIENCE_LOOKS;
    loop {
        let done = storm.done.load(Ordering::Relaxed);
        if done >= storm.rounds {
            return workers;
        }
        quiet = if done == seen { quiet + 1 } else { 0 };
        seen = done;
        if quiet >= PATIENCE_LOOKS {
            if workers == WORKERS_MAX {
                return workers;
            }
            let (own, worker, seed) = (storm.clone(), workers, seed.wrapping_add(workers as u64 * 7919));
            if hxrt::thread::spawn(move || own.work(worker, seed)).is_err() {
                return workers;
            }
            workers += 1;
            quiet = 0;
        }
        let _ = hxrt::time::sleep_ns(LOOK_NS);
    }
}

fn storm_over(path: &str, protocol: &'static Protocol, rounds: usize) -> Option<Storm> {
    let is_proc = protocol.id == proc::PROTOCOL.id;
    let parent = hxrt::start_info().filter(|_| is_proc).map(|start| start.parent);
    let service = hxrt::lookup(path).or(parent)?;
    let messages = protocol
        .messages
        .iter()
        .filter(|message| !SUICIDAL.contains(&message.name))
        .collect();
    Some(Storm {
        protocol,
        messages,
        structures: protocol.structures().ok()?,
        service,
        gifts: [Notification::new().ok()?.0, Endpoint::new().ok()?.0],
        held: Mutex::new(Vec::new()).ok()?,
        done: AtomicUsize::new(0),
        accepted: AtomicUsize::new(0),
        rounds,
        asking: [const { AtomicUsize::new(IDLE) }; WORKERS_MAX],
    })
}

fn main() -> i32 {
    let mut args = hxrt::args().skip(1);
    let wanted = args.next().and_then(|name| core::str::from_utf8(name).ok());
    let seed = number(args.next()).unwrap_or(1) as u64;
    let rounds = number(args.next()).unwrap_or(TYPICAL_ROUNDS);
    let found = SERVICES.iter().find(|(name, ..)| Some(*name) == wanted);
    let Some(&(_, path, protocol)) = found else {
        println!("usage: hxproto-storm service [seed [rounds]]");
        return 2;
    };
    let Some(storm) = storm_over(path, protocol, rounds).map(Arc::new) else {
        println!("hxproto-storm: {path} is not given to this process");
        return 1;
    };
    println!("hxproto-storm: {} with seed {seed}", storm.protocol.name);
    let workers = rage(storm.clone(), seed);
    println!(
        "hxproto-storm: {} calmed after {} messages, {} accepted, {workers} threads",
        storm.protocol.name,
        storm.done.load(Ordering::Relaxed).min(rounds),
        storm.accepted.load(Ordering::Relaxed)
    );
    for asking in &storm.asking {
        if let Some(message) = storm.messages.get(asking.load(Ordering::Relaxed)) {
            println!("hxproto-storm: still waits for {}", message.name);
        }
    }
    hxrt::exit(0)
}
