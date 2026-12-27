use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::Builder;
use std::time::{Duration, Instant};

use hxweb_wire::{Notice, Order, Pace, UNKNOWN_LENGTH};

use crate::bytes::{Cache, CacheReader, Pipe, PipeReader, lock};
use crate::libav::{AUDIO, CHANNELS, Decoder, Frame, Params, Source, Speaker, VIDEO};
use crate::tracks::{SECOND, Sample, Span, Track, common};

const RATE: u32 = 48_000;
const STACK: usize = 1 << 20;
const READ_AHEAD: i64 = 20 * SECOND;
const KEPT_BEHIND: i64 = 10 * SECOND;
const MAX_BYTES: usize = 64 << 20;
const TICK: Duration = Duration::from_millis(40);
const REPORT_EVERY: Duration = Duration::from_millis(200);
const START_MARGIN: i64 = 300_000;
const LATE: i64 = 60_000;
const DRIFT: i64 = 30_000;
const MAX_WIDTH: u32 = 1920;
const MAX_HEIGHT: u32 = 1200;
const MAX_THREADS: usize = 4;

pub type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

#[derive(Clone, Copy)]
struct Clock {
    base: i64,
    since: Option<Instant>,
    speed: u32,
}

impl Clock {
    fn now(&self) -> i64 {
        let run = self.since.map_or(0, |s| s.elapsed().as_micros() as i64);
        self.base + run * i64::from(self.speed) / 100
    }

    fn set(&mut self, time: i64) {
        self.base = time;
        self.since = self.since.map(|_| Instant::now());
    }

    fn run(&mut self, on: bool) {
        self.base = self.now();
        self.since = on.then(Instant::now);
    }
}

struct State {
    tracks: [Track; 2],
    has: [bool; 2],
    is_ready: [bool; 2],
    clock: Clock,
    serial: u64,
    target: i64,
    wants_play: bool,
    is_finished: bool,
    is_closed: bool,
    is_reading: bool,
    file_seek: Option<i64>,
    shifts: HashMap<u32, i64>,
    volume: u8,
    fit: (u32, u32),
    length: Option<i64>,
    pace: Pace,
}

struct Shared {
    film: u32,
    is_live: bool,
    state: Mutex<State>,
    changed: Condvar,
    notify: Notify,
}

pub struct Film {
    shared: Arc<Shared>,
    pipes: HashMap<u32, Arc<Pipe>>,
    cache: Option<Arc<Cache>>,
}

fn millis(time: i64) -> u32 {
    (time.max(0) / 1000).min(i64::from(u32::MAX - 1)) as u32
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    Builder::new().name(name.into()).stack_size(STACK).spawn(work).map(drop)
}

impl State {
    fn needs(&self, kind: usize, time: i64, margin: i64) -> bool {
        if !self.has[kind] {
            return false;
        }
        let track = &self.tracks[kind];
        let is_last = self.is_finished && track.end() <= time + margin;
        !is_last && track.span_at(time).is_none_or(|(_, to)| to < time + margin)
    }

    fn is_starving(&self, margin: i64) -> bool {
        let time = self.clock.now();
        (VIDEO..=AUDIO).any(|k| self.needs(k, time, margin) || self.has[k] && !self.is_ready[k])
    }

    fn end(&self) -> i64 {
        (VIDEO..=AUDIO).map(|k| self.tracks[k].end()).max().unwrap_or(0)
    }

    fn spans(&self, part: Option<u32>) -> Vec<Span> {
        let [video, audio] = [VIDEO, AUDIO].map(|k| self.tracks[k].spans(part));
        match (video.is_empty(), audio.is_empty()) {
            (false, false) => common(&video, &audio),
            (true, _) => audio,
            (_, true) => video,
        }
    }

    fn judge(&mut self) -> Pace {
        let has_any = self.has[VIDEO] || self.has[AUDIO];
        let is_over = has_any && self.is_finished && self.clock.now() >= self.end();
        let is_starting = self.is_ready != [true; 2] && (VIDEO..=AUDIO).any(|k| self.has[k] && !self.is_ready[k]);
        if is_over && !is_starting {
            return Pace::Ended;
        }
        if is_starting && self.serial > 0 && self.pace == Pace::Seeking {
            return Pace::Seeking;
        }
        if !self.wants_play {
            return Pace::Paused;
        }
        let margin = if self.clock.since.is_some() { 0 } else { START_MARGIN };
        match !has_any || self.is_starving(margin) {
            true => Pace::Waiting,
            false => Pace::Playing,
        }
    }

