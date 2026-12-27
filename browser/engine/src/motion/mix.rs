use std::rc::Rc;

use crate::css::{
    BackgroundSize, Extent, Gradient, GradientForm, Image, Ink, LineHeight, Operation, Property, Rgba, Shadow, Size,
    Style, Visibility,
};

pub trait Mix: Sized {
    fn mix(&self, other: &Self, t: f32) -> Option<Self>;
}

impl Mix for f32 {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        Some(self + (other - self) * t)
    }
}

impl Mix for Extent {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        Some(Self {
            px: self.px + (other.px - self.px) * t,
            percent: self.percent + (other.percent - self.percent) * t,
        })
    }
}

impl<A: Mix, B: Mix> Mix for (A, B) {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        Some((self.0.mix(&other.0, t)?, self.1.mix(&other.1, t)?))
    }
}

impl Mix for Size {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Fixed(a), Self::Fixed(b)) => a.mix(b, t).map(Self::Fixed),
            _ => None,
        }
    }
}

impl Mix for Rgba {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        let (a, b) = (self.parts().map(f32::from), other.parts().map(f32::from));
        let alpha = a[3] + (b[3] - a[3]) * t;
        if alpha <= 0.0 {
            return Some(Self::CLEAR);
        }
        let part = |i: usize| {
            let (from, to) = (a[i] * a[3], b[i] * b[3]);
            ((from + (to - from) * t) / alpha).round().clamp(0.0, 255.0) as u8
        };
        Some(Self::new(
            part(0),
            part(1),
            part(2),
            alpha.round().clamp(0.0, 255.0) as u8,
        ))
    }
}

impl<T: Mix> Mix for Option<T> {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Some(a), Some(b)) => a.mix(b, t).map(Some),
            _ => None,
        }
    }
}

impl<T: Mix> Mix for Vec<T> {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        let pairs = self.iter().zip(other);
        (self.len() == other.len()).then(|| pairs.map(|(a, b)| a.mix(b, t)).collect())?
    }
}

impl Mix for LineHeight {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Px(a), Self::Px(b)) => a.mix(b, t).map(Self::Px),
            (Self::Factor(a), Self::Factor(b)) => a.mix(b, t).map(Self::Factor),
            _ => None,
        }
    }
}

impl Mix for Visibility {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        Some(match (self, other) {
            (Self::Visible, _) if t < 1.0 => Self::Visible,
            (_, Self::Visible) if t > 0.0 => Self::Visible,
            _ if t < 1.0 => *self,
            _ => *other,
        })
    }
}

impl Mix for BackgroundSize {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Fixed(a, b), Self::Fixed(c, d)) => Some(Self::Fixed(
                a.mix(c, t).or((a == c).then_some(*a))?,
                b.mix(d, t).or((b == d).then_some(*b))?,
            )),
            _ => None,
        }
    }
}

impl Mix for GradientForm {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Linear(a), Self::Linear(b)) => a.mix(b, t).map(Self::Linear),
            _ => (self == other).then_some(*self),
        }
    }
}

impl Mix for Image {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Gradient(a), Self::Gradient(b)) if a.repeats == b.repeats && a.stops.len() == b.stops.len() => {
                let stops = a.stops.iter().zip(&b.stops).map(|((x, c), (y, d))| {
                    Some((
                        x.mix(y, t).or((x == y).then_some(*x))?,
                        c.mix(d, t).or((c == d).then_some(*c))?,
                    ))
                });
                Some(Self::Gradient(Gradient {
                    form: a.form.mix(&b.form, t)?,
                    repeats: a.repeats,
                    stops: stops.collect::<Option<_>>()?,
                }))
            }
            _ => (self == other).then(|| self.clone()),
        }
    }
}

impl Mix for Ink {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        match (self, other) {
            (Self::Solid(a), Self::Solid(b)) => a.mix(b, t).map(Self::Solid),
            _ => None,
        }
    }
}

impl Mix for Rc<[Shadow]> {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        let count = self.len().max(other.len());
        let faint = |like: &Shadow| Shadow {
            x: 0.0,
            y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Some(Rgba::CLEAR),
            inset: like.inset,
        };
        let shadows = (0..count).map(|i| {
            let (a, b) = match (self.get(i), other.get(i)) {
                (Some(a), Some(b)) => (*a, *b),
                (Some(a), None) => (*a, faint(a)),
                (None, Some(b)) => (faint(b), *b),
                (None, None) => return None,
            };
            (a.inset == b.inset).then_some(())?;
            Some(Shadow {
                x: a.x.mix(&b.x, t)?,
                y: a.y.mix(&b.y, t)?,
                blur: a.blur.mix(&b.blur, t)?,
                spread: a.spread.mix(&b.spread, t)?,
                color: a.color.mix(&b.color, t).or((a.color == b.color).then_some(a.color))?,
                inset: a.inset,
            })
        });
        shadows.collect()
    }
}

