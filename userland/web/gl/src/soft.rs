use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;

use crate::acts::{Act, Area, Blend, Look, Stream};
use crate::lanes::{EVERY, LANES, Lane, Lanes, Machine, ROW, Textures, compile};
use crate::link::{Linked, columns};

const SAMPLES: usize = 4;
const SPOTS: [(i64, i64); SAMPLES] = [(96, 32), (224, 96), (32, 160), (160, 224)];
const FINE: i64 = 256;
const MAX_REACH: f32 = 1_048_576.0;
const MAX_VERTICES: usize = 1 << 22;
const LEAST_W: f32 = 1e-6;
const MAX_WORKERS: usize = 8;
const STRIPS_PER_WORKER: usize = 4;
const LEAST_STRIP: usize = 16;
const SHARED_FROM_PIXELS: i64 = 32 * 1024;
const BLOCK_ROWS: usize = LANES / ROW;

struct Entry {
    location: u32,
    columns: u32,
    width: usize,
}

pub struct Program {
    vertex: Lanes,
    fragment: Lanes,
    entries: Vec<Entry>,
    width: usize,
}

impl Program {
    pub fn new(linked: &Linked) -> Result<Self, String> {
        let entries = linked.inputs.iter().map(|input| {
            let (columns, width) = columns(&input.ty);
            Entry {
                location: input.location,
                columns,
                width: width as usize,
            }
        });
        Ok(Self {
            vertex: compile(linked, true)?,
            fragment: compile(linked, false)?,
            entries: entries.collect(),
            width: linked.varying_width,
        })
    }
}

struct Texture {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
    wraps: (u8, u8),
    smooth: bool,
    is_cube: bool,
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub is_opaque: bool,
    pub pixels: Vec<u32>,
}

#[derive(Default)]
pub struct Stage {
    width: usize,
    height: usize,
    is_opaque: bool,
    colors: Vec<[u32; SAMPLES]>,
    depths: Vec<[f32; SAMPLES]>,
    buffers: HashMap<u32, Vec<u32>>,
    textures: HashMap<u32, Arc<Texture>>,
}

struct Units(Vec<Option<Arc<Texture>>>);

fn wrapped(at: i32, size: i32, wrap: u8) -> i32 {
    match wrap {
        0 => at.rem_euclid(size),
        1 => {
            let at = at.rem_euclid(2 * size);
            at.min(2 * size - 1 - at)
        }
        _ => at.clamp(0, size - 1),
    }
}

impl Texture {
    fn texel(&self, face: usize, x: i32, y: i32) -> [f32; 4] {
        let (x, y) = (
            wrapped(x, self.width, self.wraps.0),
            wrapped(y, self.height, self.wraps.1),
        );
        let pixel = self
            .pixels
            .get(self.face_size() * face + (y * self.width + x) as usize)
            .copied()
            .unwrap_or(0);
        pixel.to_le_bytes().map(|b| f32::from(b) / 255.0)
    }

    const fn face_size(&self) -> usize {
        self.width as usize * self.height as usize
    }

    fn toward(&self, x: f32, y: f32, z: f32) -> [f32; 4] {
        let (wide, tall, deep) = (x.abs(), y.abs(), z.abs());
        let (face, across, along, most) = if wide >= tall && wide >= deep {
            let is_back = x < 0.0;
            (usize::from(is_back), if is_back { z } else { -z }, -y, wide)
        } else if tall >= deep {
            let is_back = y < 0.0;
            (2 + usize::from(is_back), x, if is_back { -z } else { z }, tall)
        } else {
            let is_back = z < 0.0;
            (4 + usize::from(is_back), if is_back { -x } else { x }, -y, deep)
        };
        self.at(face, (across / most + 1.0) / 2.0, (along / most + 1.0) / 2.0)
    }