    fn forget_old(&mut self) {
        if self.tracks.iter().map(|t| t.bytes).sum::<usize>() > MAX_BYTES {
            let limit = self.clock.now() - KEPT_BEHIND;
            self.tracks.iter_mut().for_each(|t| t.forget_before(limit));
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(PoisonError::into_inner)
    }

    fn wait_for<'a>(&self, state: MutexGuard<'a, State>, time: Duration) -> MutexGuard<'a, State> {
        let waited = self.changed.wait_timeout(state, time);
        waited.unwrap_or_else(PoisonError::into_inner).0
    }

    fn tell(&self, notice: Notice) {
        (self.notify)(notice);
    }

    fn tell_loaded(&self, part: u32) {
        let wanted = self.is_live.then_some(part);
        let spans = self.state().spans(wanted);
        let spans = spans.into_iter().map(|(a, b)| (millis(a), millis(b))).collect();
        self.tell(Notice::Loaded {
            film: self.film,
            part,
            spans,
        });
    }

    fn know(&self, length: Option<i64>, params: &[Option<Arc<Params>>; 2]) {
        let mut state = self.state();
        state.length = state.length.or(length);
        for (has, params) in state.has.iter_mut().zip(params) {
            *has |= params.is_some();
        }
        let (length, has_sound) = (state.length, state.has[AUDIO]);
        self.changed.notify_all();
        drop(state);
        let (width, height) = params[VIDEO].as_ref().map_or((0, 0), |p| p.size());
        self.tell(Notice::Known {
            film: self.film,
            length: length.map_or(UNKNOWN_LENGTH, millis),
            width,
            height,
            has_sound,
        });
    }

    fn fail(&self) {
        self.tell(Notice::Failed { film: self.film });
    }

    fn read_pipe(self: &Arc<Self>, part: u32, pipe: &Arc<Pipe>) {
        while !pipe.is_closed() {
            let dry = {
                let shared = self.clone();
                move || shared.tell_loaded(part)
            };
            let reader = PipeReader {
                pipe: pipe.clone(),
                dry,
                position: 0,
            };
            match Source::open(reader, false) {
                Some(source) => {
                    let params = [VIDEO, AUDIO].map(|k| source.params(k).map(Arc::new));
                    self.know(source.length, &params);
                    for mut packet in source {
                        let Some(params) = params[packet.kind].clone() else {
                            continue;
                        };
                        let mut state = self.state();
                        let kind = packet.kind;
                        let shift = state.shifts.get(&part).copied().unwrap_or(0);
                        packet.pts += shift;
                        packet.dts += shift;
                        state.tracks[kind].insert(Sample { packet, params, part });
                        state.is_finished = false;
                        state.forget_old();
                        self.changed.notify_all();
                    }
                }
                None if !pipe.is_closed() => self.fail(),
                None => {}
            }
            pipe.skip_to_restart();
        }
    }

    fn read_file(self: &Arc<Self>, cache: &Arc<Cache>) {
        let film = self.film;
        let notify = self.notify.clone();
        let mut reader = CacheReader {
            cache: cache.clone(),
            want: move |offset| notify(Notice::Want { film, offset }),
            position: 0,
        };
        reader.wait_for_start();
        let Some(mut source) = Source::open(reader, true) else {
            return if self.state().is_closed { () } else { self.fail() };
        };
        let params = [VIDEO, AUDIO].map(|k| source.params(k).map(Arc::new));
        self.know(source.length, &params);
        let mut told = Instant::now();
        loop {
            let mut state = self.state();
            loop {
                if state.is_closed {
                    return;
                }
                if let Some(to) = state.file_seek.take() {
                    state.tracks.iter_mut().for_each(Track::clear);
                    state.is_reading = true;
                    drop(state);
                    source.seek(to);
                    state = self.state();
                    continue;
                }
                let ahead = (VIDEO..=AUDIO)
                    .filter(|k| state.has[*k])
                    .map(|k| state.tracks[k].end())
                    .min();
                let is_full = ahead.is_some_and(|a| a > state.clock.now() + READ_AHEAD)
                    || state.tracks.iter().map(|t| t.bytes).sum::<usize>() > MAX_BYTES;
                if state.is_reading && !is_full {
                    break;
                }
                state = self.wait_for(state, REPORT_EVERY);
            }
            drop(state);
            let next = source.next();
            let mut state = self.state();
            if state.file_seek.is_some() {
                continue;
            }
            match next {
                Some(packet) => {
                    if let Some(params) = params[packet.kind].clone() {
                        let kind = packet.kind;
                        state.tracks[kind].insert(Sample {
                            packet,
                            params,
                            part: 0,
                        });
                        state.forget_old();
                    }
                }
                None => (state.is_reading, state.is_finished) = (false, true),
            }
            self.changed.notify_all();
            let is_done = !state.is_reading;
            drop(state);
            if is_done || told.elapsed() > REPORT_EVERY {
                told = Instant::now();
                self.tell_loaded(0);
            }
        }
    }

    fn direct(&self) {
        let mut told = (Pace::Paused, i64::MIN, Instant::now());
        let mut state = self.state();
        while !state.is_closed {
            let pace = state.judge();
            let runs = pace == Pace::Playing;
            if runs != state.clock.since.is_some() {
                state.clock.run(runs);
                self.changed.notify_all();
            }
            state.pace = pace;
            let time = match pace {
                Pace::Ended => state.end(),
                Pace::Seeking => state.target,
                _ => state.clock.now(),
            };
            let is_due = told.0 != pace || told.1 != time && told.2.elapsed() >= REPORT_EVERY;
            if is_due {
                told = (pace, time, Instant::now());
                drop(state);
                self.tell(Notice::At {
                    film: self.film,
                    time: millis(time),
                    pace,
                });
                state = self.state();
            }
            state = self.wait_for(state, TICK);
        }
    }

    fn next_sample(&self, kind: usize, serial: &mut u64, last: &mut Option<Arc<Sample>>) -> Step {
        let mut state = self.state();
        loop {
            if state.is_closed {
                return Step::Stop;
            }
            if state.serial != *serial {
                (*serial, *last) = (state.serial, None);
                return Step::Seek(state.target);
            }
            let track = &state.tracks[kind];
            let next = match last {
                Some(last) => track.after(last),
                None => track
                    .key_for(state.target)
                    .or_else(|| track.first_key_near(state.target)),
            };
            if let Some(next) = next {
                *last = Some(next.clone());
                return Step::Decode(next);
            }
            if state.is_finished && !track.is_empty() {
                return Step::Drain;
            }
            state = self.wait(state);
        }
    }

    fn wait_for_more(&self, serial: u64) {
        let mut state = self.state();
        while !state.is_closed && state.serial == serial && state.is_finished {
            state = self.wait(state);
        }
    }

    fn mark_ready(&self, kind: usize, serial: u64) {
        let mut state = self.state();
        if state.serial == serial && !state.is_ready[kind] {
            state.is_ready[kind] = true;
            self.changed.notify_all();
        }
    }

    fn decode(self: &Arc<Self>, kind: usize) {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS));
        let mut sink = Sink::new(kind);
        let (mut serial, mut last, mut from) = (0, None, 0);
        let mut decoder: Option<(Arc<Params>, Decoder)> = None;
        loop {
            match self.next_sample(kind, &mut serial, &mut last) {
                Step::Stop => return,
                Step::Seek(to) => {
                    from = to;
                    if let Some((_, decoder)) = &mut decoder {
                        decoder.flush();
                    }
                    sink.reset();
                }
                Step::Drain => {
                    if let Some((_, decoder)) = &mut decoder {
                        decoder.send(None);
                        while let Some(frame) = decoder.receive() {
                            sink.take(self, decoder, &frame, serial, from);
                        }
                        decoder.flush();
                    }
                    self.mark_ready(kind, serial);
                    self.wait_for_more(serial);
                }
                Step::Decode(sample) => {
                    if decoder.as_ref().is_none_or(|(p, _)| !Arc::ptr_eq(p, &sample.params)) {
                        let threads = if kind == VIDEO { threads } else { 1 };
                        decoder = Decoder::new(&sample.params, threads).map(|d| (sample.params.clone(), d));
                    }
                    let Some((_, decoder)) = &mut decoder else {
                        self.fail();
                        self.state().has[kind] = false;
                        continue;
                    };
                    let is_taken = decoder.send(Some(&sample.packet));
                    while let Some(frame) = decoder.receive() {
                        sink.take(self, decoder, &frame, serial, from);
                    }
                    if !is_taken {
                        decoder.send(Some(&sample.packet));
                    }
                }
            }
        }
    }
}

