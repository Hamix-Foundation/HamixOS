use std::collections::HashMap;
use std::rc::Rc;

use crate::acts::{Act, Area, Blend, Code, Look, Mips, Stream, encode};
use crate::ir::{Module, Ty};
use crate::link::{Linked, link};
use crate::parser::parse;
use crate::soft::{Picture, Program as Soft, Stage};
use crate::wgsl;

const MAX_BYTES: usize = 256 << 20;
const MAX_ACTS: usize = 20_000;
const MAX_UNITS: usize = 16;
const MAX_INPUTS: usize = 16;
const MAX_TEXTURE: u32 = 4096;
const MAX_EDGE: u32 = 4096;
const MAX_VERTICES: usize = 1 << 22;

const FLAT: u32 = 0xde1;
const CUBE: u32 = 0x8513;
const FIRST_FACE: u32 = 0x8515;
const FACES: usize = 6;
const FLOAT: u32 = 0x1406;
const ELEMENTS: u32 = 0x8893;
const INVALID_ENUM: u32 = 0x500;
const INVALID_VALUE: u32 = 0x501;
const INVALID_OPERATION: u32 = 0x502;
const OUT_OF_MEMORY: u32 = 0x505;

pub enum Data {
    Nothing,
    Bytes(Vec<u8>),
    Text(String),
    Reals(Vec<f32>),
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Nothing,
    Number(f64),
    Flag(bool),
    Text(String),
    List(Vec<f64>),
}

pub enum Shown {
    Acts(Vec<u8>),
    Picture(Picture),
}

#[derive(Default)]
struct Buffer {
    bytes: Vec<u8>,
    version: u32,
}

struct Texture {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    wraps: (u8, u8),
    smooth: (bool, bool),
    mips: Mips,
    is_cube: bool,
    is_sent: bool,
}

#[derive(Default)]
struct Shader {
    is_vertex: bool,
    source: String,
    log: String,
    is_ready: bool,
}

enum Place {
    Value(u32, Ty),
    Unit(usize, u32),
}

#[derive(Default)]
struct Program {
    shaders: Vec<u32>,
    bound: Vec<(String, u32)>,
    linked: Option<Linked>,
    soft: Option<Rc<Soft>>,
    code: Option<Code>,
    log: String,
    uniforms: Vec<u32>,
    units: Vec<u32>,
    places: Vec<Place>,
    serial: u32,
    is_sent: bool,
}

#[derive(Clone, Copy)]
struct Attribute {
    is_on: bool,
    buffer: u32,
    size: u32,
    kind: u32,
    is_normal: bool,
    stride: u32,
    offset: u32,
    fixed: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Raw(u32),
    Loose {
        buffer: u32,
        size: u32,
        kind: u32,
        is_normal: bool,
        stride: u32,
        offset: u32,
    },
    Fixed([u32; 4]),
    Order {
        buffer: Option<u32>,
        kind: u32,
        mode: u32,
        offset: u32,
        count: u32,
    },
}

pub struct Context {
    width: u32,
    height: u32,
    keeps: bool,
    is_opaque: bool,
    buffers: HashMap<u32, Buffer>,
    textures: HashMap<u32, Texture>,
    shaders: HashMap<u32, Shader>,
    programs: HashMap<u32, Program>,
    derived: HashMap<Key, (u32, u32)>,
    last: u32,
    bytes: usize,
    array: u32,
    elements: u32,
    unit: usize,
    units: [u32; MAX_UNITS],
    cube_units: [u32; MAX_UNITS],
    blanks: [bool; 2],
    attributes: [Attribute; MAX_INPUTS],
    current: u32,
    look: Look,
    scissor: Area,
    caps: HashMap<u32, bool>,
    depth_test: u8,
    culls_back: bool,
    culls_all: bool,
    front_is_ccw: bool,
    blend: Blend,
    clear_color: [f32; 4],
    clear_depth: f32,
    flips: bool,
    multiplies: bool,
    framebuffer: u32,
    error: u32,
    acts: Vec<Act>,
    is_begun: bool,
    stage: Stage,
}

fn test_of(name: u32) -> Option<u8> {
    name.checked_sub(0x200).filter(|t| *t < 8).map(|t| t as u8)
}

fn factor_of(name: u32) -> Option<u8> {
    Some(match name {
        0 | 1 => name as u8,
        0x300..=0x308 => (name - 0x300) as u8 + 2,
        0x8001..=0x8004 => (name - 0x8001) as u8 + 11,
        _ => return None,
    })
}

fn equation_of(name: u32) -> Option<u8> {
    match name {
        0x8006 => Some(0),
        0x800a => Some(1),
        0x800b => Some(2),
        _ => None,
    }
}

const fn width_of(kind: u32) -> Option<usize> {
    match kind {
        0x1400 | 0x1401 => Some(1),
        0x1402 | 0x1403 => Some(2),
        0x1404..=FLOAT => Some(4),
        _ => None,
    }
}