    fn at(&self, face: usize, x: f32, y: f32) -> [f32; 4] {
        let (x, y) = (x * self.width as f32, y * self.height as f32);
        if !x.is_finite() || !y.is_finite() {
            return [0.0; 4];
        }
        if !self.smooth {
            return self.texel(face, x.floor() as i32, y.floor() as i32);
        }
        let (x, y) = (x - 0.5, y - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let (a, b) = (x - left, y - top);
        let (left, top) = (left as i32, top as i32);
        let near = [
            self.texel(face, left, top),
            self.texel(face, left.wrapping_add(1), top),
            self.texel(face, left, top.wrapping_add(1)),
            self.texel(face, left.wrapping_add(1), top.wrapping_add(1)),
        ];
        std::array::from_fn(|c| {
            let upper = near[0][c] + (near[1][c] - near[0][c]) * a;
            let lower = near[2][c] + (near[3][c] - near[2][c]) * a;
            upper + (lower - upper) * b
        })
    }
}

impl Textures for Units {
    fn sample(&self, unit: usize, [x, y]: [&Lane; 2], depth: Option<&Lane>) -> [Lane; 4] {
        let mut out = [[0.0; LANES], [0.0; LANES], [0.0; LANES], [1.0; LANES]];
        if let Some(texture) = self
            .0
            .get(unit)
            .and_then(Option::as_ref)
            .filter(|t| t.is_cube == depth.is_some())
        {
            for i in 0..LANES {
                let color = match depth {
                    Some(z) => texture.toward(x[i], y[i], z[i]),
                    None => texture.at(0, x[i], y[i]),
                };
                (0..4).for_each(|c| out[c][i] = color[c]);
            }
        }
        out
    }
}

#[derive(Clone)]
struct Vertex {
    place: [f32; 4],
    values: Vec<f32>,
}

impl Vertex {
    fn between(&self, other: &Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            place: std::array::from_fn(|i| mix(self.place[i], other.place[i])),
            values: self
                .values
                .iter()
                .zip(&other.values)
                .map(|(a, b)| mix(*a, *b))
                .collect(),
        }
    }
}

struct Corner {
    x: i64,
    y: i64,
    z: f32,
    back: f32,
    values: Vec<f32>,
}

struct Edge {
    dx: i64,
    dy: i64,
    base: i64,
    bias: i64,
}

impl Edge {
    fn new(a: &Corner, b: &Corner) -> Self {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let is_owner = dy < 0 || dy == 0 && dx > 0;
        Self {
            dx,
            dy,
            base: dy * a.x - dx * a.y,
            bias: i64::from(is_owner) - 1,
        }
    }

    const fn at(&self, x: i64, y: i64) -> i64 {
        self.dx * y - self.dy * x + self.base
    }
}

struct Triangle {
    corners: [Corner; 3],
    edges: [Edge; 3],
    area: f32,
    is_front: bool,
    bounds: (i64, i64, i64, i64),
}

struct Pass<'a> {
    program: &'a Program,
    look: &'a Look,
    units: &'a Units,
    uniforms: &'a [f32],
    width: usize,
    height: usize,
}

struct Strip<'a> {
    top: i64,
    width: usize,
    colors: &'a mut [[u32; SAMPLES]],
    depths: &'a mut [[f32; SAMPLES]],
}

struct Setup<'a> {
    look: &'a Look,
    height: usize,
    bounds: (i64, i64, i64, i64),
    triangles: Vec<Triangle>,
}

fn workers() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| thread::available_parallelism().map_or(1, |n| n.get().min(MAX_WORKERS)))
}

fn pack(color: [f32; 4]) -> u32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    u32::from_le_bytes(color.map(byte))
}

fn open(color: u32) -> [f32; 4] {
    color.to_le_bytes().map(|b| f32::from(b) / 255.0)
}

const fn spread(channels: u8) -> u32 {
    let mut mask = 0;
    let mut i = 0;
    while i < 4 {
        if channels >> i & 1 == 1 {
            mask |= 0xff << (8 * i);
        }
        i += 1;
    }
    mask
}

