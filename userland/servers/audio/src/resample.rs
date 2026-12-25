use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::PI;

pub type Frame = [f32; 2];

const HALF: usize = 16;
const TAPS: usize = 2 * HALF;
const PHASES: usize = 256;
const PHASE_BITS: u32 = 32;
const ONE: u64 = 1 << PHASE_BITS;
const PASSBAND: f64 = 0.92;
const KAISER_BETA: f64 = 8.0;
const BESSEL_TERMS: u32 = 24;

fn bessel_i0(x: f64) -> f64 {
    let quarter = x * x / 4.0;
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..=BESSEL_TERMS {
        term *= quarter / f64::from(k * k);
        sum += term;
    }
    sum
}

fn kaiser(t: f64) -> f64 {
    let inside = 1.0 - t * t;
    match inside > 0.0 {
        true => bessel_i0(KAISER_BETA * hxmath::sqrt(inside)) / bessel_i0(KAISER_BETA),
        false => 0.0,
    }
}

fn sinc(x: f64) -> f64 {
    match x.abs() < 1e-12 {
        true => 1.0,
        false => hxmath::sin(PI * x) / (PI * x),
    }
}

fn kernel(cutoff: f64) -> Vec<f32> {
    let mut table = vec![0f32; (PHASES + 1) * TAPS];
    for phase in 0..=PHASES {
        let offset = phase as f64 / PHASES as f64;
        let row = &mut table[phase * TAPS..(phase + 1) * TAPS];
        for (tap, weight) in row.iter_mut().enumerate() {
            let t = tap as f64 - (HALF - 1) as f64 - offset;
            *weight = (cutoff * sinc(cutoff * t) * kaiser(t / HALF as f64)) as f32;
        }
    }
    table
}

pub struct Resampler {
    step: u64,
    position: u64,
    history: VecDeque<Frame>,
    table: Vec<f32>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Option<Self> {
        if from == to || from == 0 || to == 0 {
            return None;
        }
        let cutoff = (f64::from(to) / f64::from(from)).min(1.0) * PASSBAND;
        let mut history = VecDeque::with_capacity(TAPS * 2);
        history.extend(core::iter::repeat_n([0.0; 2], HALF - 1));
        Some(Self {
            step: (u64::from(from) << PHASE_BITS) / u64::from(to),
            position: ((HALF - 1) as u64) << PHASE_BITS,
            history,
            table: kernel(cutoff),
        })
    }

    pub fn latency(&self) -> usize {
        HALF
    }

    fn index(&self) -> usize {
        (self.position >> PHASE_BITS) as usize
    }

    fn ready(&self) -> bool {
        self.index() + HALF < self.history.len()
    }

    fn interpolate(&self) -> Frame {
        let fraction = self.position & (ONE - 1);
        let scaled = fraction * PHASES as u64;
        let phase = (scaled >> PHASE_BITS) as usize;
        let blend = (scaled & (ONE - 1)) as f32 / ONE as f32;
        let low = &self.table[phase * TAPS..(phase + 1) * TAPS];
        let high = &self.table[(phase + 1) * TAPS..(phase + 2) * TAPS];
        let first = self.index() + 1 - HALF;
        let mut out = [0f32; 2];
        for (tap, (a, b)) in low.iter().zip(high).enumerate() {
            let weight = a + (b - a) * blend;
            let sample = self.history[first + tap];
            out[0] += sample[0] * weight;
            out[1] += sample[1] * weight;
        }
        out
    }

    fn trim(&mut self) {
        let spent = (self.index() + 1).saturating_sub(HALF);
        if spent > 0 {
            self.history.drain(..spent);
            self.position -= (spent as u64) << PHASE_BITS;
        }
    }

    pub fn produce(&mut self, input: &mut VecDeque<Frame>, output: &mut [Frame]) -> usize {
        let mut made = 0;
        while made < output.len() {
            while !self.ready() {
                match input.pop_front() {
                    Some(frame) => self.history.push_back(frame),
                    None => return made,
                }
            }
            output[made] = self.interpolate();
            made += 1;
            self.position += self.step;
            self.trim();
        }
        made
    }

    pub fn buffered(&self) -> usize {
        self.history.len().saturating_sub(self.index())
    }
}