fn read(bytes: &[u8], at: usize, kind: u32, is_normal: bool) -> f32 {
    let part = |i: usize| bytes.get(at + i).copied().unwrap_or(0);
    let (value, most) = match kind {
        0x1400 => (f32::from(part(0) as i8), 127.0),
        0x1401 => (f32::from(part(0)), 255.0),
        0x1402 => (f32::from(i16::from_le_bytes([part(0), part(1)])), 32767.0),
        0x1403 => (f32::from(u16::from_le_bytes([part(0), part(1)])), 65535.0),
        FLOAT => return f32::from_le_bytes([part(0), part(1), part(2), part(3)]),
        _ => (
            u32::from_le_bytes([part(0), part(1), part(2), part(3)]) as f32,
            u32::MAX as f32,
        ),
    };
    if is_normal { (value / most).max(-1.0) } else { value }
}

fn whole(bytes: &[u8], at: usize, kind: u32) -> u32 {
    let part = |i: usize| u32::from(bytes.get(at + i).copied().unwrap_or(0));
    match kind {
        0x1401 => part(0),
        0x1403 => part(0) | part(1) << 8,
        _ => part(0) | part(1) << 8 | part(2) << 16 | part(3) << 24,
    }
}

fn expand(mode: u32, all: &[u32]) -> Vec<u32> {
    match mode {
        2 => {
            let mut out = expand(3, all);
            if let (Some(first), Some(last)) = (all.first(), all.last()) {
                out.extend([*last, *first]);
            }
            out
        }
        3 => all.windows(2).flatten().copied().collect(),
        5 => {
            let turned = |(i, w): (usize, &[u32])| {
                if i % 2 == 0 {
                    [w[0], w[1], w[2]]
                } else {
                    [w[1], w[0], w[2]]
                }
            };
            all.windows(3).enumerate().flat_map(turned).collect()
        }
        6 => {
            let rest = all.get(1..).unwrap_or(&[]);
            rest.windows(2).flat_map(|w| [all[0], w[0], w[1]]).collect()
        }
        _ => all.to_vec(),
    }
}

impl Context {
    pub fn new(width: u32, height: u32, keeps: bool, is_opaque: bool) -> Self {
        let mut own = Self {
            width: 0,
            height: 0,
            keeps,
            is_opaque,
            buffers: HashMap::new(),
            textures: HashMap::new(),
            shaders: HashMap::new(),
            programs: HashMap::new(),
            derived: HashMap::new(),
            last: 0,
            bytes: 0,
            array: 0,
            elements: 0,
            unit: 0,
            units: [0; MAX_UNITS],
            cube_units: [0; MAX_UNITS],
            blanks: [false; 2],
            attributes: [Attribute {
                is_on: false,
                buffer: 0,
                size: 4,
                kind: FLOAT,
                is_normal: false,
                stride: 0,
                offset: 0,
                fixed: [0.0, 0.0, 0.0, 1.0],
            }; MAX_INPUTS],
            current: 0,
            look: Look {
                view: Area {
                    x: 0,
                    y: 0,
                    width: width as i32,
                    height: height as i32,
                },
                depth_range: (0.0, 1.0),
                scissor: None,
                depth: None,
                writes_depth: true,
                blend: None,
                blend_color: [0.0; 4],
                culls: None,
                channels: 15,
            },
            scissor: Area {
                x: 0,
                y: 0,
                width: width as i32,
                height: height as i32,
            },
            caps: HashMap::new(),
            depth_test: 1,
            culls_back: true,
            culls_all: false,
            front_is_ccw: true,
            blend: Blend {
                color: (1, 0, 0),
                alpha: (1, 0, 0),
            },
            clear_color: [0.0; 4],
            clear_depth: 1.0,
            flips: false,
            multiplies: false,
            framebuffer: 0,
            error: 0,
            acts: Vec::new(),
            is_begun: false,
            stage: Stage::default(),
        };
        own.resize(width, height);
        own
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        (self.width, self.height) = (width.clamp(1, MAX_EDGE), height.clamp(1, MAX_EDGE));
        self.acts
            .retain(|a| !matches!(a, Act::Begin { .. } | Act::Clear { .. } | Act::Draw { .. }));
        self.is_begun = false;
        self.begin();
    }

    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn begin(&mut self) {
        if !std::mem::replace(&mut self.is_begun, true) {
            self.acts.push(Act::Begin {
                width: self.width,
                height: self.height,
                keeps: self.keeps,
                is_opaque: self.is_opaque,
            });
        }
    }

    pub fn forget_sent(&mut self) {
        self.derived.clear();
        self.textures.values_mut().for_each(|t| t.is_sent = false);
        self.programs.values_mut().for_each(|p| p.is_sent = false);
        self.blanks = [false; 2];
        self.stage = Stage::default();
        self.acts.clear();
        self.is_begun = false;
    }

    pub const fn is_changed(&self) -> bool {
        self.is_begun
    }

    pub fn show(&mut self, has_gpu: bool) -> Option<Shown> {
        if !std::mem::take(&mut self.is_begun) {
            return None;
        }
        let acts = std::mem::take(&mut self.acts);
        if has_gpu {
            return Some(Shown::Acts(encode(&acts)));
        }
        let program = |serial: u32| {
            let own = self.programs.values().find(|p| p.serial == serial);
            own.and_then(|p| p.soft.clone())
        };
        Some(Shown::Picture(self.stage.run(acts, program)))
    }