fn factor(code: u8, source: [f32; 4], target: [f32; 4], fixed: [f32; 4], c: usize) -> f32 {
    match code {
        0 => 0.0,
        1 => 1.0,
        2 => source[c],
        3 => 1.0 - source[c],
        4 => source[3],
        5 => 1.0 - source[3],
        6 => target[3],
        7 => 1.0 - target[3],
        8 => target[c],
        9 => 1.0 - target[c],
        10 if c == 3 => 1.0,
        10 => source[3].min(1.0 - target[3]),
        11 => fixed[c],
        12 => 1.0 - fixed[c],
        13 => fixed[3],
        _ => 1.0 - fixed[3],
    }
}

fn blended(own: &Blend, fixed: [f32; 4], source: [f32; 4], target: u32) -> [f32; 4] {
    let target = open(target);
    let source = source.map(|v| v.clamp(0.0, 1.0));
    std::array::from_fn(|c| {
        let (from, into, kind) = if c == 3 { own.alpha } else { own.color };
        let a = source[c] * factor(from, source, target, fixed, c);
        let b = target[c] * factor(into, source, target, fixed, c);
        match kind {
            0 => a + b,
            1 => a - b,
            _ => b - a,
        }
    })
}

fn passes(test: u8, new: f32, old: f32) -> bool {
    match test {
        0 => false,
        1 => new < old,
        2 => new == old,
        3 => new <= old,
        4 => new > old,
        5 => new != old,
        6 => new >= old,
        _ => true,
    }
}

impl Stage {
    fn limit(&self, area: Option<Area>) -> (i64, i64, i64, i64) {
        let (width, height) = (self.width as i64, self.height as i64);
        let Some(area) = area else {
            return (0, 0, width, height);
        };
        let left = i64::from(area.x).clamp(0, width);
        let right = (i64::from(area.x) + i64::from(area.width)).clamp(left, width);
        let bottom = (height - i64::from(area.y)).clamp(0, height);
        let top = (height - i64::from(area.y) - i64::from(area.height)).clamp(0, bottom);
        (left, top, right, bottom)
    }

    pub fn run(&mut self, acts: Vec<Act>, program_of: impl Fn(u32) -> Option<Rc<Program>>) -> Picture {
        for act in acts {
            match act {
                Act::Begin {
                    width,
                    height,
                    keeps,
                    is_opaque,
                } => {
                    let count = width as usize * height as usize;
                    let is_same = (self.width, self.height) == (width as usize, height as usize);
                    (self.width, self.height, self.is_opaque) = (width as usize, height as usize, is_opaque);
                    if !is_same || !keeps {
                        self.colors.clear();
                        self.colors.resize(count, [0; SAMPLES]);
                        self.depths.clear();
                        self.depths.resize(count, [1.0; SAMPLES]);
                    }
                }
                Act::Buffer { id, words } => {
                    self.buffers.insert(id, words);
                }
                Act::Texture {
                    id,
                    width,
                    height,
                    pixels,
                    wraps,
                    smooth,
                    is_cube,
                    ..
                } => {
                    let texture = Texture {
                        width: width.max(1) as i32,
                        height: height.max(1) as i32,
                        pixels,
                        wraps,
                        smooth: smooth.0,
                        is_cube,
                    };
                    self.textures.insert(id, Arc::new(texture));
                }
                Act::Program { .. } => {}
                Act::Forget { id } => {
                    self.buffers.remove(&id);
                    self.textures.remove(&id);
                }
                Act::Clear {
                    color,
                    depth,
                    area,
                    channels,
                } => self.clear(color, depth, area, channels),
                Act::Draw {
                    program,
                    streams,
                    order,
                    first,
                    count,
                    has_lines,
                    uniforms,
                    textures,
                    look,
                } => {
                    if let Some(program) = program_of(program) {
                        let uniforms: Vec<f32> = uniforms.into_iter().map(f32::from_bits).collect();
                        let run = (order, first as usize, count as usize, has_lines);
                        self.draw(&program, &streams, run, &uniforms, &textures, &look);
                    }
                }
            }
        }
        self.picture()
    }