enum Step {
    Stop,
    Seek(i64),
    Drain,
    Decode(Arc<Sample>),
}

struct Sink {
    kind: usize,
    speaker: Option<Speaker>,
    is_mute: bool,
}

impl Sink {
    fn new(kind: usize) -> Self {
        Self {
            kind,
            speaker: None,
            is_mute: false,
        }
    }

    fn reset(&mut self) {
        if let Some(speaker) = &mut self.speaker {
            speaker.silence();
        }
    }

    fn take(&mut self, film: &Shared, decoder: &mut Decoder, frame: &Frame, serial: u64, from: i64) {
        let Some(pts) = frame.pts else {
            return;
        };
        match self.kind {
            VIDEO => show(film, decoder, pts, serial, from),
            _ => self.play(film, decoder, frame, pts, serial, from),
        }
    }

    fn play(&mut self, film: &Shared, decoder: &mut Decoder, frame: &Frame, pts: i64, serial: u64, from: i64) {
        let speed = film.state().clock.speed;
        let mut samples = decoder.samples(frame, RATE, speed);
        let length = (samples.len() / CHANNELS) as i64 * SECOND / i64::from(RATE) * i64::from(speed) / 100;
        if pts + length <= from {
            return;
        }
        film.mark_ready(AUDIO, serial);
        if self.speaker.is_none() && !self.is_mute {
            self.speaker = Speaker::open(RATE);
            self.is_mute = self.speaker.is_none();
        }
        let mut state = film.state();
        while state.clock.since.is_none() {
            if state.is_closed || state.serial != serial {
                return;
            }
            state = film.wait(state);
        }
        let volume = i32::from(state.volume);
        let ahead = pts - state.clock.now();
        drop(state);
        let Some(speaker) = &mut self.speaker else {
            std::thread::sleep(Duration::from_micros(ahead.clamp(0, SECOND) as u64));
            return;
        };
        if volume != 100 {
            samples
                .iter_mut()
                .for_each(|s| *s = (i32::from(*s) * volume / 100) as i16);
        }
        if !speaker.write(&samples) {
            (self.speaker, self.is_mute) = (None, true);
            return;
        }
        let heard = pts + length - speaker.delay() * i64::from(speed) / 100;
        let mut state = film.state();
        if state.serial == serial && state.clock.since.is_some() && (state.clock.now() - heard).abs() > DRIFT {
            state.clock.set(heard.max(from));
            film.changed.notify_all();
        }
    }
}