    fn fail(&mut self, error: u32) -> Answer {
        if self.error == 0 {
            self.error = error;
        }
        Answer::Nothing
    }

    const fn fresh(&mut self) -> u32 {
        self.last += 1;
        self.last
    }

    fn forget(&mut self, is_gone: impl Fn(&Key) -> bool) {
        let acts = &mut self.acts;
        self.derived.retain(|key, (id, _)| {
            let is_kept = !is_gone(key);
            if !is_kept {
                acts.push(Act::Forget { id: *id });
            }
            is_kept
        });
    }

    fn forget_buffer(&mut self, buffer: u32) {
        self.forget(|key| match key {
            Key::Raw(id) | Key::Loose { buffer: id, .. } => *id == buffer,
            Key::Order { buffer: id, .. } => *id == Some(buffer),
            Key::Fixed(_) => false,
        });
    }

    fn send(&mut self, key: Key, make: impl FnOnce(&Self) -> Vec<u32>) -> (u32, u32) {
        if let Some(known) = self.derived.get(&key) {
            return *known;
        }
        let words = make(self);
        let id = self.fresh();
        let known = (id, words.len() as u32);
        self.derived.insert(key, known);
        self.acts.push(Act::Buffer { id, words });
        known
    }

    fn stream(&mut self, location: u32) -> Option<Stream> {
        let own = self.attributes[location as usize];
        if !own.is_on {
            let words = own.fixed.map(f32::to_bits);
            let (buffer, _) = self.send(Key::Fixed(words), |_| words.to_vec());
            return Some(Stream {
                location,
                buffer,
                offset: 0,
                stride: 0,
                size: 4,
            });
        }
        let width = width_of(own.kind)? as u32;
        let stride = if own.stride == 0 { width * own.size } else { own.stride };
        self.buffers.get(&own.buffer)?;
        if own.kind == FLOAT && own.offset.is_multiple_of(4) && stride.is_multiple_of(4) {
            let (buffer, _) = self.send(Key::Raw(own.buffer), |all| {
                let bytes = &all.buffers[&own.buffer].bytes;
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect()
            });
            return Some(Stream {
                location,
                buffer,
                offset: own.offset,
                stride,
                size: own.size as u8,
            });
        }
        let key = Key::Loose {
            buffer: own.buffer,
            size: own.size,
            kind: own.kind,
            is_normal: own.is_normal,
            stride,
            offset: own.offset,
        };
        let (buffer, _) = self.send(key, |all| {
            let bytes = &all.buffers[&own.buffer].bytes;
            let mut out = Vec::new();
            let mut at = own.offset as usize;
            while at + (width * own.size) as usize <= bytes.len() {
                out.extend(
                    (0..own.size).map(|i| read(bytes, at + (i * width) as usize, own.kind, own.is_normal).to_bits()),
                );
                at += stride as usize;
            }
            out
        });
        Some(Stream {
            location,
            buffer,
            offset: 0,
            stride: own.size * 4,
            size: own.size as u8,
        })
    }

    fn send_texture(&mut self, id: u32, is_cube: bool) -> u32 {
        let known = self.textures.get_mut(&id);
        let Some(texture) = known.filter(|t| !t.pixels.is_empty() && t.is_cube == is_cube) else {
            return self.blank(is_cube);
        };
        let name = id | 1 << 31;
        if !std::mem::replace(&mut texture.is_sent, true) {
            self.acts.push(Act::Texture {
                id: name,
                width: texture.width,
                height: texture.height,
                pixels: texture.pixels.clone(),
                wraps: texture.wraps,
                smooth: texture.smooth,
                mips: texture.mips,
                is_cube,
            });
        }
        name
    }

    const fn bound(&self, is_cube: bool) -> u32 {
        if is_cube {
            self.cube_units[self.unit]
        } else {
            self.units[self.unit]
        }
    }

    fn blank(&mut self, is_cube: bool) -> u32 {
        const BLACK: u32 = 0xff00_0000;
        let name = 1 << 31 | u32::from(is_cube) << 30;
        if !std::mem::replace(&mut self.blanks[usize::from(is_cube)], true) {
            self.acts.push(Act::Texture {
                id: name,
                width: 1,
                height: 1,
                pixels: vec![BLACK; if is_cube { FACES } else { 1 }],
                wraps: (2, 2),
                smooth: (false, false),
                mips: Mips::Off,
                is_cube,
            });
        }
        name
    }

    fn cap(&self, name: u32) -> bool {
        self.caps.get(&name).copied().unwrap_or(false)
    }

    fn look(&self) -> Look {
        Look {
            scissor: self.cap(0xc11).then_some(self.scissor),
            depth: self.cap(0xb71).then_some(self.depth_test),
            blend: self.cap(0xbe2).then_some(self.blend),
            culls: self.cap(0xb44).then_some((self.front_is_ccw, self.culls_back)),
            ..self.look
        }
    }