    fn picture(&self) -> Picture {
        let pixels = self.colors.iter().map(|samples| {
            let color = match samples.iter().all(|s| *s == samples[0]) {
                true => samples[0].to_le_bytes(),
                false => std::array::from_fn(|c| {
                    let sum: u32 = samples.iter().map(|s| s >> (8 * c) & 0xff).sum();
                    ((sum + SAMPLES as u32 / 2) / SAMPLES as u32) as u8
                }),
            };
            let alpha = if self.is_opaque { 255 } else { color[3] };
            u32::from_be_bytes([alpha, color[0].min(alpha), color[1].min(alpha), color[2].min(alpha)])
        });
        Picture {
            width: self.width as u32,
            height: self.height as u32,
            is_opaque: self.is_opaque,
            pixels: pixels.collect(),
        }
    }

    fn clear(&mut self, color: Option<[f32; 4]>, depth: Option<f32>, area: Option<Area>, channels: u8) {
        let (left, top, right, bottom) = self.limit(area);
        let (color, mask) = (color.map(pack), spread(channels));
        for y in top as usize..bottom as usize {
            let span = y * self.width + left as usize..y * self.width + right as usize;
            if let Some(color) = color {
                for samples in &mut self.colors[span.clone()] {
                    *samples = samples.map(|old| old & !mask | color & mask);
                }
            }
            if let Some(depth) = depth {
                self.depths[span].fill([depth; SAMPLES]);
            }
        }
    }

    fn shade(
        &self,
        program: &Program,
        streams: &[Stream],
        uniforms: &[f32],
        units: &Units,
        all: &[u32],
    ) -> Vec<Vertex> {
        let mut machine = Machine::new(&program.vertex, uniforms);
        let mut out = Vec::with_capacity(all.len());
        let none = Vec::new();
        for batch in all.chunks(LANES) {
            for (entry, cells) in program.entries.iter().zip(&program.vertex.inputs) {
                for column in 0..entry.columns {
                    let stream = streams.iter().find(|s| s.location == entry.location + column);
                    let words = stream.and_then(|s| self.buffers.get(&s.buffer)).unwrap_or(&none);
                    for part in 0..entry.width {
                        let mut lane = [0.0; LANES];
                        for (value, vertex) in lane.iter_mut().zip(batch) {
                            let given = stream.filter(|s| part < s.size as usize).and_then(|s| {
                                let at = s.offset as usize / 4 + *vertex as usize * (s.stride as usize / 4) + part;
                                words.get(at)
                            });
                            let rest = if part == 3 { 1.0 } else { 0.0 };
                            *value = given.map_or(rest, |w| f32::from_bits(*w));
                        }
                        let cell = cells[column as usize * entry.width + part];
                        machine.cells[cell as usize] = lane;
                    }
                }
            }
            machine.start(&program.vertex, EVERY >> (LANES - batch.len()), units);
            for i in 0..batch.len() {
                let read = |cell: &u32| machine.cells.get(*cell as usize).map_or(0.0, |lane| lane[i]);
                out.push(Vertex {
                    place: std::array::from_fn(|c| read(&program.vertex.output[c])),
                    values: program.vertex.varyings.iter().map(read).collect(),
                });
            }
        }
        out
    }