fn still(operation: &Operation) -> Operation {
    match operation {
        Operation::Shift(..) => Operation::Shift(Extent::ZERO, Extent::ZERO),
        Operation::Scale(..) => Operation::Scale(1.0, 1.0),
        Operation::Turn(_) => Operation::Turn(0.0),
        Operation::Flip(..) => Operation::Flip(0.0, 0.0),
        Operation::Skew(..) => Operation::Skew(0.0, 0.0),
        Operation::Matrix(_) => Operation::Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    }
}

impl Mix for Operation {
    fn mix(&self, other: &Self, t: f32) -> Option<Self> {
        Some(match (self, other) {
            (Self::Shift(a, b), Self::Shift(c, d)) => Self::Shift(a.mix(c, t)?, b.mix(d, t)?),
            (Self::Scale(a, b), Self::Scale(c, d)) => Self::Scale(a.mix(c, t)?, b.mix(d, t)?),
            (Self::Turn(a), Self::Turn(b)) => Self::Turn(a.mix(b, t)?),
            (Self::Flip(a, b), Self::Flip(c, d)) => Self::Flip(a.mix(c, t)?, b.mix(d, t)?),
            (Self::Skew(a, b), Self::Skew(c, d)) => Self::Skew(a.mix(c, t)?, b.mix(d, t)?),
            (Self::Matrix(a), Self::Matrix(b)) => Self::Matrix(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)),
            _ => return None,
        })
    }
}

fn mix_operations(a: &[Operation], b: &[Operation], t: f32) -> Option<Vec<Operation>> {
    let pairs = (0..a.len().max(b.len())).map(|i| match (a.get(i), b.get(i)) {
        (Some(a), Some(b)) => a.mix(b, t),
        (Some(a), None) => a.mix(&still(a), t),
        (None, Some(b)) => still(b).mix(b, t),
        (None, None) => None,
    });
    pairs.collect()
}

pub const MOVABLE: [Property; 71] = [
    Property::Color,
    Property::BackgroundColor,
    Property::Opacity,
    Property::Width,
    Property::Height,
    Property::MinWidth,
    Property::MinHeight,
    Property::MaxWidth,
    Property::MaxHeight,
    Property::Top,
    Property::Right,
    Property::Bottom,
    Property::Left,
    Property::MarginTop,
    Property::MarginRight,
    Property::MarginBottom,
    Property::MarginLeft,
    Property::PaddingTop,
    Property::PaddingRight,
    Property::PaddingBottom,
    Property::PaddingLeft,
    Property::BorderTopWidth,
    Property::BorderRightWidth,
    Property::BorderBottomWidth,
    Property::BorderLeftWidth,
    Property::BorderTopColor,
    Property::BorderRightColor,
    Property::BorderBottomColor,
    Property::BorderLeftColor,
    Property::BorderTopLeftRadius,
    Property::BorderTopRightRadius,
    Property::BorderBottomRightRadius,
    Property::BorderBottomLeftRadius,
    Property::FontSize,
    Property::LineHeight,
    Property::LetterSpacing,
    Property::FlexGrow,
    Property::FlexShrink,
    Property::FlexBasis,
    Property::BoxShadow,
    Property::TextShadow,
    Property::Filter,
    Property::TextDecorationColor,
    Property::TextDecorationThickness,
    Property::TextUnderlineOffset,
    Property::Visibility,
    Property::ObjectPosition,
    Property::OutlineWidth,
    Property::OutlineColor,
    Property::OutlineOffset,
    Property::BackgroundPositionX,
    Property::BackgroundPositionY,
    Property::BackgroundSize,
    Property::BackgroundImage,
    Property::MaskPositionX,
    Property::MaskPositionY,
    Property::MaskSize,
    Property::Transform,
    Property::Translate,
    Property::Rotate,
    Property::Scale,
    Property::TransformOrigin,
    Property::Fill,
    Property::Stroke,
    Property::StrokeWidth,
    Property::FillOpacity,
    Property::StrokeOpacity,
    Property::StrokeDasharray,
    Property::StrokeDashoffset,
    Property::StopColor,
    Property::StopOpacity,
];

