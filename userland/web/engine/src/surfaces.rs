use std::collections::HashMap;

use hxgl::{Answer, Context, Data, Shown};
use hxjs::{Call, Outcome, Value};
use hxweb_wire::{Order, Report};

use crate::dom::NodeId;
use crate::page::{Page, next_number};
use crate::script::Machine;

const MAX_SURFACES: usize = 16;
const NATURAL_WIDTH: u32 = 300;
const NATURAL_HEIGHT: u32 = 150;

pub struct Surface {
    pub picture: u32,
    context: Context,
    uses_gpu: bool,
    keeps: bool,
}

#[derive(Default)]
pub struct Surfaces {
    pub by_node: HashMap<NodeId, Surface>,
    news: Vec<Report>,
    pub is_new: bool,
}

impl Surface {
    fn farewell(&self) -> [Report; 2] {
        let film = self.picture;
        [Report::Film(Order::Close { film }), Report::Forget(film)]
    }
}

impl Surfaces {
    pub fn close_all(&mut self) {
        self.news.extend(self.by_node.drain().flat_map(|(_, s)| s.farewell()));
    }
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
        if surfaces.by_node.len() >= MAX_SURFACES {
            return false;
        }
        let surface = Surface {
            picture: next_number(),
            context: Context::new(width, height, keeps, is_opaque),
            uses_gpu,
            keeps,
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
        if let Some(surface) = self.resources.surfaces.by_node.get_mut(&node) {
            surface.context.resize(width, height);
        }
    }

    pub fn show_surfaces(&mut self) -> Vec<Report> {
        let has_gpu = self.home.paints.get();
        let surfaces = &mut self.resources.surfaces;
        let mut reports = std::mem::take(&mut surfaces.news);
        for surface in surfaces.by_node.values_mut() {
            if !surface.context.is_changed() {
                if surface.uses_gpu != has_gpu && !(has_gpu && surface.keeps) {
                    surface.uses_gpu = has_gpu;
                    surface.context.forget_sent();
                }
                continue;
            }
            let film = surface.picture;
            match surface.context.show(surface.uses_gpu) {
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
    let Some(surface) = page.resources.surfaces.by_node.get_mut(&node) else {
        return Ok(Value::Null);
    };
    Ok(match surface.context.call(&op, &numbers, data) {
        Answer::Nothing => number(None),
        Answer::Number(value) => number(Some(value)),
        Answer::Flag(value) => value.into(),
        Answer::Text(value) => value.into(),
        Answer::List(values) => vm.array(values.into_iter().map(Into::into).collect()).into(),
    })
}