    fn draw(
        &mut self,
        program: &Program,
        streams: &[Stream],
        (order, first, count, has_lines): (Option<u32>, usize, usize, bool),
        uniforms: &[f32],
        textures: &[u32],
        look: &Look,
    ) {
        let count = count.min(MAX_VERTICES);
        let wanted: Vec<u32> = match order {
            Some(order) => {
                let words = self.buffers.get(&order).map_or(&[][..], Vec::as_slice);
                words.iter().skip(first).take(count).copied().collect()
            }
            None => (first as u32..(first + count) as u32).collect(),
        };
        let mut unique = wanted.clone();
        unique.sort_unstable();
        unique.dedup();
        let units = Units(textures.iter().map(|t| self.textures.get(t).cloned()).collect());
        let vertices = self.shade(program, streams, uniforms, &units, &unique);
        let mut setup = Setup {
            look,
            height: self.height,
            bounds: self.limit(look.scissor),
            triangles: Vec::new(),
        };
        let vertex = |i: &u32| unique.binary_search(i).ok().map(|at| &vertices[at]);
        if has_lines {
            for pair in wanted.as_chunks::<2>().0 {
                if let (Some(a), Some(b)) = (vertex(&pair[0]), vertex(&pair[1])) {
                    setup.line(a, b);
                }
            }
        } else {
            for three in wanted.as_chunks::<3>().0 {
                if let (Some(a), Some(b), Some(c)) = (vertex(&three[0]), vertex(&three[1]), vertex(&three[2])) {
                    setup.triangle([a, b, c]);
                }
            }
        }
        let pass = Pass {
            program,
            look,
            units: &units,
            uniforms,
            width: self.width,
            height: self.height,
        };
        pass.paint(&setup.triangles, &mut self.colors, &mut self.depths);
    }
}

impl Setup<'_> {
    fn line(&mut self, a: &Vertex, b: &Vertex) {
        let view = self.look.view;
        let (w, h) = (view.width.max(1) as f32, view.height.max(1) as f32);
        let at = |v: &Vertex| (v.place[0] / v.place[3] * w, v.place[1] / v.place[3] * h);
        let ((ax, ay), (bx, by)) = (at(a), at(b));
        let length = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt().max(1e-6);
        let (nx, ny) = ((ay - by) / length / w, (bx - ax) / length / h);
        let moved = |v: &Vertex, side: f32| {
            let mut out = v.clone();
            out.place[0] += nx * side * v.place[3];
            out.place[1] += ny * side * v.place[3];
            out
        };
        let (p, q, r, s) = (moved(a, 1.0), moved(a, -1.0), moved(b, 1.0), moved(b, -1.0));
        self.triangle([&p, &q, &r]);
        self.triangle([&r, &q, &s]);
    }

    fn triangle(&mut self, three: [&Vertex; 3]) {
        let height = |v: &Vertex| (v.place[2] + v.place[3]).min(v.place[3] - LEAST_W);
        if three.iter().any(|v| v.place.iter().any(|p| !p.is_finite())) {
            return;
        }
        if three.iter().all(|v| height(v) >= 0.0) {
            return self.flat(three);
        }
        let mut kept: Vec<Vertex> = Vec::with_capacity(4);
        for i in 0..3 {
            let (a, b) = (three[i], three[(i + 1) % 3]);
            let (from, to) = (height(a), height(b));
            if from >= 0.0 {
                kept.push(a.clone());
            }
            if (from >= 0.0) != (to >= 0.0) {
                kept.push(a.between(b, from / (from - to)));
            }
        }
        for i in 2..kept.len() {
            self.flat([&kept[0], &kept[i - 1], &kept[i]]);
        }
    }

    fn flat(&mut self, three: [&Vertex; 3]) {
        let look = self.look;
        let (near, far) = look.depth_range;
        let corner = |v: &Vertex| {
            let back = 1.0 / v.place[3].max(LEAST_W);
            let x = look.view.x as f32 + (v.place[0] * back + 1.0) / 2.0 * look.view.width as f32;
            let y = look.view.y as f32 + (v.place[1] * back + 1.0) / 2.0 * look.view.height as f32;
            let y = self.height as f32 - y;
            let fine = |v: f32| (v.clamp(-MAX_REACH, MAX_REACH) * FINE as f32).round() as i64;
            Corner {
                x: fine(x),
                y: fine(y),
                z: near + (v.place[2] * back + 1.0) / 2.0 * (far - near),
                back,
                values: v.values.iter().map(|value| value * back).collect(),
            }
        };
        let mut c = three.map(corner);
        let area = (c[1].x - c[0].x) * (c[2].y - c[0].y) - (c[1].y - c[0].y) * (c[2].x - c[0].x);
        if area == 0 {
            return;
        }
        let is_ccw = area < 0;
        let is_front = match look.culls {
            Some((front_is_ccw, culls_back)) => {
                let is_front = is_ccw == front_is_ccw;
                if is_front != culls_back {
                    return;
                }
                is_front
            }
            None => is_ccw,
        };
        if is_ccw {
            c.swap(1, 2);
        }
        let low = |pick: fn(&Corner) -> i64| c.iter().map(pick).min().unwrap_or(0).div_euclid(FINE);
        let high = |pick: fn(&Corner) -> i64| c.iter().map(pick).max().unwrap_or(0).div_euclid(FINE) + 1;
        let (left, top, right, bottom) = self.bounds;
        let bounds = (
            left.max(low(|c| c.x)),
            top.max(low(|c| c.y)),
            right.min(high(|c| c.x)),
            bottom.min(high(|c| c.y)),
        );
        if bounds.0 >= bounds.2 || bounds.1 >= bounds.3 {
            return;
        }
        let edges = [
            Edge::new(&c[1], &c[2]),
            Edge::new(&c[2], &c[0]),
            Edge::new(&c[0], &c[1]),
        ];
        self.triangles.push(Triangle {
            corners: c,
            edges,
            area: area.abs() as f32,
            is_front,
            bounds,
        });
    }
}