pub fn is_same(property: Property, a: &Style, b: &Style) -> bool {
    match property {
        Property::Color => a.color == b.color,
        Property::BackgroundColor => a.background_color == b.background_color,
        Property::Opacity => a.opacity == b.opacity,
        Property::Width => a.width == b.width,
        Property::Height => a.height == b.height,
        Property::MinWidth => a.min_width == b.min_width,
        Property::MinHeight => a.min_height == b.min_height,
        Property::MaxWidth => a.max_width == b.max_width,
        Property::MaxHeight => a.max_height == b.max_height,
        Property::Top => a.top == b.top,
        Property::Right => a.right == b.right,
        Property::Bottom => a.bottom == b.bottom,
        Property::Left => a.left == b.left,
        Property::MarginTop => a.margin_top == b.margin_top,
        Property::MarginRight => a.margin_right == b.margin_right,
        Property::MarginBottom => a.margin_bottom == b.margin_bottom,
        Property::MarginLeft => a.margin_left == b.margin_left,
        Property::PaddingTop => a.padding_top == b.padding_top,
        Property::PaddingRight => a.padding_right == b.padding_right,
        Property::PaddingBottom => a.padding_bottom == b.padding_bottom,
        Property::PaddingLeft => a.padding_left == b.padding_left,
        Property::BorderTopWidth => a.border_top_width == b.border_top_width,
        Property::BorderRightWidth => a.border_right_width == b.border_right_width,
        Property::BorderBottomWidth => a.border_bottom_width == b.border_bottom_width,
        Property::BorderLeftWidth => a.border_left_width == b.border_left_width,
        Property::BorderTopColor => a.border_top_color == b.border_top_color,
        Property::BorderRightColor => a.border_right_color == b.border_right_color,
        Property::BorderBottomColor => a.border_bottom_color == b.border_bottom_color,
        Property::BorderLeftColor => a.border_left_color == b.border_left_color,
        Property::BorderTopLeftRadius => a.radius_top_left == b.radius_top_left,
        Property::BorderTopRightRadius => a.radius_top_right == b.radius_top_right,
        Property::BorderBottomRightRadius => a.radius_bottom_right == b.radius_bottom_right,
        Property::BorderBottomLeftRadius => a.radius_bottom_left == b.radius_bottom_left,
        Property::FontSize => a.font_size == b.font_size,
        Property::LineHeight => a.line_height == b.line_height,
        Property::LetterSpacing => a.letter_spacing == b.letter_spacing,
        Property::FlexGrow => a.flex_grow == b.flex_grow,
        Property::FlexShrink => a.flex_shrink == b.flex_shrink,
        Property::FlexBasis => a.flex_basis == b.flex_basis,
        Property::BoxShadow => a.shadow == b.shadow,
        Property::TextShadow => a.text_shadow == b.text_shadow,
        Property::Filter => a.blur == b.blur,
        Property::TextDecorationColor => a.decoration_color == b.decoration_color,
        Property::TextDecorationThickness => a.decoration_thickness == b.decoration_thickness,
        Property::TextUnderlineOffset => a.underline_offset == b.underline_offset,
        Property::Visibility => a.visibility == b.visibility,
        Property::ObjectPosition => a.object_place == b.object_place,
        Property::OutlineWidth => a.outline.width == b.outline.width,
        Property::OutlineColor => a.outline.color == b.outline.color,
        Property::OutlineOffset => a.outline.offset == b.outline.offset,
        Property::BackgroundPositionX => Rc::ptr_eq(&a.background, &b.background) || a.background.x == b.background.x,
        Property::BackgroundPositionY => Rc::ptr_eq(&a.background, &b.background) || a.background.y == b.background.y,
        Property::BackgroundSize => Rc::ptr_eq(&a.background, &b.background) || a.background.size == b.background.size,
        Property::BackgroundImage => {
            Rc::ptr_eq(&a.background, &b.background) || a.background.images == b.background.images
        }
        Property::MaskPositionX => Rc::ptr_eq(&a.mask, &b.mask) || a.mask.x == b.mask.x,
        Property::MaskPositionY => Rc::ptr_eq(&a.mask, &b.mask) || a.mask.y == b.mask.y,
        Property::MaskSize => Rc::ptr_eq(&a.mask, &b.mask) || a.mask.size == b.mask.size,
        Property::Transform => {
            Rc::ptr_eq(&a.transform, &b.transform) || a.transform.operations == b.transform.operations
        }
        Property::Translate => Rc::ptr_eq(&a.transform, &b.transform) || a.transform.shift == b.transform.shift,
        Property::Rotate => Rc::ptr_eq(&a.transform, &b.transform) || a.transform.turn == b.transform.turn,
        Property::Scale => Rc::ptr_eq(&a.transform, &b.transform) || a.transform.scale == b.transform.scale,
        Property::TransformOrigin => Rc::ptr_eq(&a.transform, &b.transform) || a.transform.origin == b.transform.origin,
        Property::Fill => Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.fill == b.drawing.fill,
        Property::Stroke => Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.stroke == b.drawing.stroke,
        Property::StrokeWidth => Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.width == b.drawing.width,
        Property::FillOpacity => Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.fill_opacity == b.drawing.fill_opacity,
        Property::StrokeOpacity => {
            Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.stroke_opacity == b.drawing.stroke_opacity
        }
        Property::StrokeDasharray => Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.dashes == b.drawing.dashes,
        Property::StrokeDashoffset => {
            Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.dash_offset == b.drawing.dash_offset
        }
        Property::StopColor => Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.stop == b.drawing.stop,
        Property::StopOpacity => Rc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.stop_opacity == b.drawing.stop_opacity,
        _ => true,
    }
}

