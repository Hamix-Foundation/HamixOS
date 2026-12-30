use hxweb_gl::{Answer, Context, Data, Shown};
use hxweb_js::{Call, Outcome, Value};
use hxweb_wire::{Order, Report};

use crate::dom::NodeId;
use crate::easel::{Easel, OPERATIONS, Pixels, Repeat, rgba};
use crate::fonts::Fonts;
use crate::png;
use crate::resources::{Artwork, Loaded};
use std::rc::Rc;

use crate::atom::QuickMap;
use crate::page::{Page, next_number};
use crate::pictures;
use crate::script::Machine;
use crate::script::natives::Method;
use crate::script::nodes::node_arg;
use crate::script::policy::to_base64;

const MAX_CONTEXTS: usize = 16;
const MAX_SURFACES: usize = 2048;
const MAX_SURFACE_PIXELS: usize = 64 << 20;
const MAX_EDGE: u32 = 8192;
const MAX_DECODED_PIXELS: usize = 16 << 20;
const MAX_WAITING: u32 = 2;
const NATURAL_WIDTH: u32 = 300;
const NATURAL_HEIGHT: u32 = 150;

enum Board {
    Gl(Box<Context>),
    Flat(Box<Easel>),
}

pub struct Surface {
    pub picture: u32,
    board: Board,
    uses_gpu: bool,
    keeps: bool,
    waiting: u32,
}

#[derive(Default)]
pub struct Surfaces {
    pub by_node: QuickMap<NodeId, Surface>,
    news: Vec<Report>,
    decoded: QuickMap<Rc<str>, Rc<Pixels>>,
    pub is_new: bool,
}

impl Surface {
    const fn is_crowded(&self) -> bool {
        self.waiting >= MAX_WAITING
    }

    fn flat(&mut self) -> Option<&mut Easel> {
        match &mut self.board {
            Board::Flat(easel) => Some(easel),
            Board::Gl(_) => None,
        }
    }

    fn pixel_count(&self) -> usize {
        match &self.board {
            Board::Flat(easel) => easel.pixel_count(),
            Board::Gl(_) => 0,
        }
    }

    fn farewell(&self) -> [Report; 2] {
        let film = self.picture;
        [Report::Film(Order::Close { film }), Report::Forget(film)]
    }
}

impl Surfaces {
    pub fn is_crowded(&self) -> bool {
        self.by_node.values().any(Surface::is_crowded)
    }

    pub fn painted(&mut self, film: u32) -> bool {
        let found = self.by_node.values_mut().find(|s| s.picture == film);
        found.map(|s| s.waiting = s.waiting.saturating_sub(1)).is_some()
    }

    pub fn forget_waiting(&mut self) {
        self.by_node.values_mut().for_each(|s| s.waiting = 0);
    }

    fn has_room(&self, width: u32, height: u32, instead_of: Option<NodeId>) -> bool {
        let others = self.by_node.iter().filter(|(node, _)| Some(**node) != instead_of);
        let used: usize = others.clone().map(|(_, s)| s.pixel_count()).sum();
        let wanted = width as usize * height as usize;
        width <= MAX_EDGE && height <= MAX_EDGE && others.count() < MAX_SURFACES && used + wanted <= MAX_SURFACE_PIXELS
    }

    pub fn close_all(&mut self) {
        self.news.extend(self.by_node.drain().flat_map(|(_, s)| s.farewell()));
    }
}

struct Source {
    pixels: Rc<Pixels>,
    is_tainted: bool,
}

fn number(answer: Option<f64>) -> Value {
    answer.map_or(Value::Null, Into::into)
}

impl Page {
    pub fn surface_size(&self, node: NodeId) -> (u32, u32) {
        let side = |name: &str, natural: u32| {
            let given = self.document.attribute(node, name);
            given.and_then(|v| v.trim().parse().ok()).unwrap_or(natural)
        };
        (side("width", NATURAL_WIDTH), side("height", NATURAL_HEIGHT))
    }

    pub fn open_surface(&mut self, node: NodeId, keeps: bool, is_opaque: bool) -> bool {
        let uses_gpu = self.home.paints.get();
        let (width, height) = self.surface_size(node);
        let surfaces = &mut self.resources.surfaces;
        let contexts = surfaces.by_node.values().filter(|s| matches!(s.board, Board::Gl(_)));
        if contexts.count() >= MAX_CONTEXTS {
            return false;
        }
        let surface = Surface {
            picture: next_number(),
            board: Board::Gl(Box::new(Context::new(width, height, keeps, is_opaque))),
            uses_gpu,
            keeps,
            waiting: 0,
        };
        if !uses_gpu {
            let film = surface.picture;
            let acts = Vec::new();
            surfaces.news.push(Report::Film(Order::Render { film, acts }));
        }
        surfaces.by_node.insert(node, surface);
        surfaces.is_new = true;
        true
    }

