use alloc::boxed::Box;
use alloc::vec::Vec;

use hxdraw::{Radii, Rect};

use crate::item::{Blend, Fill, Group, Item, Layer, MAX_BLUR, Matrix, Scene, Shade, TextRun, Tile, Veil};
use crate::paint::whole;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale(pub f32);

impl Scale {
    pub fn is_plain(self) -> bool {
        self.0 == 1.0
    }

    pub fn place(self, at: i32) -> i32 {
        whole(at as f32 * self.0)
    }

    pub fn length(self, length: u32) -> u32 {
        whole(length as f32 * self.0).max(0) as u32
    }

    fn line(self, width: u32) -> u32 {
        self.length(width).max(width.min(1))
    }

    pub fn rect(self, area: Rect) -> Rect {
        let span = |at: i32, length: u32| {
            let from = self.place(at);
            let end = whole((at as f32 + length as f32) * self.0);
            (from, ((end - from).max(0) as u32).max(length.min(1)))
        };
        let ((x, width), (y, height)) = (span(area.x, area.width), span(area.y, area.height));
        Rect::new(x, y, width, height)
    }

    fn radii(self, radii: Radii) -> Radii {
        Radii {
            top_left: self.length(radii.top_left),
            top_right: self.length(radii.top_right),
            bottom_right: self.length(radii.bottom_right),
            bottom_left: self.length(radii.bottom_left),
        }
    }

    fn blend(self, blend: &Blend) -> Blend {
        let by = self.0;
        let Tile { x, y, width, height } = blend.tile;
        Blend {
            shade: match blend.shade {
                Shade::Linear { x, y } => Shade::Linear { x, y },
                Shade::Radial { x, y, across, along } => Shade::Radial {
                    x: x * by,
                    y: y * by,
                    across: across * by,
                    along: along * by,
                },
                Shade::Conic { x, y, turn } => Shade::Conic {
                    x: x * by,
                    y: y * by,
                    turn,
                },
            },
            tile: Tile {
                x: x * by,
                y: y * by,
                width: width * by,
                height: height * by,
            },
            repeats: blend.repeats,
            stops: blend.stops.clone(),
        }
    }

    fn fill(self, fill: &Fill) -> Fill {
        match fill {
            Fill::Solid(color) => Fill::Solid(*color),
            Fill::Blend(blend) => Fill::Blend(self.blend(blend)),
        }
    }

    fn layer(self, layer: Layer) -> Layer {
        match layer {
            Layer::Fixed => Layer::Fixed,
            Layer::Sticky { top, from, least, most } => Layer::Sticky {
                top: self.place(top),
                from: self.place(from),
                least: self.place(least),
                most: self.place(most),
            },
            Layer::Scroller { id, area, content } => Layer::Scroller {
                id,
                area: self.rect(area),
                content: self.length(content),
            },
            Layer::Frame { id, area, content } => Layer::Frame {
                id,
                area: self.rect(area),
                content: self.length(content),
            },
        }
    }

    fn group(self, group: &Group) -> Group {
        let [a, b, c, d, x, y] = group.matrix.0;
        Group {
            area: self.rect(group.area),
            matrix: Matrix([a, b, c, d, x * self.0, y * self.0]),
            opacity: group.opacity,
            blur: self.length(group.blur).min(MAX_BLUR),
            veil: group.veil.as_ref().map(|veil| Veil {
                area: self.rect(veil.area),
                blend: self.blend(&veil.blend),
            }),
        }
    }

    fn item(self, item: &Item) -> Item {
        match item {
            Item::Box { area, corners, fill } => Item::Box {
                area: self.rect(*area),
                corners: self.radii(*corners),
                fill: self.fill(fill),
            },
            Item::Ring {
                area,
                corners,
                widths,
                colors,
            } => Item::Ring {
                area: self.rect(*area),
                corners: self.radii(*corners),
                widths: widths.map(|w| self.line(w)),
                colors: *colors,
            },
            Item::Shadow {
                area,
                corners,
                blur,
                color,
                hole,
                hole_corners,
            } => Item::Shadow {
                area: self.rect(*area),
                corners: self.radii(*corners),
                blur: self.length(*blur),
                color: *color,
                hole: self.rect(*hole),
                hole_corners: self.radii(*hole_corners),
            },
            Item::Inset {
                area,
                corners,
                blur,
                color,
                hole,
                hole_corners,
            } => Item::Inset {
                area: self.rect(*area),
                corners: self.radii(*corners),
                blur: self.length(*blur),
                color: *color,
                hole: self.rect(*hole),
                hole_corners: self.radii(*hole_corners),
            },
            Item::Text(run) => Item::Text(TextRun {
                x: run.x * self.0,
                baseline: run.baseline * self.0,
                width: run.width * self.0,
                size: run.size * self.0,
                spacing: run.spacing * self.0,
                style: run.style,
                color: run.color,
                text: run.text.clone(),
            }),
            Item::Picture { area, corners, image } => Item::Picture {
                area: self.rect(*area),
                corners: self.radii(*corners),
                image: *image,
            },
            Item::PushClip(area, corners) => Item::PushClip(self.rect(*area), self.radii(*corners)),
            Item::PushLayer(layer) => Item::PushLayer(self.layer(*layer)),
            Item::PushGroup(group) => Item::PushGroup(Box::new(self.group(group))),
            Item::Pop => Item::Pop,
        }
    }
}

impl Scene {
    pub fn scaled(&self, scale: Scale) -> Self {
        Self {
            width: scale.length(self.width),
            height: scale.length(self.height),
            background: self.background,
            items: self.items.iter().map(|item| scale.item(item)).collect::<Vec<_>>(),
        }
    }
}