fn show(film: &Shared, decoder: &mut Decoder, pts: i64, serial: u64, from: i64) {
    let mut state = film.state();
    if pts + LATE < from && !state.is_ready[VIDEO] {
        return;
    }
    let is_first = !state.is_ready[VIDEO];
    while !is_first {
        if state.is_closed || state.serial != serial {
            return;
        }
        let ahead = pts - state.clock.now();
        if state.clock.since.is_none() {
            state = film.wait(state);
        } else if ahead > 0 {
            let wait = ahead * 100 / i64::from(state.clock.speed);
            state = film.wait_for(state, Duration::from_micros(wait as u64));
        } else if ahead < -LATE {
            return;
        } else {
            break;
        }
    }
    let (width, height) = state.fit;
    drop(state);
    let size = (width.min(MAX_WIDTH), height.min(MAX_HEIGHT));
    if size.0 > 0 && size.1 > 0 {
        if let Some(pixels) = decoder.picture(size.0, size.1) {
            film.tell(Notice::Frame {
                film: film.film,
                width: size.0,
                height: size.1,
                opaque: true,
                pixels,
            });
        }
    }
    film.mark_ready(VIDEO, serial);
}

impl Film {
    pub fn open(film: u32, is_live: bool, notify: Notify) -> io::Result<Self> {
        let state = State {
            tracks: Default::default(),
            has: [false; 2],
            is_ready: [false; 2],
            clock: Clock {
                base: 0,
                since: None,
                speed: 100,
            },
            serial: 0,
            target: 0,
            wants_play: false,
            is_finished: false,
            is_closed: false,
            is_reading: true,
            file_seek: None,
            shifts: HashMap::new(),
            volume: 100,
            fit: (0, 0),
            length: None,
            pace: Pace::Paused,
        };
        let shared = Arc::new(Shared {
            film,
            is_live,
            state: Mutex::new(state),
            changed: Condvar::new(),
            notify,
        });
        for (kind, name) in [(VIDEO, "video"), (AUDIO, "audio")] {
            let own = shared.clone();
            spawn(name, move || own.decode(kind))?;
        }
        let own = shared.clone();
        spawn("director", move || own.direct())?;
        let cache = (!is_live).then(Arc::<Cache>::default);
        if let Some(cache) = cache.clone() {
            let own = shared.clone();
            spawn("reader", move || own.read_file(&cache))?;
        }
        Ok(Self {
            shared,
            pipes: HashMap::new(),
            cache,
        })
    }