pub fn mix(property: Property, a: &Style, b: &Style, t: f32, out: &mut Style) -> bool {
    let done = match property {
        Property::Color => a.color.mix(&b.color, t).map(|v| out.color = v),
        Property::BackgroundColor => a
            .background_color
            .mix(&b.background_color, t)
            .map(|v| out.background_color = v),
        Property::Opacity => a.opacity.mix(&b.opacity, t).map(|v| out.opacity = v),
        Property::Width => a.width.mix(&b.width, t).map(|v| out.width = v),
        Property::Height => a.height.mix(&b.height, t).map(|v| out.height = v),
        Property::MinWidth => a.min_width.mix(&b.min_width, t).map(|v| out.min_width = v),
        Property::MinHeight => a.min_height.mix(&b.min_height, t).map(|v| out.min_height = v),
        Property::MaxWidth => a.max_width.mix(&b.max_width, t).map(|v| out.max_width = v),
        Property::MaxHeight => a.max_height.mix(&b.max_height, t).map(|v| out.max_height = v),
        Property::Top => a.top.mix(&b.top, t).map(|v| out.top = v),
        Property::Right => a.right.mix(&b.right, t).map(|v| out.right = v),
        Property::Bottom => a.bottom.mix(&b.bottom, t).map(|v| out.bottom = v),
        Property::Left => a.left.mix(&b.left, t).map(|v| out.left = v),
        Property::MarginTop => a.margin_top.mix(&b.margin_top, t).map(|v| out.margin_top = v),
        Property::MarginRight => a.margin_right.mix(&b.margin_right, t).map(|v| out.margin_right = v),
        Property::MarginBottom => a.margin_bottom.mix(&b.margin_bottom, t).map(|v| out.margin_bottom = v),
        Property::MarginLeft => a.margin_left.mix(&b.margin_left, t).map(|v| out.margin_left = v),
        Property::PaddingTop => a.padding_top.mix(&b.padding_top, t).map(|v| out.padding_top = v),
        Property::PaddingRight => a.padding_right.mix(&b.padding_right, t).map(|v| out.padding_right = v),
        Property::PaddingBottom => a
            .padding_bottom
            .mix(&b.padding_bottom, t)
            .map(|v| out.padding_bottom = v),
        Property::PaddingLeft => a.padding_left.mix(&b.padding_left, t).map(|v| out.padding_left = v),
        Property::BorderTopWidth => a
            .border_top_width
            .mix(&b.border_top_width, t)
            .map(|v| out.border_top_width = v),
        Property::BorderRightWidth => a
            .border_right_width
            .mix(&b.border_right_width, t)
            .map(|v| out.border_right_width = v),
        Property::BorderBottomWidth => a
            .border_bottom_width
            .mix(&b.border_bottom_width, t)
            .map(|v| out.border_bottom_width = v),
        Property::BorderLeftWidth => a
            .border_left_width
            .mix(&b.border_left_width, t)
            .map(|v| out.border_left_width = v),
        Property::BorderTopColor => a
            .border_top_color
            .mix(&b.border_top_color, t)
            .map(|v| out.border_top_color = v),
        Property::BorderRightColor => a
            .border_right_color
            .mix(&b.border_right_color, t)
            .map(|v| out.border_right_color = v),
        Property::BorderBottomColor => a
            .border_bottom_color
            .mix(&b.border_bottom_color, t)
            .map(|v| out.border_bottom_color = v),
        Property::BorderLeftColor => a
            .border_left_color
            .mix(&b.border_left_color, t)
            .map(|v| out.border_left_color = v),
        Property::BorderTopLeftRadius => a
            .radius_top_left
            .mix(&b.radius_top_left, t)
            .map(|v| out.radius_top_left = v),
        Property::BorderTopRightRadius => a
            .radius_top_right
            .mix(&b.radius_top_right, t)
            .map(|v| out.radius_top_right = v),
        Property::BorderBottomRightRadius => a
            .radius_bottom_right
            .mix(&b.radius_bottom_right, t)
            .map(|v| out.radius_bottom_right = v),
        Property::BorderBottomLeftRadius => a
            .radius_bottom_left
            .mix(&b.radius_bottom_left, t)
            .map(|v| out.radius_bottom_left = v),
        Property::FontSize => a.font_size.mix(&b.font_size, t).map(|v| out.font_size = v),
        Property::LineHeight => a.line_height.mix(&b.line_height, t).map(|v| out.line_height = v),
        Property::LetterSpacing => a
            .letter_spacing
            .mix(&b.letter_spacing, t)
            .map(|v| out.letter_spacing = v),
        Property::FlexGrow => a.flex_grow.mix(&b.flex_grow, t).map(|v| out.flex_grow = v),
        Property::FlexShrink => a.flex_shrink.mix(&b.flex_shrink, t).map(|v| out.flex_shrink = v),
        Property::FlexBasis => a.flex_basis.mix(&b.flex_basis, t).map(|v| out.flex_basis = v),
        Property::BoxShadow => a.shadow.mix(&b.shadow, t).map(|v| out.shadow = v),
        Property::TextShadow => a.text_shadow.mix(&b.text_shadow, t).map(|v| out.text_shadow = v),
        Property::Filter => a.blur.mix(&b.blur, t).map(|v| out.blur = v),
        Property::TextDecorationColor => a
            .decoration_color
            .mix(&b.decoration_color, t)
            .map(|v| out.decoration_color = v),
        Property::TextDecorationThickness => a
            .decoration_thickness
            .mix(&b.decoration_thickness, t)
            .map(|v| out.decoration_thickness = v),
        Property::TextUnderlineOffset => a
            .underline_offset
            .mix(&b.underline_offset, t)
            .map(|v| out.underline_offset = v),
        Property::Visibility => a.visibility.mix(&b.visibility, t).map(|v| out.visibility = v),
        Property::ObjectPosition => a.object_place.mix(&b.object_place, t).map(|v| out.object_place = v),
        Property::OutlineWidth => a.outline.width.mix(&b.outline.width, t).map(|v| out.outline.width = v),
        Property::OutlineColor => a.outline.color.mix(&b.outline.color, t).map(|v| out.outline.color = v),
        Property::OutlineOffset => a
            .outline
            .offset
            .mix(&b.outline.offset, t)
            .map(|v| out.outline.offset = v),
        Property::BackgroundPositionX => a
            .background
            .x
            .mix(&b.background.x, t)
            .map(|v| Rc::make_mut(&mut out.background).x = v),
        Property::BackgroundPositionY => a
            .background
            .y
            .mix(&b.background.y, t)
            .map(|v| Rc::make_mut(&mut out.background).y = v),
        Property::BackgroundSize => a
            .background
            .size
            .mix(&b.background.size, t)
            .map(|v| Rc::make_mut(&mut out.background).size = v),
        Property::BackgroundImage => a
            .background
            .images
            .mix(&b.background.images, t)
            .map(|v| Rc::make_mut(&mut out.background).images = v),
        Property::MaskPositionX => a.mask.x.mix(&b.mask.x, t).map(|v| Rc::make_mut(&mut out.mask).x = v),
        Property::MaskPositionY => a.mask.y.mix(&b.mask.y, t).map(|v| Rc::make_mut(&mut out.mask).y = v),
        Property::MaskSize => a
            .mask
            .size
            .mix(&b.mask.size, t)
            .map(|v| Rc::make_mut(&mut out.mask).size = v),
        Property::Transform => mix_operations(&a.transform.operations, &b.transform.operations, t)
            .map(|v| Rc::make_mut(&mut out.transform).operations = v),
        Property::Translate => a
            .transform
            .shift
            .mix(&b.transform.shift, t)
            .map(|v| Rc::make_mut(&mut out.transform).shift = v),
        Property::Rotate => a
            .transform
            .turn
            .mix(&b.transform.turn, t)
            .map(|v| Rc::make_mut(&mut out.transform).turn = v),
        Property::Scale => a
            .transform
            .scale
            .mix(&b.transform.scale, t)
            .map(|v| Rc::make_mut(&mut out.transform).scale = v),
        Property::TransformOrigin => a
            .transform
            .origin
            .mix(&b.transform.origin, t)
            .map(|v| Rc::make_mut(&mut out.transform).origin = v),
        Property::Fill => a
            .drawing
            .fill
            .mix(&b.drawing.fill, t)
            .map(|v| Rc::make_mut(&mut out.drawing).fill = v),
        Property::Stroke => a
            .drawing
            .stroke
            .mix(&b.drawing.stroke, t)
            .map(|v| Rc::make_mut(&mut out.drawing).stroke = v),
        Property::StrokeWidth => a
            .drawing
            .width
            .mix(&b.drawing.width, t)
            .map(|v| Rc::make_mut(&mut out.drawing).width = v),
        Property::FillOpacity => a
            .drawing
            .fill_opacity
            .mix(&b.drawing.fill_opacity, t)
            .map(|v| Rc::make_mut(&mut out.drawing).fill_opacity = v),
        Property::StrokeOpacity => a
            .drawing
            .stroke_opacity
            .mix(&b.drawing.stroke_opacity, t)
            .map(|v| Rc::make_mut(&mut out.drawing).stroke_opacity = v),
        Property::StrokeDasharray => a
            .drawing
            .dashes
            .mix(&b.drawing.dashes, t)
            .map(|v| Rc::make_mut(&mut out.drawing).dashes = v),
        Property::StrokeDashoffset => a
            .drawing
            .dash_offset
            .mix(&b.drawing.dash_offset, t)
            .map(|v| Rc::make_mut(&mut out.drawing).dash_offset = v),
        Property::StopColor => a
            .drawing
            .stop
            .mix(&b.drawing.stop, t)
            .map(|v| Rc::make_mut(&mut out.drawing).stop = v),
        Property::StopOpacity => a
            .drawing
            .stop_opacity
            .mix(&b.drawing.stop_opacity, t)
            .map(|v| Rc::make_mut(&mut out.drawing).stop_opacity = v),
        _ => None,
    };
    done.is_some()
}