    fn draw(&mut self, mode: u32, count: u32, kind: Option<u32>, offset: u32) -> Answer {
        if mode > 6 || count as usize > MAX_VERTICES {
            return self.fail(INVALID_ENUM);
        }
        let is_hidden = self.framebuffer != 0 || mode == 0 || self.cap(0xb44) && self.culls_all;
        if is_hidden || count == 0 || self.acts.len() > MAX_ACTS {
            return Answer::Nothing;
        }
        let inputs = self
            .programs
            .get(&self.current)
            .and_then(|p| p.linked.as_ref())
            .map(|l| {
                let each = l.inputs.iter();
                let each = each.flat_map(|i| i.location..i.location + crate::link::columns(&i.ty).0);
                each.collect::<Vec<u32>>()
            });
        let Some(inputs) = inputs else {
            return self.fail(INVALID_OPERATION);
        };
        self.begin();
        let elements = self.elements;
        let has_order = kind.is_some() || !matches!(mode, 1 | 4);
        let order = has_order.then(|| {
            let key = Key::Order {
                buffer: kind.map(|_| elements),
                kind: kind.unwrap_or(0),
                mode,
                offset,
                count,
            };
            self.send(key, |all| {
                let plain: Vec<u32> = match kind {
                    Some(kind) => {
                        let bytes = all.buffers.get(&elements).map_or(&[][..], |b| &b.bytes);
                        let width = width_of(kind).unwrap_or(2);
                        let fits = bytes.len().saturating_sub(offset as usize) / width;
                        let each = 0..(count as usize).min(fits);
                        each.map(|i| whole(bytes, offset as usize + i * width, kind)).collect()
                    }
                    None => (offset..offset.saturating_add(count)).collect(),
                };
                expand(mode, &plain)
            })
        });
        let mut streams = Vec::new();
        for location in inputs {
            let Some(stream) = self.stream(location) else {
                return self.fail(INVALID_OPERATION);
            };
            streams.push(stream);
        }
        let Some(program) = self.programs.get_mut(&self.current) else {
            return Answer::Nothing;
        };
        if !std::mem::replace(&mut program.is_sent, true)
            && let Some(code) = &program.code
        {
            self.acts.push(Act::Program {
                id: program.serial,
                code: code.clone(),
            });
        }
        let cubes = program.code.as_ref().map_or(0, |c| c.cubes);
        program.uniforms[1] = (self.height as f32).to_bits();
        let (serial, uniforms, units) = (program.serial, program.uniforms.clone(), program.units.clone());
        let bound: Vec<(u32, bool)> = units
            .iter()
            .enumerate()
            .map(|(i, unit)| {
                let is_cube = cubes >> i & 1 == 1;
                let units = if is_cube { &self.cube_units } else { &self.units };
                (units.get(*unit as usize).copied().unwrap_or(0), is_cube)
            })
            .collect();
        let textures = bound
            .into_iter()
            .map(|(id, is_cube)| self.send_texture(id, is_cube))
            .collect();
        let look = self.look();
        self.acts.push(Act::Draw {
            program: serial,
            streams,
            order: order.map(|o| o.0),
            first: if has_order { 0 } else { offset },
            count: order.map_or(count, |o| o.1),
            has_lines: mode < 4,
            uniforms,
            textures,
            look,
        });
        Answer::Nothing
    }

    fn link(&mut self, id: u32) {
        let Some(program) = self.programs.get(&id) else {
            return;
        };
        let mut sides: [Option<Module>; 2] = [None, None];
        for shader in program.shaders.iter().filter_map(|s| self.shaders.get(s)) {
            sides[usize::from(shader.is_vertex)] = parse(&shader.source, shader.is_vertex).ok();
        }
        let [fragment, vertex] = sides;
        let made = match (vertex, fragment) {
            (Some(vertex), Some(fragment)) => link(vertex, fragment, &program.bound),
            _ => Err("both shaders are needed".into()),
        };
        let made = made.and_then(|linked| {
            let code = Code {
                text: wgsl::write(&linked)?,
                slots: linked.slots,
                samplers: linked.sampler_count as u32,
                cubes: linked.cubes(),
            };
            Ok((Rc::new(Soft::new(&linked)?), code, linked))
        });
        let serial = self.fresh();
        let Some(program) = self.programs.get_mut(&id) else {
            return;
        };
        program.places.clear();
        (program.serial, program.is_sent) = (serial, false);
        match made {
            Ok((soft, code, linked)) => {
                program.log.clear();
                program.uniforms = vec![0; linked.slots as usize * 4];
                program.units = vec![0; linked.sampler_count];
                (program.soft, program.code, program.linked) = (Some(soft), Some(code), Some(linked));
            }
            Err(log) => {
                program.log = log;
                (program.soft, program.code, program.linked) = (None, None, None);
            }
        }
    }

