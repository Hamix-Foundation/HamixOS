use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const DEFAULT_ITERATIONS: u64 = 4000;
const STALL: Duration = Duration::from_secs(30);
const EDGES: [u64; 12] = [
    0,
    1,
    2,
    0x7f,
    0x80,
    0xff,
    0x7fff,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    u64::MAX,
];

pub struct Random(u64);

impl Random {
    pub const fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn next_word(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next_word() % limit.max(1) as u64) as usize
    }
}

fn change(random: &mut Random, data: &mut Vec<u8>, seeds: &[&[u8]]) {
    if data.is_empty() {
        data.push(random.next_word() as u8);
        return;
    }
    let at = random.below(data.len());
    let span = 1 + random.below(32);
    let end = (at + span).min(data.len());
    match random.below(8) {
        0 => data[at] ^= 1 << random.below(8),
        1 => data[at] = random.next_word() as u8,
        2 | 3 => {
            let edge = EDGES[random.below(EDGES.len())];
            let width = [1, 2, 4, 8][random.below(4)];
            let bytes = match random.below(2) {
                0 => edge.to_le_bytes()[..width].to_vec(),
                _ => edge.to_be_bytes()[8 - width..].to_vec(),
            };
            data.iter_mut()
                .skip(at)
                .zip(bytes)
                .for_each(|(slot, byte)| *slot = byte);
        }
        4 => data.truncate(at),
        5 => {
            data.drain(at..end);
        }
        6 => {
            let copy = data[at..end].to_vec();
            let to = random.below(data.len());
            data.splice(to..to, copy);
        }
        _ => {
            let other = seeds[random.below(seeds.len())];
            let from = random.below(other.len());
            let piece = &other[from..(from + span).min(other.len())];
            data.splice(at..end, piece.iter().copied());
        }
    }
}

pub fn mutate(random: &mut Random, seeds: &[&[u8]]) -> Vec<u8> {
    let mut data = seeds[random.below(seeds.len())].to_vec();
    for _ in 0..1 + random.below(8) {
        change(random, &mut data, seeds);
    }
    data
}

pub fn iterations() -> u64 {
    std::env::var("HX_FUZZ_ITERATIONS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(DEFAULT_ITERATIONS)
}

fn keep(name: &str, round: u64, input: &[u8]) -> String {
    let path = std::env::temp_dir().join(format!("hxfuzz-{name}-{round}.bin"));
    match std::fs::write(&path, input) {
        Ok(()) => path.display().to_string(),
        Err(error) => format!("not saved: {error}"),
    }
}

fn watch(name: &str, progress: Arc<AtomicU64>) {
    let name = name.to_string();
    std::thread::spawn(move || {
        let mut seen = 0;
        loop {
            std::thread::sleep(STALL);
            let now = progress.load(Ordering::Relaxed);
            if now == u64::MAX {
                return;
            }
            if now == seen {
                eprintln!("{name}: round {now} does not finish");
                std::process::abort();
            }
            seen = now;
        }
    });
}

pub fn run(name: &str, seeds: &[&[u8]], case: impl Fn(&[u8])) {
    let progress = Arc::new(AtomicU64::new(0));
    watch(name, progress.clone());
    for seed in seeds {
        case(seed);
    }
    let mut random = Random::new(name.bytes().fold(0x9e37_79b9_7f4a_7c15, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    }));
    let rounds = iterations();
    for round in 1..=rounds {
        let input = mutate(&mut random, seeds);
        progress.store(round, Ordering::Relaxed);
        if catch_unwind(AssertUnwindSafe(|| case(&input))).is_err() {
            let saved = keep(name, round, &input);
            progress.store(u64::MAX, Ordering::Relaxed);
            panic!("{name}: round {round} panicked, input {saved}");
        }
    }
    progress.store(u64::MAX, Ordering::Relaxed);
    println!("{name}: {rounds} rounds");
}