pub const fn is_painted(property: Property) -> bool {
    matches!(
        property,
        Property::BackgroundColor
            | Property::Opacity
            | Property::BorderTopColor
            | Property::BorderRightColor
            | Property::BorderBottomColor
            | Property::BorderLeftColor
            | Property::BorderTopLeftRadius
            | Property::BorderTopRightRadius
            | Property::BorderBottomRightRadius
            | Property::BorderBottomLeftRadius
            | Property::BoxShadow
            | Property::Filter
            | Property::TextDecorationColor
            | Property::TextDecorationThickness
            | Property::TextUnderlineOffset
            | Property::ObjectPosition
            | Property::OutlineWidth
            | Property::OutlineColor
            | Property::OutlineOffset
            | Property::BackgroundPositionX
            | Property::BackgroundPositionY
            | Property::BackgroundSize
            | Property::BackgroundImage
            | Property::MaskPositionX
            | Property::MaskPositionY
            | Property::MaskSize
            | Property::Transform
            | Property::Translate
            | Property::Rotate
            | Property::Scale
            | Property::TransformOrigin
            | Property::StopColor
            | Property::StopOpacity
    )
}

pub const fn is_drawn(property: Property) -> bool {
    matches!(
        property,
        Property::Fill
            | Property::Stroke
            | Property::StrokeWidth
            | Property::FillOpacity
            | Property::StrokeOpacity
            | Property::StrokeDasharray
            | Property::StrokeDashoffset
            | Property::StopColor
            | Property::StopOpacity
    )
}

pub const fn is_tinted(property: Property) -> bool {
    matches!(property, Property::Color | Property::Visibility)
}