    fn set_uniform(&mut self, place: usize, values: &[f32]) -> Answer {
        let Some(program) = self.programs.get_mut(&self.current) else {
            return self.fail(INVALID_OPERATION);
        };
        match program.places.get(place) {
            Some(Place::Unit(first, count)) => {
                let units = &mut program.units[*first..*first + *count as usize];
                units
                    .iter_mut()
                    .zip(values)
                    .for_each(|(unit, value)| *unit = *value as u32);
            }
            Some(Place::Value(slot, ty)) => {
                let (inner, count) = match ty {
                    Ty::Array(inner, count) => ((**inner).clone(), *count as usize),
                    ty => (ty.clone(), 1),
                };
                let (slots, width) = (inner.slots() as usize, inner.width());
                let row = width / slots.max(1);
                for (i, value) in values.iter().enumerate().take(width * count) {
                    let (item, part) = (i / width, i % width);
                    let at = (*slot as usize + item * slots + part / row) * 4 + part % row;
                    if let Some(word) = program.uniforms.get_mut(at) {
                        *word = value.to_bits();
                    }
                }
            }
            None => {}
        }
        Answer::Nothing
    }

    fn locate(&mut self, program: u32, name: &str) -> Answer {
        let Some(own) = self.programs.get_mut(&program) else {
            return Answer::Nothing;
        };
        let found = own.linked.as_ref().and_then(|linked| {
            if let Some((slot, ty)) = linked.find(name) {
                return Some(Place::Value(slot, ty));
            }
            let first = linked.find_sampler(name)?;
            let holder = linked.samplers.iter().rfind(|s| s.first <= first)?;
            Some(Place::Unit(first, holder.first as u32 + holder.count - first as u32))
        });
        match found {
            Some(place) => {
                own.places.push(place);
                Answer::Number(own.places.len() as f64 - 1.0)
            }
            None => Answer::Nothing,
        }
    }

    fn put_buffer(&mut self, target: u32, offset: Option<usize>, bytes: Vec<u8>) -> Answer {
        let id = if target == ELEMENTS { self.elements } else { self.array };
        let Some(buffer) = self.buffers.get_mut(&id) else {
            return self.fail(INVALID_OPERATION);
        };
        match offset {
            Some(offset) => {
                let Some(part) = buffer.bytes.get_mut(offset..offset + bytes.len()) else {
                    return self.fail(INVALID_VALUE);
                };
                part.copy_from_slice(&bytes);
            }
            None => {
                self.bytes = self.bytes - buffer.bytes.len() + bytes.len();
                buffer.bytes = bytes;
            }
        }
        buffer.version += 1;
        if self.bytes > MAX_BYTES {
            return self.fail(OUT_OF_MEMORY);
        }
        self.forget_buffer(id);
        Answer::Nothing
    }

    fn pixels(&self, format: u32, kind: u32, width: usize, height: usize, bytes: &[u8]) -> Vec<u32> {
        let parts = match format {
            0x1906 | 0x1909 => 1,
            0x190a => 2,
            0x1907 => 3,
            _ => 4,
        };
        let packed = matches!(kind, 0x8363 | 0x8033 | 0x8034);
        let line = width * if packed { 2 } else { parts };
        let line = line.next_multiple_of(4.min(line.max(1)));
        let line = if format == 0x1908 {
            line
        } else {
            line.next_multiple_of(4)
        };
        let mut out = Vec::with_capacity(width * height);
        for y in 0..height {
            let row = if self.flips { height - 1 - y } else { y };
            for x in 0..width {
                let at = row * line + x * if packed { 2 } else { parts };
                let b = |i: usize| bytes.get(at + i).copied().unwrap_or(0);
                let word = u32::from(b(0)) | u32::from(b(1)) << 8;
                let wide = |v: u32, bits: u32| ((v & ((1 << bits) - 1)) * 255 / ((1 << bits) - 1)) as u8;
                let mut color = match (kind, format) {
                    (0x8363, _) => [wide(word >> 11, 5), wide(word >> 5, 6), wide(word, 5), 255],
                    (0x8033, _) => [
                        wide(word >> 12, 4),
                        wide(word >> 8, 4),
                        wide(word >> 4, 4),
                        wide(word, 4),
                    ],
                    (0x8034, _) => [
                        wide(word >> 11, 5),
                        wide(word >> 6, 5),
                        wide(word >> 1, 5),
                        wide(word, 1),
                    ],
                    (_, 0x1906) => [0, 0, 0, b(0)],
                    (_, 0x1909) => [b(0), b(0), b(0), 255],
                    (_, 0x190a) => [b(0), b(0), b(0), b(1)],
                    (_, 0x1907) => [b(0), b(1), b(2), 255],
                    _ => [b(0), b(1), b(2), b(3)],
                };
                if self.multiplies {
                    let alpha = u16::from(color[3]);
                    color[..3]
                        .iter_mut()
                        .for_each(|c| *c = (u16::from(*c) * alpha / 255) as u8);
                }
                out.push(u32::from_le_bytes(color));
            }
        }
        out
    }