    fn pipe(&mut self, part: u32) -> io::Result<&Arc<Pipe>> {
        if !self.pipes.contains_key(&part) {
            let pipe = Arc::<Pipe>::default();
            let (own, source) = (self.shared.clone(), pipe.clone());
            spawn("reader", move || own.read_pipe(part, &source))?;
            self.pipes.insert(part, pipe);
        }
        Ok(&self.pipes[&part])
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.shared.state());
        self.shared.changed.notify_all();
    }

    fn seek(&self, to: i64) {
        let is_live = self.shared.is_live;
        self.change(|state| {
            let is_here = (VIDEO..=AUDIO).all(|k| !state.has[k] || state.tracks[k].covers(to));
            state.serial += 1;
            state.target = to;
            state.is_ready = [false; 2];
            state.clock.base = to;
            state.clock.since = None;
            state.pace = Pace::Seeking;
            if !is_live && !is_here {
                state.file_seek = Some(to);
                state.is_finished = false;
            }
        });
    }

    pub fn obey(&mut self, order: Order) -> io::Result<()> {
        let micros = |ms: u32| i64::from(ms) * 1000;
        match order {
            Order::Feed { part, bytes, .. } => self.pipe(part)?.feed(bytes),
            Order::Restart { part, .. } => self.pipe(part)?.restart(),
            Order::Fill {
                offset, total, bytes, ..
            } => {
                if let Some(cache) = &self.cache {
                    cache.fill(offset, total, bytes);
                }
            }
            Order::Refuse { .. } => {
                if let Some(cache) = &self.cache {
                    cache.close();
                }
            }
            Order::Cut { part, from, to, .. } => {
                self.change(|s| {
                    let is_own = |t: &Track| !t.spans(Some(part)).is_empty();
                    let tracks = s.tracks.iter_mut().filter(|t| is_own(t));
                    tracks.for_each(|t| t.cut(micros(from), micros(to)));
                });
                self.shared.tell_loaded(part);
            }
            Order::Shift { part, is_back, by, .. } => {
                let by = if is_back { -micros(by) } else { micros(by) };
                self.change(|s| {
                    s.shifts.insert(part, by);
                });
            }
            Order::Finish { .. } => self.change(|s| s.is_finished = true),
            Order::Play { .. } => self.change(|s| s.wants_play = true),
            Order::Pause { .. } => self.change(|s| s.wants_play = false),
            Order::Seek { to, .. } => self.seek(micros(to)),
            Order::Sound { volume, .. } => self.change(|s| s.volume = volume),
            Order::Speed { percent, .. } => self.change(|s| {
                s.clock.base = s.clock.now();
                s.clock.since = s.clock.since.map(|_| Instant::now());
                s.clock.speed = percent;
            }),
            Order::Fit { width, height, .. } => {
                let is_still = self.shared.state().clock.since.is_none();
                let (now, has_video) = {
                    let mut state = self.shared.state();
                    let is_new = state.fit != (width, height);
                    state.fit = (width, height);
                    (state.clock.now(), is_new && state.has[VIDEO])
                };
                if is_still && has_video {
                    self.seek(now);
                }
            }
            Order::Open { .. } | Order::Close { .. } | Order::Render { .. } => {}
        }
        Ok(())
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.change(|s| s.is_closed = true);
        self.pipes.values().for_each(|p| p.close());
        if let Some(cache) = &self.cache {
            cache.close();
        }
    }
}
