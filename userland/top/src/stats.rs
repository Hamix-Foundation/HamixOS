use std::collections::{HashMap, VecDeque};

use hxposix::network::{self, Interface};
use hxposix::system::{self, PROCESS_STOPPED, PROCESS_ZOMBIE, ProcessEntry};
use hxposix::user;

const HISTORY: usize = 600;
const CPU_STATES: usize = 5;
const IDLE_STATE: usize = 4;
const LONG_BYTES: usize = 8;
const US_PER_MS: u64 = 1000;
const MICROWATTS_PER_MILLIWATT: f32 = 1000.0;
const PERMILLE: f32 = 1000.0;

pub struct Sample {
    at_ms: u64,
    cpus: Vec<(u64, u64)>,
    memory_total: u64,
    memory_free: u64,
    processes: Vec<ProcessEntry>,
    interfaces: Vec<Interface>,
    energy_uj: Option<u64>,
    gpu_loads: Vec<i64>,
}

fn longs(name: &str) -> Vec<i64> {
    system::sysctl(name)
        .map(|raw| {
            let (words, _) = raw.as_chunks::<LONG_BYTES>();
            words.iter().map(|&w| i64::from_ne_bytes(w)).collect()
        })
        .unwrap_or_default()
}

fn long(name: &str) -> u64 {
    longs(name).first().copied().unwrap_or(0).max(0) as u64
}

pub fn text(name: &str) -> String {
    system::sysctl(name)
        .map(|raw| {
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            String::from_utf8_lossy(&raw[..end]).trim().to_string()
        })
        .unwrap_or_default()
}

impl Sample {
    pub fn take() -> Self {
        let times = longs("kern.cp_times");
        let cpus = times
            .as_chunks::<CPU_STATES>()
            .0
            .iter()
            .map(|states| {
                let idle = states[IDLE_STATE].max(0) as u64;
                let busy: i64 = states
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| i != IDLE_STATE)
                    .map(|(_, v)| v)
                    .sum();
                (busy.max(0) as u64, idle)
            })
            .collect();
        Self {
            at_ms: system::uptime_ms().unwrap_or(0),
            cpus,
            memory_total: long("hw.physmem"),
            memory_free: long("hw.usermem"),
            processes: system::processes().unwrap_or_default(),
            interfaces: network::interfaces().unwrap_or_default(),
            energy_uj: longs("hw.energy").first().and_then(|&uj| u64::try_from(uj).ok()),
            gpu_loads: longs("hw.gpu.loads"),
        }
    }
}

pub struct Process {
    pub pid: i32,
    pub user: String,
    pub state: char,
    pub memory: u64,
    pub cpu: f32,
    pub command: String,
    pub system: bool,
}

pub struct Network {
    pub name: String,
    pub down: f64,
    pub up: f64,
    pub total_down: u64,
    pub total_up: u64,
    pub down_history: VecDeque<f32>,
    pub up_history: VecDeque<f32>,
}

pub struct Gpu {
    pub name: String,
    pub load: Option<f32>,
    pub history: VecDeque<f32>,
}

pub struct Stats {
    pub model: String,
    pub host: String,
    pub uptime_ms: u64,
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub cpu_history: VecDeque<f32>,
    pub memory_total: u64,
    pub memory_used: u64,
    pub memory_history: VecDeque<f32>,
    pub network: Option<Network>,
    pub watts: Option<f32>,
    pub gpus: Vec<Gpu>,
    pub processes: Vec<Process>,
    users: HashMap<u32, String>,
}

fn push(history: &mut VecDeque<f32>, value: f32) {
    if history.len() == HISTORY {
        history.pop_front();
    }
    history.push_back(value);
}

fn load(before: (u64, u64), now: (u64, u64)) -> f32 {
    let busy = now.0.saturating_sub(before.0);
    let idle = now.1.saturating_sub(before.1);
    match busy + idle {
        0 => 0.0,
        total => busy as f32 / total as f32,
    }
}

fn state_of(state: u8) -> char {
    match state {
        PROCESS_STOPPED => 'T',
        PROCESS_ZOMBIE => 'Z',
        _ => 'R',
    }
}

