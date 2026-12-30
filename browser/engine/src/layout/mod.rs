mod block;
mod columns;
mod flex;
mod floats;
mod frame;
mod grid;
mod inline;
mod numbering;
mod past;
mod place;
mod reuse;
mod sizing;
mod table;
mod tree;

use hxweb_scene::FontStyle;

pub use frame::{Bounds, Frame, FrameId, Kind, Marker, Point, Replaced, Source};
pub use inline::{Line, MARKER_GAP, Part, PartKind, Pieces, marker_room};
pub use past::Past;
pub use reuse::{inherit, repaint_only};
pub use tree::{Styles, Tree, build};

use crate::atom::QuickMap;
use crate::css::{Size, Style};
use crate::dom::Document;
pub use crate::fonts::Fonts;
use block::Margin;
use floats::Floats;
use frame::{Asked, Laid};

const RELAYOUT_BUDGET: u32 = 400_000;

pub struct Layouter<'a> {
    pub frames: Vec<Frame>,
    pub fonts: &'a Fonts,
    pub document: &'a Document,
    pub viewport: (f32, f32),
    floats: Vec<Floats>,
    subgrids: QuickMap<FrameId, grid::Shared>,
    work: u32,
}

pub fn font_style(style: &Style) -> FontStyle {
    FontStyle {
        bold: style.font_weight >= 600,
        italic: style.italic,
        mono: style.mono,
        face: style.face,
    }
}

impl Frame {
    pub fn text(&self) -> &str {
        self.pieces.as_ref().map_or("", |p| &p.text)
    }

    pub fn atoms(&self) -> Vec<FrameId> {
        let list = self.pieces.iter().flat_map(|p| &p.list);
        list.filter_map(|p| match p {
            inline::Piece::Atomic(id) | inline::Piece::Out(id) => Some(*id),
            _ => None,
        })
        .collect()
    }
}

impl<'a> Layouter<'a> {
    pub fn new(frames: Vec<Frame>, fonts: &'a Fonts, document: &'a Document, viewport: (f32, f32)) -> Self {
        Self {
            frames,
            fonts,
            document,
            viewport,
            floats: Vec::new(),
            subgrids: QuickMap::default(),
            work: 0,
        }
    }

    pub fn frame(&self, id: FrameId) -> &Frame {
        &self.frames[id.0 as usize]
    }

    fn frame_mut(&mut self, id: FrameId) -> &mut Frame {
        &mut self.frames[id.0 as usize]
    }

    fn floats(&self) -> &Floats {
        const NONE: &Floats = &Floats::empty();
        self.floats.last().unwrap_or(NONE)
    }

    pub fn run(&mut self, root: FrameId) {
        let (width, height) = self.viewport;
        self.independent(root, width, Some(height), Some(height));
        let full = self.frame(root).content_height.max(height);
        self.frame_mut(root).height = full;
        self.place(root, Point::default(), root);
    }

    fn asked(&self, id: FrameId, width: f32, height: Option<f32>, basis: Option<f32>) -> Asked {
        Asked {
            width,
            height,
            basis,
            padding_basis: self.frame(id).padding_basis,
        }
    }

    fn independent(&mut self, id: FrameId, width: f32, height: Option<f32>, basis: Option<f32>) {
        let asked = self.asked(id, width, height, basis);
        if let Some(known) = self.frame(id).alone {
            let fits = match known.is_inherited {
                true => known.asked == asked,
                false => (known.asked.width, known.asked.height) == (width, height),
            };
            if fits {
                let frame = self.frame_mut(id);
                (frame.width, frame.height) = (width, known.height);
                frame.alone = Some(Laid {
                    is_inherited: false,
                    ..known
                });
                return;
            }
            if let Some(height) = height.filter(|_| !known.is_inherited && known.asked.width == width) {
                let frame = self.frame(id);
                let same = (known.height - height).abs() < 0.01;
                let simple = frame.is_container()
                    && !self.is_control(id)
                    && !frame.is_flex()
                    && !frame.is_grid()
                    && !self.has_relative_child(id);
                if same || simple || self.work > RELAYOUT_BUDGET {
                    self.frame_mut(id).height = height;
                    return;
                }
            }
        }
        self.work += 1;
        self.floats.push(Floats::default());
        self.inside(id, width, height, basis, (0.0, 0.0), false);
        self.floats.pop();
        let frame = self.frame_mut(id);
        frame.alone = Some(Laid {
            asked,
            height: frame.height,
            after: Margin::default(),
            is_inherited: false,
        });
        frame.flowed = None;
    }

    fn has_relative_child(&self, id: FrameId) -> bool {
        let relative = |s: Size| matches!(s, Size::Fixed(e) if e.is_relative());
        let frame = self.frame(id);
        frame.children.iter().any(|c| {
            let child = self.frame(*c);
            relative(child.style.height)
                || relative(child.style.max_height)
                || (child.anonymous && self.has_relative_child(*c))
        })
    }
}