impl Pass<'_> {
    fn paint(&self, triangles: &[Triangle], colors: &mut [[u32; SAMPLES]], depths: &mut [[f32; SAMPLES]]) {
        let covered: i64 = triangles
            .iter()
            .map(|t| (t.bounds.2 - t.bounds.0) * (t.bounds.3 - t.bounds.1))
            .sum();
        let helpers = match covered >= SHARED_FROM_PIXELS {
            true => workers() - 1,
            false => 0,
        };
        let rows = match helpers {
            0 => self.height,
            _ => (self.height / ((helpers + 1) * STRIPS_PER_WORKER))
                .max(LEAST_STRIP)
                .next_multiple_of(BLOCK_ROWS),
        };
        let size = (rows * self.width).max(1);
        let strips = colors.chunks_mut(size).zip(depths.chunks_mut(size)).enumerate();
        let queue = Mutex::new(strips);
        let work = || {
            let mut machine = Machine::new(&self.program.fragment, self.uniforms);
            loop {
                let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                let Some((at, (colors, depths))) = next else {
                    return;
                };
                let mut strip = Strip {
                    top: (at * rows) as i64,
                    width: self.width,
                    colors,
                    depths,
                };
                for triangle in triangles {
                    self.fill(&mut machine, &mut strip, triangle);
                }
            }
        };
        thread::scope(|scope| {
            for _ in 0..helpers {
                if thread::Builder::new().spawn_scoped(scope, work).is_err() {
                    break;
                }
            }
            work();
        });
    }

    fn fill(&self, machine: &mut Machine, strip: &mut Strip, triangle: &Triangle) {
        let (left, top, right, bottom) = triangle.bounds;
        let rows = (strip.colors.len() / strip.width) as i64;
        let (top, bottom) = (top.max(strip.top), bottom.min(strip.top + rows));
        if top >= bottom {
            return;
        }
        let (across, along) = (ROW as i64, BLOCK_ROWS as i64);
        for y in ((top - top.rem_euclid(along))..bottom).step_by(BLOCK_ROWS) {
            for x in ((left & !(across - 1))..right).step_by(ROW) {
                let is_away = triangle.edges.iter().any(|e| {
                    let far_x = (x + if e.dy < 0 { across } else { 0 }) * FINE;
                    let far_y = (y + if e.dx > 0 { along } else { 0 }) * FINE;
                    e.at(far_x, far_y) < 0
                });
                if !is_away {
                    let bounds = (left, top, right, bottom);
                    self.block(machine, strip, triangle, (x, y), bounds);
                }
            }
        }
    }

    fn block(
        &self,
        machine: &mut Machine,
        strip: &mut Strip,
        triangle: &Triangle,
        (left, top): (i64, i64),
        bounds: (i64, i64, i64, i64),
    ) {
        let Triangle {
            corners: c,
            edges,
            area,
            is_front,
            ..
        } = triangle;
        let (area, is_front) = (*area, *is_front);
        let look = self.look;
        let mut covers = [0u8; LANES];
        let mut depths = [[0f32; SAMPLES]; LANES];
        let mut live = 0u16;
        for i in 0..LANES {
            let (x, y) = (left + (i % ROW) as i64, top + (i / ROW) as i64);
            if x < bounds.0 || y < bounds.1 || x >= bounds.2 || y >= bounds.3 {
                continue;
            }
            let at = (y - strip.top) as usize * self.width + x as usize;
            for (s, spot) in SPOTS.iter().enumerate() {
                let (fx, fy) = (x * FINE + spot.0, y * FINE + spot.1);
                let e = [edges[0].at(fx, fy), edges[1].at(fx, fy), edges[2].at(fx, fy)];
                if (0..3).any(|k| e[k] + edges[k].bias < 0) {
                    continue;
                }
                let z = (0..3).map(|k| e[k] as f32 / area * c[k].z).sum::<f32>();
                let is_near = look.depth.is_none_or(|test| passes(test, z, strip.depths[at][s]));
                if (0.0..=1.0).contains(&z) && is_near {
                    covers[i] |= 1 << s;
                    depths[i][s] = z;
                }
            }
            live |= u16::from(covers[i] != 0) << i;
        }
        if live == 0 {
            return;
        }
        let mut parts = [[0f32; LANES]; 3];
        let mut back = [0f32; LANES];
        for i in 0..LANES {
            let x = (left + (i % ROW) as i64) * FINE + FINE / 2;
            let y = (top + (i / ROW) as i64) * FINE + FINE / 2;
            for k in 0..3 {
                parts[k][i] = edges[k].at(x, y) as f32 / area;
                back[i] += parts[k][i] * c[k].back;
            }
        }
        for (v, cell) in self
            .program
            .fragment
            .varyings
            .iter()
            .enumerate()
            .take(self.program.width)
        {
            if let Some(lane) = machine.cells.get_mut(*cell as usize) {
                let [a, b, d] = [c[0].values[v], c[1].values[v], c[2].values[v]];
                *lane = std::array::from_fn(|i| (parts[0][i] * a + parts[1][i] * b + parts[2][i] * d) / back[i]);
            }
        }
        if let Some(place) = self.program.fragment.place {
            let height = self.height as i64;
            machine.cells[place[0] as usize] = std::array::from_fn(|i| (left + (i % ROW) as i64) as f32 + 0.5);
            machine.cells[place[1] as usize] = std::array::from_fn(|i| (height - top - (i / ROW) as i64) as f32 - 0.5);
            machine.cells[place[2] as usize] =
                std::array::from_fn(|i| (0..3).map(|k| parts[k][i] * c[k].z).sum::<f32>());
            machine.cells[place[3] as usize] = back;
        }
        if let Some(facing) = self.program.fragment.facing {
            machine.cells[facing as usize] = [f32::from(u8::from(is_front)); LANES];
        }
        machine.start(&self.program.fragment, EVERY, self.units);
        live &= !machine.killed;
        let output = self.program.fragment.output.map(|cell| machine.cells[cell as usize]);
        let mask = spread(look.channels);
        for i in (0..LANES).filter(|i| live >> i & 1 == 1) {
            let at = ((top - strip.top) as usize + i / ROW) * self.width + left as usize + i % ROW;
            let source: [f32; 4] = std::array::from_fn(|k| output[k][i]);
            let solid = pack(source);
            for s in (0..SAMPLES).filter(|s| covers[i] >> s & 1 == 1) {
                let old = strip.colors[at][s];
                let new = match &look.blend {
                    Some(blend) => pack(blended(blend, look.blend_color, source, old)),
                    None => solid,
                };
                strip.colors[at][s] = old & !mask | new & mask;
                if look.writes_depth && look.depth.is_some() {
                    strip.depths[at][s] = depths[i][s];
                }
            }
        }
    }
}