    pub fn resize_surface(&mut self, node: NodeId) {
        let (width, height) = self.surface_size(node);
        let surfaces = &mut self.resources.surfaces;
        let has_room = surfaces.has_room(width, height, Some(node));
        if let Some(surface) = surfaces.by_node.get_mut(&node) {
            match &mut surface.board {
                Board::Gl(context) => context.resize(width, height),
                Board::Flat(easel) => {
                    let (width, height) = if has_room { (width, height) } else { (0, 0) };
                    **easel = Easel::new(width, height, easel.is_opaque());
                }
            }
        }
    }

    fn open_easel(&mut self, node: NodeId, is_opaque: bool) -> bool {
        let (width, height) = self.surface_size(node);
        let surfaces = &mut self.resources.surfaces;
        if !surfaces.has_room(width, height, None) {
            return false;
        }
        let surface = Surface {
            picture: next_number(),
            board: Board::Flat(Box::new(Easel::new(width, height, is_opaque))),
            uses_gpu: false,
            keeps: true,
            waiting: 0,
        };
        if let Some(old) = surfaces.by_node.insert(node, surface) {
            surfaces.news.extend(old.farewell());
        }
        surfaces.is_new = true;
        true
    }

    fn easel(&mut self, node: NodeId) -> Option<&mut Easel> {
        self.resources.surfaces.by_node.get_mut(&node)?.flat()
    }

    fn image_pixels(&mut self, node: NodeId) -> Option<Source> {
        let url = self.image_url(node)?;
        self.want_image(&url, Some(node));
        let loaded = self.resources.get(&url)?;
        let is_tainted = !loaded.is_readable;
        if let Some(pixels) = self.resources.surfaces.decoded.get(&url) {
            return Some(Source {
                pixels: pixels.clone(),
                is_tainted,
            });
        }
        let pixels = Rc::new(self.decoded(loaded)?);
        let decoded = &mut self.resources.surfaces.decoded;
        let known: usize = decoded.values().map(|p| p.pixels.len()).sum();
        if known + pixels.pixels.len() > MAX_DECODED_PIXELS {
            decoded.clear();
        }
        decoded.insert(url, pixels.clone());
        Some(Source { pixels, is_tainted })
    }

    fn decoded(&self, loaded: &Loaded) -> Option<Pixels> {
        let bitmap = match &loaded.artwork {
            Artwork::Encoded(bytes) => hxweb_image::decode(bytes).ok()?,
            Artwork::Vector(document) => {
                let size = (loaded.width.ceil() as u32, loaded.height.ceil() as u32);
                pictures::drawn(document, size, &self.fonts)?
            }
        };
        Some(Pixels {
            width: bitmap.width,
            height: bitmap.height,
            pixels: bitmap.pixels,
        })
    }

    fn pixels_of(&mut self, node: NodeId) -> Option<Source> {
        match self.easel(node) {
            Some(easel) => Some(Source {
                pixels: Rc::new(easel.snapshot()),
                is_tainted: easel.is_tainted,
            }),
            None => self.image_pixels(node),
        }
    }

    fn draw_node(&mut self, node: NodeId, source: NodeId, from: [f32; 4], to: [f32; 4]) -> bool {
        if source != node
            && let Some((pixels, is_tainted)) = self.easel(source).map(|e| (e.lend(), e.is_tainted))
        {
            if let Some(easel) = self.easel(node) {
                easel.is_tainted |= is_tainted;
                easel.draw_picture(&pixels, from, to);
            }
            if let Some(easel) = self.easel(source) {
                easel.take_back(pixels);
            }
            return true;
        }
        let Some(found) = self.pixels_of(source) else {
            return false;
        };
        let natural = self.picture_of(source).unwrap_or((1.0, 1.0));
        if let Some(easel) = self.easel(node) {
            easel.is_tainted |= found.is_tainted;
            let real = (found.pixels.width as f32, found.pixels.height as f32);
            let ratio = if source == node {
                (1.0, 1.0)
            } else {
                (real.0 / natural.0.max(1.0), real.1 / natural.1.max(1.0))
            };
            let from = [
                from[0] * ratio.0,
                from[1] * ratio.1,
                from[2] * ratio.0,
                from[3] * ratio.1,
            ];
            easel.draw_picture(&found.pixels, from, to);
        }
        true
    }