    fn put_texture(&mut self, n: &[u32], bytes: &[u8]) -> Answer {
        let [target, level, format, kind, width, height, is_part, x, y] = *n else {
            return self.fail(INVALID_VALUE);
        };
        let face = target.wrapping_sub(FIRST_FACE) as usize;
        let is_cube = face < FACES;
        if !is_cube && target != FLAT || level != 0 {
            return Answer::Nothing;
        }
        if width > MAX_TEXTURE || height > MAX_TEXTURE || is_cube && is_part == 0 && width != height {
            return self.fail(INVALID_VALUE);
        }
        let pixels = self.pixels(format, kind, width as usize, height as usize, bytes);
        let id = self.bound(is_cube);
        let known = self.textures.get_mut(&id).filter(|t| t.is_cube == is_cube);
        let Some(texture) = known else {
            return self.fail(INVALID_OPERATION);
        };
        texture.is_sent = false;
        let first = if is_cube { face } else { 0 };
        if is_part == 0 {
            if !is_cube || (texture.width, texture.height) != (width, height) {
                let faces = if is_cube { FACES } else { 1 };
                self.bytes = self.bytes + pixels.len() * faces * 4 - texture.pixels.len() * 4;
                (texture.width, texture.height) = (width, height);
                if !is_cube {
                    texture.pixels = pixels;
                    return self.checked();
                }
                texture.pixels = vec![0; pixels.len() * faces];
            }
            let size = pixels.len();
            texture.pixels[first * size..][..size].copy_from_slice(&pixels);
            return self.checked();
        }
        if x.saturating_add(width) > texture.width || y.saturating_add(height) > texture.height {
            return self.fail(INVALID_VALUE);
        }
        let start = first * texture.width as usize * texture.height as usize;
        for (row, line) in pixels.chunks(width.max(1) as usize).enumerate() {
            let at = start + (y as usize + row) * texture.width as usize + x as usize;
            texture.pixels[at..at + line.len()].copy_from_slice(line);
        }
        Answer::Nothing
    }

    fn checked(&mut self) -> Answer {
        if self.bytes > MAX_BYTES {
            return self.fail(OUT_OF_MEMORY);
        }
        Answer::Nothing
    }

    fn tune_texture(&mut self, is_cube: bool, name: u32, value: u32) -> Answer {
        let id = self.bound(is_cube);
        let Some(texture) = self.textures.get_mut(&id).filter(|_| id != 0) else {
            return Answer::Nothing;
        };
        let wrap = match value {
            0x2901 => 0,
            0x8370 => 1,
            _ => 2,
        };
        let is_smooth = matches!(value, 0x2601 | 0x2701 | 0x2703);
        match name {
            0x2800 => texture.smooth.0 = is_smooth,
            0x2801 => {
                texture.smooth.1 = is_smooth;
                texture.mips = match value {
                    0x2700 | 0x2701 => Mips::Near,
                    0x2702 | 0x2703 => Mips::Smooth,
                    _ => Mips::Off,
                };
            }
            0x2802 => texture.wraps.0 = wrap,
            0x2803 => texture.wraps.1 = wrap,
            _ => {}
        }
        texture.is_sent = false;
        Answer::Nothing
    }

    fn compile(&mut self, id: u32) {
        if let Some(shader) = self.shaders.get_mut(&id) {
            let made = parse(&shader.source, shader.is_vertex);
            shader.is_ready = made.is_ok();
            shader.log = made.err().unwrap_or_default();
        }
    }

    fn describe(&self, program: u32, index: usize, is_input: bool) -> Answer {
        let Some(linked) = self.programs.get(&program).and_then(|p| p.linked.as_ref()) else {
            return Answer::Nothing;
        };
        let kind = |ty: &Ty| match ty {
            Ty::Vector(n) => 0x8b4e + u32::from(*n),
            Ty::Ints(n) => 0x8b51 + u32::from(*n),
            Ty::Bools(n) => 0x8b55 + u32::from(*n),
            Ty::Matrix(n) => 0x8b58 + u32::from(*n),
            Ty::Int => 0x1404,
            Ty::Bool => 0x8b56,
            _ => FLOAT,
        };
        if is_input {
            let input = linked.inputs.get(index);
            return input.map_or(Answer::Nothing, |i| {
                Answer::Text(format!("{} 1 {}", i.name, kind(&i.ty)))
            });
        }
        let mut all = Vec::new();
        for uniform in &linked.uniforms {
            list(&uniform.name, &uniform.ty, &mut |name, ty, count| {
                all.push(format!("{name} {count} {}", kind(ty)));
            });
        }
        for sampler in &linked.samplers {
            let end = if sampler.count > 1 { "[0]" } else { "" };
            let kind = if sampler.is_cube { 0x8b60 } else { 0x8b5e };
            all.push(format!("{}{end} {} {kind}", sampler.name, sampler.count));
        }
        match all.get(index) {
            Some(text) => Answer::Text(text.clone()),
            None => Answer::Number(all.len() as f64),
        }
    }