fn shorter_model(model: &str) -> String {
    let mut short = model
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace(" CPU", "")
        .replace("Processor", "");
    if let Some(at) = short.find(" @") {
        short.truncate(at);
    }
    short.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Stats {
    pub fn new() -> Self {
        let host = system::uname().map(|u| u.nodename).unwrap_or_default();
        let model = shorter_model(&text("hw.model"));
        let gpus = text("hw.gpu.names")
            .lines()
            .map(|name| Gpu {
                name: String::from(name),
                load: None,
                history: VecDeque::new(),
            })
            .collect();
        Self {
            model,
            host,
            uptime_ms: 0,
            cpu: 0.0,
            cores: Vec::new(),
            cpu_history: VecDeque::new(),
            memory_total: 0,
            memory_used: 0,
            memory_history: VecDeque::new(),
            network: None,
            watts: None,
            gpus,
            processes: Vec::new(),
            users: HashMap::new(),
        }
    }

    fn user(&mut self, uid: u32) -> String {
        self.users
            .entry(uid)
            .or_insert_with(|| user::by_uid(uid).map_or_else(|| uid.to_string(), |u| u.name))
            .clone()
    }

    pub fn update(&mut self, before: &Sample, now: &Sample) {
        self.uptime_ms = now.at_ms;
        self.cores = before.cpus.iter().zip(&now.cpus).map(|(&b, &n)| load(b, n)).collect();
        let sum = |s: &Sample| s.cpus.iter().fold((0, 0), |(b, i), &(cb, ci)| (b + cb, i + ci));
        self.cpu = load(sum(before), sum(now));
        push(&mut self.cpu_history, self.cpu);
        self.memory_total = now.memory_total;
        self.memory_used = now.memory_total.saturating_sub(now.memory_free);
        let used = match now.memory_total {
            0 => 0.0,
            total => self.memory_used as f32 / total as f32,
        };
        push(&mut self.memory_history, used);
        let elapsed_ms = now.at_ms.saturating_sub(before.at_ms).max(1);
        self.update_processes(before, now, elapsed_ms);
        self.update_network(before, now, elapsed_ms);
        self.watts = before
            .energy_uj
            .zip(now.energy_uj)
            .map(|(then, now)| now.saturating_sub(then) as f32 / elapsed_ms as f32 / MICROWATTS_PER_MILLIWATT);
        for (gpu, &load) in self.gpus.iter_mut().zip(&now.gpu_loads) {
            gpu.load = u16::try_from(load).ok().map(|permille| f32::from(permille) / PERMILLE);
            if let Some(load) = gpu.load {
                push(&mut gpu.history, load);
            }
        }
    }

    fn update_processes(&mut self, before: &Sample, now: &Sample, elapsed_ms: u64) {
        let previous: HashMap<(i32, &str), u64> = before
            .processes
            .iter()
            .map(|p| ((p.pid, p.command.as_str()), p.runtime_us))
            .collect();
        let elapsed_us = (elapsed_ms * US_PER_MS) as f32;
        let mut processes = Vec::with_capacity(now.processes.len());
        for p in &now.processes {
            let key = (p.pid, p.command.as_str());
            let spent = previous.get(&key).map_or(0, |&old| p.runtime_us.saturating_sub(old));
            processes.push(Process {
                pid: p.pid,
                user: match p.system {
                    true => String::from("system"),
                    false => self.user(p.uid),
                },
                state: state_of(p.state),
                memory: p.memory,
                cpu: spent as f32 / elapsed_us * 100.0,
                command: p.command.clone(),
                system: p.system,
            });
        }
        self.processes = processes;
    }

    fn update_network(&mut self, before: &Sample, now: &Sample, elapsed_ms: u64) {
        let Some(link) = now.interfaces.iter().find(|i| i.up).or(now.interfaces.first()) else {
            self.network = None;
            return;
        };
        let old = before.interfaces.iter().find(|i| i.name == link.name);
        let rate = |now: u64, then: Option<u64>| {
            then.map_or(0.0, |t| now.saturating_sub(t) as f64 * 1000.0 / elapsed_ms as f64)
        };
        let down = rate(link.received, old.map(|o| o.received));
        let up = rate(link.sent, old.map(|o| o.sent));
        let network = self.network.get_or_insert_with(|| Network {
            name: String::new(),
            down: 0.0,
            up: 0.0,
            total_down: 0,
            total_up: 0,
            down_history: VecDeque::new(),
            up_history: VecDeque::new(),
        });
        network.name.clone_from(&link.name);
        (network.down, network.up) = (down, up);
        (network.total_down, network.total_up) = (link.received, link.sent);
        push(&mut network.down_history, down as f32);
        push(&mut network.up_history, up as f32);
    }
}