    pub fn show_surfaces(&mut self) -> Vec<Report> {
        let has_gpu = self.home.paints.get();
        let surfaces = &mut self.resources.surfaces;
        let mut reports = std::mem::take(&mut surfaces.news);
        for (node, surface) in &mut surfaces.by_node {
            let context = match &mut surface.board {
                Board::Gl(context) => context,
                Board::Flat(easel) => {
                    let is_shown =
                        easel.is_changed && surface.waiting < MAX_WAITING && self.document.is_connected(*node);
                    if is_shown && let Some(picture) = easel.show() {
                        surface.waiting += 1;
                        reports.push(Report::Bitmap {
                            image: surface.picture,
                            width: picture.width,
                            height: picture.height,
                            opaque: easel.is_opaque(),
                            pixels: picture.pixels,
                        });
                    }
                    continue;
                }
            };
            if !context.is_changed() {
                if surface.uses_gpu != has_gpu && !(has_gpu && surface.keeps) {
                    surface.uses_gpu = has_gpu;
                    context.forget_sent();
                }
                continue;
            }
            if surface.waiting >= MAX_WAITING {
                continue;
            }
            let film = surface.picture;
            surface.waiting += u32::from(surface.uses_gpu);
            match context.show(surface.uses_gpu) {
                Some(Shown::Acts(acts)) => reports.push(Report::Film(Order::Render { film, acts })),
                Some(Shown::Picture(picture)) => reports.push(Report::Bitmap {
                    image: film,
                    width: picture.width,
                    height: picture.height,
                    opaque: picture.is_opaque,
                    pixels: picture.pixels,
                }),
                None => {}
            }
        }
        reports
    }
}

pub fn call(vm: &mut Machine, page: &mut Page, node: NodeId, call: &Call) -> Outcome {
    let op = vm.text_arg(page, call, 1)?.to_string();
    let given = vm.arg(call, 2);
    let data = match vm.bytes_of(&given) {
        Some(bytes) if op == "uniform" => {
            let reals = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
            Data::Reals(reals.collect())
        }
        Some(bytes) => Data::Bytes(bytes),
        None if given.is_nullish() => Data::Nothing,
        None => Data::Text(vm.to_text(page, &given)?.to_string()),
    };
    let mut numbers = Vec::with_capacity(call.count);
    for index in 3..call.count {
        numbers.push(vm.number_arg(page, call, index)?);
    }
    let surface = page.resources.surfaces.by_node.get_mut(&node);
    let Some(Board::Gl(context)) = surface.map(|s| &mut s.board) else {
        return Ok(Value::Null);
    };
    Ok(match context.call(&op, &numbers, data) {
        Answer::Nothing => number(None),
        Answer::Number(value) => number(Some(value)),
        Answer::Flag(value) => value.into(),
        Answer::Text(value) => value.into(),
        Answer::List(values) => vm.array(values.into_iter().map(Into::into).collect()).into(),
    })
}

fn reals<const N: usize>(vm: &mut Machine, page: &mut Page, call: &Call, from: usize) -> Outcome<[f32; N]> {
    let mut out = [0.0; N];
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = vm.number_arg(page, call, from + index)? as f32;
    }
    Ok(out)
}

fn draw(vm: &mut Machine, page: &mut Page, call: Call) -> Outcome {
    let node = node_arg(vm, &call, 0)?;
    let op = vm.integer_arg(page, &call, 1)? as usize;
    let mut numbers = Vec::with_capacity(call.count.saturating_sub(2));
    for index in 2..call.count {
        numbers.push(vm.number_arg(page, &call, index)? as f32);
    }
    if let (Some(easel), Some(op)) = (page.easel(node), OPERATIONS.get(op)) {
        easel.call(op, &numbers);
    }
    Ok(Value::Undefined)
}

fn tune(easel: &mut Easel, fonts: &Fonts, op: &str, text: &str) -> Value {
    let known = match op {
        "fillStyle" | "strokeStyle" => easel.set_ink(op == "strokeStyle", text),
        "font" => easel.set_font(text, fonts),
        "mode" => return easel.set_mode(text).into(),
        "fillGradient" | "strokeGradient" => {
            easel.set_gradient(op == "strokeGradient", text);
            None
        }
        "ends" => {
            easel.set_ends(text);
            None
        }
        "path" => {
            easel.add_path(text);
            None
        }
        _ => None,
    };
    known.map_or(Value::Null, Into::into)
}