    pub fn call(&mut self, op: &str, n: &[f64], data: Data) -> Answer {
        let at = |i: usize| n.get(i).map_or(0, |v| *v as i64 as u32);
        let real = |i: usize| n.get(i).map_or(0.0, |v| *v as f32);
        let four = || [real(0), real(1), real(2), real(3)];
        let area = || Area {
            x: at(0) as i32,
            y: at(1) as i32,
            width: (at(2) as i32).max(0),
            height: (at(3) as i32).max(0),
        };
        let id = at(0);
        match (op, data) {
            ("drawArrays", _) => return self.draw(id, at(2), None, at(1)),
            ("drawElements", _) => return self.draw(id, at(1), Some(at(2)), at(3)),
            ("uniform", Data::Reals(values)) => return self.set_uniform(id as usize, &values),
            ("clear", _) => {
                if self.framebuffer != 0 {
                    return Answer::Nothing;
                }
                self.begin();
                let clears_depth = id & 0x100 != 0 && self.look.writes_depth;
                self.acts.push(Act::Clear {
                    color: (id & 0x4000 != 0).then_some(self.clear_color),
                    depth: clears_depth.then_some(self.clear_depth),
                    area: self.cap(0xc11).then_some(self.scissor),
                    channels: self.look.channels,
                });
            }
            ("useProgram", _) => self.current = id,
            ("bindBuffer", _) if id == ELEMENTS => self.elements = at(1),
            ("bindBuffer", _) => self.array = at(1),
            ("bindTexture", _) if matches!(id, FLAT | CUBE) => {
                let is_cube = id == CUBE;
                if let Some(texture) = self.textures.get_mut(&at(1)).filter(|t| t.pixels.is_empty()) {
                    texture.is_cube = is_cube;
                }
                let units = if is_cube { &mut self.cube_units } else { &mut self.units };
                units[self.unit] = at(1);
            }
            ("bindFramebuffer", _) => self.framebuffer = at(1),
            ("activeTexture", _) => {
                self.unit = (id.wrapping_sub(0x84c0) as usize).min(MAX_UNITS - 1);
            }
            ("bufferData", Data::Bytes(bytes)) => return self.put_buffer(id, None, bytes),
            ("bufferSubData", Data::Bytes(bytes)) => return self.put_buffer(id, Some(at(1) as usize), bytes),
            ("texture", Data::Bytes(bytes)) => {
                let n: Vec<u32> = (0..n.len()).map(at).collect();
                return self.put_texture(&n, &bytes);
            }
            ("texParameteri", _) => return self.tune_texture(id == CUBE, at(1), at(2)),
            ("pixelStorei", _) => match id {
                0x9240 => self.flips = at(1) != 0,
                0x9241 => self.multiplies = at(1) != 0,
                _ => {}
            },
            ("vertexAttribPointer", _) => {
                let is_valid = width_of(at(2)).is_some() && (1..=4).contains(&at(1)) && at(4) <= 255;
                let buffer = self.array;
                match self.attributes.get_mut(id as usize).filter(|_| is_valid) {
                    Some(own) => {
                        (own.buffer, own.size, own.kind) = (buffer, at(1), at(2));
                        (own.is_normal, own.stride, own.offset) = (at(3) != 0, at(4), at(5));
                    }
                    None => return self.fail(INVALID_VALUE),
                }
            }
            ("enableVertexAttribArray" | "disableVertexAttribArray", _) => {
                if let Some(own) = self.attributes.get_mut(id as usize) {
                    own.is_on = op.starts_with("enable");
                }
            }
            ("vertexAttrib", _) => {
                if let Some(own) = self.attributes.get_mut(id as usize) {
                    own.fixed = [real(1), real(2), real(3), real(4)];
                }
            }
            ("enable" | "disable", _) => {
                self.caps.insert(id, op == "enable");
            }
            ("isEnabled", _) => return Answer::Flag(self.cap(id)),
            ("viewport", _) => self.look.view = area(),
            ("scissor", _) => self.scissor = area(),
            ("depthRange", _) => self.look.depth_range = (real(0).clamp(0.0, 1.0), real(1).clamp(0.0, 1.0)),
            ("clearColor", _) => self.clear_color = four(),
            ("blendColor", _) => self.look.blend_color = four(),
            ("clearDepth", _) => self.clear_depth = real(0).clamp(0.0, 1.0),
            ("depthMask", _) => self.look.writes_depth = id != 0,
            ("colorMask", _) => {
                self.look.channels = (0..4).fold(0, |all, i| all | u8::from(at(i) != 0) << i);
            }
            ("depthFunc", _) => match test_of(id) {
                Some(test) => self.depth_test = test,
                None => return self.fail(INVALID_ENUM),
            },
            ("cullFace", _) => (self.culls_back, self.culls_all) = (id != 0x404, id == 0x408),
            ("frontFace", _) => self.front_is_ccw = id != 0x900,
            ("blendFunc", _) => match (0..4).map(|i| factor_of(at(i))).collect::<Option<Vec<u8>>>() {
                Some(f) => {
                    (self.blend.color.0, self.blend.color.1) = (f[0], f[1]);
                    (self.blend.alpha.0, self.blend.alpha.1) = (f[2], f[3]);
                }
                None => return self.fail(INVALID_ENUM),
            },
            ("blendEquation", _) => match (equation_of(id), equation_of(at(1))) {
                (Some(color), Some(alpha)) => (self.blend.color.2, self.blend.alpha.2) = (color, alpha),
                _ => return self.fail(INVALID_ENUM),
            },
            ("createBuffer", _) => {
                let id = self.fresh();
                self.buffers.insert(id, Buffer::default());
                return Answer::Number(f64::from(id));
            }
            ("createTexture", _) => {
                let id = self.fresh();
                let texture = Texture {
                    width: 0,
                    height: 0,
                    pixels: Vec::new(),
                    wraps: (0, 0),
                    smooth: (true, false),
                    mips: Mips::Off,
                    is_cube: false,
                    is_sent: false,
                };
                self.textures.insert(id, texture);
                return Answer::Number(f64::from(id));
            }
            ("createShader", _) => {
                let made = self.fresh();
                let shader = Shader {
                    is_vertex: id == 0x8b31,
                    ..Shader::default()
                };
                self.shaders.insert(made, shader);
                return Answer::Number(f64::from(made));
            }
            ("createProgram", _) => {
                let id = self.fresh();
                self.programs.insert(id, Program::default());
                return Answer::Number(f64::from(id));
            }
            ("createOther", _) => return Answer::Number(f64::from(self.fresh())),
            ("deleteBuffer", _) => {
                if let Some(old) = self.buffers.remove(&id) {
                    self.bytes -= old.bytes.len();
                    self.forget_buffer(id);
                }
            }
            ("deleteTexture", _) => {
                if let Some(old) = self.textures.remove(&id).filter(|t| !t.pixels.is_empty()) {
                    self.bytes -= old.pixels.len() * 4;
                    self.acts.push(Act::Forget { id: id | 1 << 31 });
                }
            }
            ("deleteShader", _) => {
                let is_used = self.programs.values().any(|p| p.shaders.contains(&id));
                if !is_used {
                    self.shaders.remove(&id);
                }
            }
            ("deleteProgram", _) => {
                if let Some(old) = self.programs.remove(&id) {
                    self.acts.push(Act::Forget { id: old.serial });
                }
            }
            ("shaderSource", Data::Text(text)) => {
                if let Some(shader) = self.shaders.get_mut(&id) {
                    shader.source = text;
                }
            }
            ("compileShader", _) => self.compile(id),
            ("shaderStatus", _) => return Answer::Flag(self.shaders.get(&id).is_some_and(|s| s.is_ready)),
            ("shaderLog", _) => return Answer::Text(self.shaders.get(&id).map_or_else(String::new, |s| s.log.clone())),
            ("attachShader", _) => {
                if let Some(program) = self.programs.get_mut(&id) {
                    program.shaders.push(at(1));
                }
            }
            ("detachShader", _) => {
                if let Some(program) = self.programs.get_mut(&id) {
                    program.shaders.retain(|s| *s != at(1));
                }
            }
            ("bindAttribLocation", Data::Text(name)) => {
                if let Some(program) = self.programs.get_mut(&id) {
                    program.bound.push((name, at(1)));
                }
            }
            ("linkProgram", _) => self.link(id),
            ("programStatus", _) => return Answer::Flag(self.programs.get(&id).is_some_and(|p| p.linked.is_some())),
            ("programLog", _) => {
                return Answer::Text(self.programs.get(&id).map_or_else(String::new, |p| p.log.clone()));
            }
            ("inputs", _) => {
                let linked = self.programs.get(&id).and_then(|p| p.linked.as_ref());
                return Answer::Number(linked.map_or(0.0, |l| l.inputs.len() as f64));
            }
            ("input", _) => return self.describe(id, at(1) as usize, true),
            ("uniforms", _) => return self.describe(id, usize::MAX, false),
            ("uniformAt", _) => return self.describe(id, at(1) as usize, false),
            ("getAttribLocation", Data::Text(name)) => {
                let linked = self.programs.get(&id).and_then(|p| p.linked.as_ref());
                let found = linked.and_then(|l| l.inputs.iter().find(|i| i.name == name));
                return Answer::Number(found.map_or(-1.0, |i| f64::from(i.location)));
            }
            ("getUniformLocation", Data::Text(name)) => return self.locate(id, &name),
            ("getError", _) => return Answer::Number(f64::from(std::mem::take(&mut self.error))),
            ("view", _) => {
                let view = self.look.view;
                let all = [view.x, view.y, view.width, view.height];
                return Answer::List(all.iter().map(|v| f64::from(*v)).collect());
            }
            _ => {}
        }
        Answer::Nothing
    }
}

fn list(name: &str, ty: &Ty, out: &mut dyn FnMut(&str, &Ty, u32)) {
    match ty {
        Ty::Struct(made) => {
            for (field, inner) in &made.fields {
                list(&format!("{name}.{field}"), inner, out);
            }
        }
        Ty::Array(inner, count) if matches!(**inner, Ty::Struct(_)) => {
            (0..*count).for_each(|i| list(&format!("{name}[{i}]"), inner, out));
        }
        Ty::Array(inner, count) => out(&format!("{name}[0]"), inner, *count),
        ty => out(name, ty, 1),
    }
}