pub const METHODS: &[Method] = &[
    ("boardOpen", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let is_opaque = vm.arg(&call, 1).truthy();
        Ok(page.open_easel(node, is_opaque).into())
    }),
    ("draw", 2, draw),
    ("drawTune", 3, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let (op, text) = (vm.text_arg(page, &call, 1)?, vm.text_arg(page, &call, 2)?);
        let Some(Board::Flat(easel)) = page.resources.surfaces.by_node.get_mut(&node).map(|s| &mut s.board) else {
            return Ok(Value::Null);
        };
        Ok(tune(easel, &page.fonts, &op.to_string(), &text.to_string()))
    }),
    ("drawShadow", 5, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let color = vm.text_arg(page, &call, 1)?;
        let numbers = reals::<3>(vm, page, &call, 2)?;
        if let Some(easel) = page.easel(node) {
            easel.set_shadow(&color.to_string(), &numbers);
        }
        Ok(Value::Undefined)
    }),
    ("drawText", 6, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let (text, is_stroke) = (vm.text_arg(page, &call, 1)?, vm.arg(&call, 2).truthy());
        let place = reals::<3>(vm, page, &call, 3)?;
        if let Some(Board::Flat(easel)) = page.resources.surfaces.by_node.get_mut(&node).map(|s| &mut s.board) {
            easel.write(&text.to_string(), is_stroke, place, &page.fonts);
        }
        Ok(Value::Undefined)
    }),
    ("measureText", 2, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let text = vm.text_arg(page, &call, 1)?;
        let sizes = match page.resources.surfaces.by_node.get(&node).map(|s| &s.board) {
            Some(Board::Flat(easel)) => easel.measure(&text.to_string(), &page.fonts),
            _ => [0.0; 3],
        };
        Ok(vm.array(sizes.iter().map(|n| f64::from(*n).into()).collect()).into())
    }),
    ("drawHits", 5, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let [x, y] = reals::<2>(vm, page, &call, 1)?;
        let (is_even_odd, is_stroke) = (vm.arg(&call, 3).truthy(), vm.arg(&call, 4).truthy());
        let easel = page.easel(node);
        Ok(easel.is_some_and(|e| e.hits(x, y, is_even_odd, is_stroke)).into())
    }),
    ("drawPicture", 10, |vm, page, call| {
        let (node, source) = (node_arg(vm, &call, 0)?, node_arg(vm, &call, 1)?);
        let (from, to) = (reals::<4>(vm, page, &call, 2)?, reals::<4>(vm, page, &call, 6)?);
        Ok(page.draw_node(node, source, from, to).into())
    }),
    ("drawPattern", 4, |vm, page, call| {
        let (node, source) = (node_arg(vm, &call, 0)?, node_arg(vm, &call, 1)?);
        let is_stroke = vm.arg(&call, 2).truthy();
        let repeat = match vm.text_arg(page, &call, 3)?.to_string().as_str() {
            "repeat-x" => Repeat::Across,
            "repeat-y" => Repeat::Down,
            "no-repeat" => Repeat::Once,
            _ => Repeat::Both,
        };
        if let Some(found) = page.pixels_of(source)
            && let Some(easel) = page.easel(node)
        {
            easel.is_tainted |= found.is_tainted;
            easel.set_pattern(is_stroke, found.pixels, repeat);
        }
        Ok(Value::Undefined)
    }),
    ("drawRead", 5, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let [x, y, width, height] = reals::<4>(vm, page, &call, 1)?;
        let (width, height) = (width as u32, height as u32);
        let is_huge = width as usize * height as usize > MAX_DECODED_PIXELS;
        let Some(easel) = page.easel(node).filter(|e| !e.is_tainted && !is_huge) else {
            return Ok(Value::Null);
        };
        let bytes = easel.read(x as i32, y as i32, width, height);
        Ok(vm.typed_bytes(bytes).into())
    }),
    ("drawPut", 9, |vm, page, call| {
        let (node, data) = (node_arg(vm, &call, 0)?, vm.arg(&call, 1));
        let bytes = vm.bytes_of(&data).unwrap_or_default();
        let [width, x, y, left, top, across, down] = reals::<7>(vm, page, &call, 2)?;
        let part = hxdraw::Rect::new(left as i32, top as i32, across as u32, down as u32);
        if let Some(easel) = page.easel(node) {
            easel.put(&bytes, width as u32, (x as i32, y as i32), part);
        }
        Ok(Value::Undefined)
    }),
    ("drawFile", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let Some(easel) = page.easel(node).filter(|e| !e.is_tainted) else {
            return Ok(Value::Null);
        };
        let (width, height) = easel.size();
        let bytes = png::encode(width, height, &easel.read(0, 0, width, height));
        Ok(vm.typed_bytes(bytes).into())
    }),
    ("toBase64", 1, |vm, _, call| {
        let data = vm.arg(&call, 0);
        Ok(to_base64(&vm.bytes_of(&data).unwrap_or_default()).into())
    }),
    ("pixelsOf", 1, |vm, page, call| {
        let node = node_arg(vm, &call, 0)?;
        let Some(found) = page.pixels_of(node) else {
            return Ok(Value::Null);
        };
        if found.is_tainted {
            return Ok(false.into());
        }
        let Pixels { width, height, pixels } = &*found.pixels;
        let bytes = rgba(*width, *height, |x, y| {
            pixels[y as usize * *width as usize + x as usize]
        });
        let list = vec![
            f64::from(*width).into(),
            f64::from(*height).into(),
            vm.typed_bytes(bytes).into(),
        ];
        Ok(vm.array(list).into())
    }),
];
