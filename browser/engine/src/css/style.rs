use std::rc::Rc;

use hxweb_scene::Matrix;

use super::color::Rgba;
use super::token::Token;
use crate::atom::{Atom, QuickMap};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extent {
    pub px: f32,
    pub percent: f32,
}

impl Extent {
    pub const ZERO: Self = Self { px: 0.0, percent: 0.0 };

    pub const fn px(px: f32) -> Self {
        Self { px, percent: 0.0 }
    }

    pub fn of(self, whole: f32) -> f32 {
        self.px + self.percent * whole / 100.0
    }

    pub fn is_relative(self) -> bool {
        self.percent != 0.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Size {
    #[default]
    Auto,
    Fixed(Extent),
    MinContent,
    MaxContent,
    FitContent,
    Either(Extent, Extent, Pick),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Lesser,
    Greater,
}

impl Pick {
    fn of(self, first: f32, second: f32) -> f32 {
        match self {
            Self::Lesser => first.min(second),
            Self::Greater => first.max(second),
        }
    }
}

impl Size {
    pub const ZERO: Self = Self::Fixed(Extent::ZERO);
    pub const NONE_OF_WHOLE: Self = Self::Either(Extent::ZERO, Extent::ZERO, Pick::Lesser);

    pub fn of(self, whole: f32) -> Option<f32> {
        match self {
            Self::Fixed(extent) => Some(extent.of(whole)),
            Self::Either(first, second, pick) => Some(pick.of(first.of(whole), second.of(whole))),
            _ => None,
        }
    }

    pub fn definite(self, whole: Option<f32>) -> Option<f32> {
        match (self, whole) {
            (Self::Fixed(extent), Some(whole)) => Some(extent.of(whole)),
            (Self::Fixed(extent), None) if !extent.is_relative() => Some(extent.px),
            (Self::Either(..), Some(whole)) => self.of(whole),
            _ => None,
        }
    }
}

macro_rules! keywords {
    ($name:ident, $default:ident; $($variant:ident $text:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),*
        }

        impl Default for $name {
            fn default() -> Self {
                Self::$default
            }
        }

        impl $name {
            pub fn named(text: &str) -> Option<Self> {
                match text {
                    $($text => Some(Self::$variant),)*
                    _ => None,
                }
            }

            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),*
                }
            }
        }
    };
}

keywords!(Display, Inline; None "none", Block "block", Inline "inline", InlineBlock "inline-block",
    Flex "flex", InlineFlex "inline-flex", Grid "grid", InlineGrid "inline-grid", Table "table",
    InlineTable "inline-table", TableRow "table-row", TableCell "table-cell", RowGroup "table-row-group",
    HeaderGroup "table-header-group", FooterGroup "table-footer-group", Column "table-column",
    ColumnGroup "table-column-group", Caption "table-caption", ListItem "list-item", FlowRoot "flow-root",
    Contents "contents");
keywords!(Position, Static; Static "static", Relative "relative", Absolute "absolute", Fixed "fixed", Sticky "sticky");
keywords!(Float, None; None "none", Left "left", Right "right");
keywords!(Clear, None; None "none", Left "left", Right "right", Both "both");
keywords!(BoxSizing, Content; Content "content-box", Border "border-box");
keywords!(Overflow, Visible; Visible "visible", Hidden "hidden", Scroll "scroll", Auto "auto", Clip "clip");
keywords!(Visibility, Visible; Visible "visible", Hidden "hidden", Collapse "collapse");
keywords!(LineStyle, None; None "none", Hidden "hidden", Solid "solid", Dashed "dashed", Dotted "dotted",
    Double "double", Groove "groove", Ridge "ridge", Inset "inset", Outset "outset");
keywords!(TextAlign, Start; Start "start", Left "left", Right "right", Center "center", Justify "justify", End "end",
    LegacyCenter "-webkit-center");
keywords!(TextTransform, None; None "none", Uppercase "uppercase", Lowercase "lowercase", Capitalize "capitalize");
keywords!(WhiteSpace, Normal; Normal "normal", NoWrap "nowrap", Pre "pre", PreWrap "pre-wrap", PreLine "pre-line",
    BreakSpaces "break-spaces");
keywords!(ListStyle, Disc; Disc "disc", Circle "circle", Square "square", Decimal "decimal", None "none",
    LeadingZero "decimal-leading-zero", LowerAlpha "lower-alpha", UpperAlpha "upper-alpha", LowerRoman "lower-roman",
    UpperRoman "upper-roman", LowerLatin "lower-latin", UpperLatin "upper-latin",
    DisclosureOpen "disclosure-open", DisclosureClosed "disclosure-closed");
keywords!(FlexDirection, Row; Row "row", RowReverse "row-reverse", Column "column", ColumnReverse "column-reverse");
keywords!(FlexWrap, NoWrap; NoWrap "nowrap", Wrap "wrap", Reverse "wrap-reverse");
keywords!(Align, Auto; Auto "auto", Normal "normal", Stretch "stretch", Start "start", End "end", FlexStart "flex-start",
    FlexEnd "flex-end", Center "center", Baseline "baseline", Between "space-between", Around "space-around",
    Evenly "space-evenly", Left "left", Right "right", SelfStart "self-start", SelfEnd "self-end");
keywords!(GridFlow, Row; Row "row", Column "column", Dense "dense");
keywords!(CaptionSide, Top; Top "top", Bottom "bottom");
keywords!(SnapAlign, None; None "none", Start "start", Center "center", End "end");
keywords!(ObjectFit, Fill; Fill "fill", Contain "contain", Cover "cover", None "none", ScaleDown "scale-down");
keywords!(Repeat, Both; Both "repeat", X "repeat-x", Y "repeat-y", None "no-repeat", Space "space", Round "round");
keywords!(Direction, Ltr; Ltr "ltr", Rtl "rtl");

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum VerticalAlign {
    #[default]
    Baseline,
    Sub,
    Super,
    Top,
    Middle,
    Bottom,
    TextTop,
    TextBottom,
    Shift(Extent),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    Factor(f32),
    Px(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    ClosestSide,
    ClosestCorner,
    FarthestSide,
    FarthestCorner,
    Exact(Extent, Extent),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientForm {
    Linear(f32),
    Radial {
        circle: bool,
        reach: Reach,
        at: (Extent, Extent),
    },
    Conic {
        from: f32,
        at: (Extent, Extent),
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub form: GradientForm,
    pub repeats: bool,
    pub stops: Vec<(Option<Extent>, Option<Rgba>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Backdrop {
    pub images: Vec<Image>,
    pub x: Vec<Extent>,
    pub y: Vec<Extent>,
    pub size: Vec<BackgroundSize>,
    pub repeat: Vec<Repeat>,
    pub clips: Vec<PaintBox>,
    pub origins: Vec<PaintBox>,
    pub clips_text: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaintBox {
    #[default]
    Border,
    Padding,
    Content,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backing<'a> {
    pub image: &'a Image,
    pub x: Extent,
    pub y: Extent,
    pub size: BackgroundSize,
    pub repeat: Repeat,
    pub clip: PaintBox,
    pub origin: PaintBox,
}

impl Backdrop {
    pub fn layers(&self) -> impl DoubleEndedIterator<Item = Backing<'_>> + ExactSizeIterator {
        fn at<T: Copy + Default>(list: &[T], i: usize) -> T {
            match list.is_empty() {
                true => T::default(),
                false => list[i % list.len()],
            }
        }
        self.images.iter().enumerate().map(|(i, image)| Backing {
            image,
            x: at(&self.x, i),
            y: at(&self.y, i),
            size: at(&self.size, i),
            repeat: at(&self.repeat, i),
            clip: at(&self.clips, i),
            origin: match self.origins.is_empty() {
                true => PaintBox::Padding,
                false => at(&self.origins, i),
            },
        })
    }

    pub fn color_clip(&self) -> PaintBox {
        let lowest = self.images.len().saturating_sub(1);
        match self.clips.is_empty() {
            true => PaintBox::default(),
            false => self.clips[lowest % self.clips.len()],
        }
    }

    pub fn urls(&self) -> impl Iterator<Item = &Rc<str>> {
        self.images.iter().filter_map(|i| match i {
            Image::Url(url) => Some(url),
            Image::Gradient(_) => None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Shift(Extent, Extent),
    Scale(f32, f32),
    Turn(f32),
    Flip(f32, f32),
    Skew(f32, f32),
    Matrix([f32; 6]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transform {
    pub shift: (Extent, Extent),
    pub turn: f32,
    pub scale: (f32, f32),
    pub operations: Vec<Operation>,
    pub origin: (Extent, Extent),
}

const MIDDLE: Extent = Extent { px: 0.0, percent: 50.0 };

impl Default for Transform {
    fn default() -> Self {
        Self {
            shift: (Extent::ZERO, Extent::ZERO),
            turn: 0.0,
            scale: (1.0, 1.0),
            operations: Vec::new(),
            origin: (MIDDLE, MIDDLE),
        }
    }
}

thread_local! {
    static FROM_CORNER: Rc<Transform> = Rc::new(Transform {
        origin: (Extent::ZERO, Extent::ZERO),
        ..Transform::default()
    });
}

impl Transform {
    pub fn from_corner() -> Rc<Self> {
        FROM_CORNER.with(Rc::clone)
    }

    pub fn is_still(&self) -> bool {
        self.operations.is_empty()
            && self.shift == (Extent::ZERO, Extent::ZERO)
            && self.turn == 0.0
            && self.scale == (1.0, 1.0)
    }
}

pub fn transform_matrix(transform: &Transform, (width, height): (f32, f32)) -> Matrix {
    let origin = (transform.origin.0.of(width), transform.origin.1.of(height));
    let turned = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Matrix([cos, sin, -sin, cos, 0.0, 0.0])
    };
    let shift = (transform.shift.0.of(width), transform.shift.1.of(height));
    let mut all = Matrix::shift(origin.0 + shift.0, origin.1 + shift.1);
    if transform.turn != 0.0 {
        all = all.then(turned(transform.turn));
    }
    all = all.then(Matrix([transform.scale.0, 0.0, 0.0, transform.scale.1, 0.0, 0.0]));
    for operation in &transform.operations {
        all = all.then(match *operation {
            Operation::Shift(x, y) => Matrix::shift(x.of(width), y.of(height)),
            Operation::Scale(x, y) => Matrix([x, 0.0, 0.0, y, 0.0, 0.0]),
            Operation::Turn(degrees) => turned(degrees),
            Operation::Flip(x, y) => Matrix([y.to_radians().cos(), 0.0, 0.0, x.to_radians().cos(), 0.0, 0.0]),
            Operation::Skew(x, y) => Matrix([1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0]),
            Operation::Matrix(own) => Matrix(own),
        });
    }
    all.then(Matrix::shift(-origin.0, -origin.1))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Linear,
    Curve([f32; 4]),
    Steps(u32, bool),
}

impl Ease {
    pub fn at(&self, t: f32) -> f32 {
        match *self {
            Self::Linear => t,
            Self::Steps(count, at_start) => {
                let step = (t * count as f32).floor() + f32::from(u8::from(at_start));
                (step / count as f32).clamp(0.0, 1.0)
            }
            Self::Curve([x1, y1, x2, y2]) => {
                if t <= 0.0 || t >= 1.0 {
                    return t.clamp(0.0, 1.0);
                }
                let along = |a: f32, b: f32, u: f32| {
                    let v = 1.0 - u;
                    3.0 * v * v * u * a + 3.0 * v * u * u * b + u * u * u
                };
                let (mut low, mut high) = (0.0f32, 1.0f32);
                for _ in 0..18 {
                    let middle = (low + high) / 2.0;
                    match along(x1, x2, middle) < t {
                        true => low = middle,
                        false => high = middle,
                    }
                }
                along(y1, y2, (low + high) / 2.0)
            }
        }
    }

    pub const EASE: Self = Self::Curve([0.25, 0.1, 0.25, 1.0]);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Moved {
    All,
    Nothing,
    Only(super::Property),
    Several(Rc<[super::Property]>),
}

impl Moved {
    pub fn covers(&self, property: super::Property) -> bool {
        match self {
            Self::All => true,
            Self::Nothing => false,
            Self::Only(only) => *only == property,
            Self::Several(list) => list.contains(&property),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Motion {
    pub moved: Vec<Moved>,
    pub durations: Vec<f32>,
    pub delays: Vec<f32>,
    pub eases: Vec<Ease>,
    pub names: Vec<Atom>,
    pub lengths: Vec<f32>,
    pub waits: Vec<f32>,
    pub curves: Vec<Ease>,
    pub counts: Vec<f32>,
    pub directions: Vec<(bool, bool)>,
    pub fills: Vec<(bool, bool)>,
    pub paused: Vec<bool>,
    pub is_scrolled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ink {
    None,
    Current,
    Solid(Rgba),
    Server(Rc<str>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineEnd {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub fill: Ink,
    pub stroke: Ink,
    pub width: f32,
    pub fill_opacity: f32,
    pub stroke_opacity: f32,
    pub even_odd: bool,
    pub cap: LineEnd,
    pub join: LineJoin,
    pub dashes: Vec<f32>,
    pub dash_offset: f32,
    pub anchor: f32,
    pub keeps_width: bool,
    pub stop: Ink,
    pub stop_opacity: f32,
}

impl Default for Drawing {
    fn default() -> Self {
        Self {
            fill: Ink::Solid(Rgba::BLACK),
            stroke: Ink::None,
            width: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            even_odd: false,
            cap: LineEnd::Butt,
            join: LineJoin::Miter,
            dashes: Vec::new(),
            dash_offset: 0.0,
            anchor: 0.0,
            keeps_width: false,
            stop: Ink::Solid(Rgba::BLACK),
            stop_opacity: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    pub style: LineStyle,
    pub color: Option<Rgba>,
    pub offset: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    Url(Rc<str>),
    Gradient(Gradient),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BackgroundSize {
    #[default]
    Auto,
    Cover,
    Contain,
    Fixed(Size, Size),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Option<Rgba>,
    pub inset: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Breadth {
    Extent(Extent),
    Fraction(f32),
    Auto,
    MinContent,
    MaxContent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub min: Breadth,
    pub max: Breadth,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TrackItem {
    Track(Track),
    Names(Rc<[Atom]>),
    AutoRepeat { fit: bool, tracks: Vec<Track> },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridLine {
    #[default]
    Auto,
    Line(i32),
    Span(u32),
    Name(Atom),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContentPart {
    Text(Rc<str>),
    Attribute(Atom),
    Counter(Atom, ListStyle),
    Counters(Atom, Rc<str>, ListStyle),
    Image(Rc<str>),
    Quote(bool),
}

const OWN_VARIABLES: usize = 48;

#[derive(Clone, Debug, Default)]
pub struct Variables {
    shared: Rc<QuickMap<Atom, Rc<[Token]>>>,
    own: QuickMap<Atom, Option<Rc<[Token]>>>,
}

impl Variables {
    pub fn get(&self, name: &Atom) -> Option<&Rc<[Token]>> {
        match self.own.get(name) {
            Some(value) => value.as_ref(),
            None => self.shared.get(name),
        }
    }

    pub fn draft(&mut self, name: Atom, value: Option<Rc<[Token]>>) {
        self.own.insert(name, value);
    }

    pub fn set(&mut self, name: Atom, value: Option<Rc<[Token]>>) {
        self.draft(name, value);
        if self.own.len() > OWN_VARIABLES {
            let shared = Rc::make_mut(&mut self.shared);
            for (name, value) in self.own.drain() {
                match value {
                    Some(value) => shared.insert(name, value),
                    None => shared.remove(&name),
                };
            }
        }
    }

    fn covers(&self, other: &Self) -> bool {
        let same = |name: &Atom| match (self.get(name), other.get(name)) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
            (a, b) => a.is_none() && b.is_none(),
        };
        let shared = Rc::ptr_eq(&self.shared, &other.shared) || other.shared.keys().all(same);
        shared && other.own.keys().all(same)
    }
}

impl PartialEq for Variables {
    fn eq(&self, other: &Self) -> bool {
        self.covers(other) && other.covers(self)
    }
}

impl Eq for Variables {}
impl Eq for Backdrop {}
impl Eq for Transform {}
impl Eq for Motion {}
impl Eq for Drawing {}
pub type Counters = Rc<[(Atom, i32)]>;

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub variables: Rc<Variables>,
    pub display: Display,
    pub position: Position,
    pub block_level: bool,
    pub top: Size,
    pub right: Size,
    pub bottom: Size,
    pub left: Size,
    pub float: Float,
    pub clear: Clear,
    pub width: Size,
    pub height: Size,
    pub min_width: Size,
    pub min_height: Size,
    pub max_width: Size,
    pub max_height: Size,
    pub margin_top: Size,
    pub margin_right: Size,
    pub margin_bottom: Size,
    pub margin_left: Size,
    pub padding_top: Extent,
    pub padding_right: Extent,
    pub padding_bottom: Extent,
    pub padding_left: Extent,
    pub border_top_width: f32,
    pub border_right_width: f32,
    pub border_bottom_width: f32,
    pub border_left_width: f32,
    pub border_top_style: LineStyle,
    pub border_right_style: LineStyle,
    pub border_bottom_style: LineStyle,
    pub border_left_style: LineStyle,
    pub border_top_color: Option<Rgba>,
    pub border_right_color: Option<Rgba>,
    pub border_bottom_color: Option<Rgba>,
    pub border_left_color: Option<Rgba>,
    pub radius_top_left: Extent,
    pub radius_top_right: Extent,
    pub radius_bottom_right: Extent,
    pub radius_bottom_left: Extent,
    pub box_sizing: BoxSizing,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub visibility: Visibility,
    pub opacity: f32,
    pub z_index: Option<i32>,
    pub color: Rgba,
    pub background_color: Rgba,
    pub background: Rc<Backdrop>,
    pub mask: Rc<Backdrop>,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub mono: bool,
    pub only_monospace: bool,
    pub stretch: f32,
    pub families: Rc<[Atom]>,
    pub face: u32,
    pub line_height: LineHeight,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub text_align: TextAlign,
    pub underline: bool,
    pub strike: bool,
    pub decoration_color: Option<Rgba>,
    pub decoration_thickness: Option<f32>,
    pub underline_offset: Option<f32>,
    pub text_shadow: Rc<[Shadow]>,
    pub balanced: bool,
    pub text_transform: TextTransform,
    pub text_indent: Extent,
    pub ellipsis: bool,
    pub line_clamp: Option<u32>,
    pub white_space: WhiteSpace,
    pub break_words: bool,
    pub break_all: bool,
    pub vertical_align: VerticalAlign,
    pub direction: Direction,
    pub list_style: ListStyle,
    pub list_image: Option<Rc<str>>,
    pub list_inside: bool,
    pub flex_direction: FlexDirection,
    pub flex_wrap: FlexWrap,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Size,
    pub order: i32,
    pub align_items: Align,
    pub align_self: Align,
    pub align_content: Align,
    pub justify_content: Align,
    pub justify_items: Align,
    pub justify_self: Align,
    pub row_gap: Extent,
    pub column_gap: Option<Extent>,
    pub grid_columns: Rc<[TrackItem]>,
    pub subgrid_columns: bool,
    pub grid_rows: Rc<[TrackItem]>,
    pub grid_areas: Rc<[Rc<[Atom]>]>,
    pub grid_auto_columns: Track,
    pub grid_auto_rows: Track,
    pub grid_flow: GridFlow,
    pub grid_row_start: GridLine,
    pub grid_row_end: GridLine,
    pub grid_column_start: GridLine,
    pub grid_column_end: GridLine,
    pub column_count: Option<u32>,
    pub column_width: Option<f32>,
    pub border_collapse: bool,
    pub border_spacing: f32,
    pub caption_side: CaptionSide,
    pub fixed_table: bool,
    pub content: Option<Rc<[ContentPart]>>,
    pub counter_reset: Counters,
    pub counter_increment: Counters,
    pub shadow: Rc<[Shadow]>,
    pub outline: Outline,
    pub transform: Rc<Transform>,
    pub motion: Rc<Motion>,
    pub blur: f32,
    pub is_container: bool,
    pub zoom: f32,
    pub clipped: bool,
    pub aspect_ratio: Option<f32>,
    pub object_fit: ObjectFit,
    pub object_place: (Extent, Extent),
    pub pointer: bool,
    pub inert: bool,
    pub drawing: Rc<Drawing>,
    pub accent: Option<Rgba>,
    pub bare: bool,
    pub isolated: bool,
    pub snaps: bool,
    pub snap_align: SnapAlign,
}

const FLEXIBLE: Track = Track {
    min: Breadth::Auto,
    max: Breadth::Auto,
};

thread_local! {
    static INITIAL: Style = Style::first();
}

impl Style {
    pub fn lays_out_like(&self, other: &Self) -> bool {
        if std::ptr::eq(self, other) || self == other {
            return true;
        }
        let repainted = Self {
            variables: other.variables.clone(),
            color: other.color,
            background_color: other.background_color,
            background: other.background.clone(),
            mask: other.mask.clone(),
            border_top_color: other.border_top_color,
            border_right_color: other.border_right_color,
            border_bottom_color: other.border_bottom_color,
            border_left_color: other.border_left_color,
            radius_top_left: other.radius_top_left,
            radius_top_right: other.radius_top_right,
            radius_bottom_right: other.radius_bottom_right,
            radius_bottom_left: other.radius_bottom_left,
            visibility: other.visibility,
            opacity: other.opacity,
            underline: other.underline,
            strike: other.strike,
            decoration_color: other.decoration_color,
            decoration_thickness: other.decoration_thickness,
            underline_offset: other.underline_offset,
            text_shadow: other.text_shadow.clone(),
            shadow: other.shadow.clone(),
            outline: other.outline,
            accent: other.accent,
            blur: other.blur,
            pointer: other.pointer,
            inert: other.inert,
            z_index: other.z_index,
            transform: other.transform.clone(),
            motion: other.motion.clone(),
            drawing: other.drawing.clone(),
            ..self.clone()
        };
        self.is_transformed() == other.is_transformed() && repainted == *other
    }

    pub fn initial() -> Self {
        INITIAL.with(Self::clone)
    }

    fn first() -> Self {
        Self {
            variables: Rc::default(),
            display: Display::Inline,
            position: Position::Static,
            block_level: false,
            top: Size::Auto,
            right: Size::Auto,
            bottom: Size::Auto,
            left: Size::Auto,
            float: Float::None,
            clear: Clear::None,
            width: Size::Auto,
            height: Size::Auto,
            min_width: Size::Auto,
            min_height: Size::Auto,
            max_width: Size::Auto,
            max_height: Size::Auto,
            margin_top: Size::ZERO,
            margin_right: Size::ZERO,
            margin_bottom: Size::ZERO,
            margin_left: Size::ZERO,
            padding_top: Extent::ZERO,
            padding_right: Extent::ZERO,
            padding_bottom: Extent::ZERO,
            padding_left: Extent::ZERO,
            border_top_width: 3.0,
            border_right_width: 3.0,
            border_bottom_width: 3.0,
            border_left_width: 3.0,
            border_top_style: LineStyle::None,
            border_right_style: LineStyle::None,
            border_bottom_style: LineStyle::None,
            border_left_style: LineStyle::None,
            border_top_color: None,
            border_right_color: None,
            border_bottom_color: None,
            border_left_color: None,
            radius_top_left: Extent::ZERO,
            radius_top_right: Extent::ZERO,
            radius_bottom_right: Extent::ZERO,
            radius_bottom_left: Extent::ZERO,
            box_sizing: BoxSizing::Content,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            visibility: Visibility::Visible,
            opacity: 1.0,
            z_index: None,
            color: Rgba::BLACK,
            background_color: Rgba::CLEAR,
            background: Rc::default(),
            mask: Rc::default(),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            mono: false,
            only_monospace: false,
            stretch: 100.0,
            families: Rc::new([]),
            face: 0,
            line_height: LineHeight::Normal,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            text_align: TextAlign::Start,
            underline: false,
            strike: false,
            decoration_color: None,
            decoration_thickness: None,
            underline_offset: None,
            text_shadow: Rc::new([]),
            balanced: false,
            text_transform: TextTransform::None,
            text_indent: Extent::ZERO,
            ellipsis: false,
            line_clamp: None,
            white_space: WhiteSpace::Normal,
            break_words: false,
            break_all: false,
            vertical_align: VerticalAlign::Baseline,
            direction: Direction::Ltr,
            list_style: ListStyle::Disc,
            list_image: None,
            list_inside: false,
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Size::Auto,
            order: 0,
            align_items: Align::Normal,
            align_self: Align::Auto,
            align_content: Align::Normal,
            justify_content: Align::Normal,
            justify_items: Align::Normal,
            justify_self: Align::Auto,
            row_gap: Extent::ZERO,
            column_gap: None,
            grid_columns: Rc::new([]),
            subgrid_columns: false,
            grid_rows: Rc::new([]),
            grid_areas: Rc::new([]),
            grid_auto_columns: FLEXIBLE,
            grid_auto_rows: FLEXIBLE,
            grid_flow: GridFlow::Row,
            grid_row_start: GridLine::Auto,
            grid_row_end: GridLine::Auto,
            grid_column_start: GridLine::Auto,
            grid_column_end: GridLine::Auto,
            column_count: None,
            column_width: None,
            border_collapse: false,
            border_spacing: 0.0,
            caption_side: CaptionSide::Top,
            fixed_table: false,
            content: None,
            counter_reset: Rc::new([]),
            counter_increment: Rc::new([]),
            shadow: Rc::new([]),
            outline: Outline {
                width: 3.0,
                style: LineStyle::None,
                color: None,
                offset: 0.0,
            },
            transform: Rc::default(),
            motion: Rc::default(),
            blur: 0.0,
            is_container: false,
            zoom: 1.0,
            clipped: false,
            aspect_ratio: None,
            object_fit: ObjectFit::Fill,
            object_place: (MIDDLE, MIDDLE),
            pointer: false,
            inert: false,
            drawing: Rc::default(),
            accent: None,
            bare: false,
            isolated: false,
            snaps: false,
            snap_align: SnapAlign::None,
        }
    }

    pub fn inherit(parent: &Self) -> Self {
        Self {
            variables: parent.variables.clone(),
            visibility: parent.visibility,
            color: parent.color,
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            italic: parent.italic,
            mono: parent.mono,
            only_monospace: parent.only_monospace,
            stretch: parent.stretch,
            families: parent.families.clone(),
            face: parent.face,
            line_height: parent.line_height,
            letter_spacing: parent.letter_spacing,
            word_spacing: parent.word_spacing,
            text_align: parent.text_align,
            text_transform: parent.text_transform,
            underline_offset: parent.underline_offset,
            text_shadow: parent.text_shadow.clone(),
            balanced: parent.balanced,
            text_indent: parent.text_indent,
            white_space: parent.white_space,
            break_words: parent.break_words,
            break_all: parent.break_all,
            direction: parent.direction,
            list_style: parent.list_style,
            list_image: parent.list_image.clone(),
            list_inside: parent.list_inside,
            border_collapse: parent.border_collapse,
            border_spacing: parent.border_spacing,
            caption_side: parent.caption_side,
            pointer: parent.pointer,
            inert: parent.inert,
            drawing: parent.drawing.clone(),
            zoom: parent.zoom,
            accent: parent.accent,
            ..Self::initial()
        }
    }

    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * 1.36,
            LineHeight::Factor(f) => self.font_size * f,
            LineHeight::Px(px) => px,
        }
    }

    pub fn border_widths(&self) -> [f32; 4] {
        let width = |style: LineStyle, width: f32| match style {
            LineStyle::None | LineStyle::Hidden => 0.0,
            _ => width,
        };
        [
            width(self.border_top_style, self.border_top_width),
            width(self.border_right_style, self.border_right_width),
            width(self.border_bottom_style, self.border_bottom_width),
            width(self.border_left_style, self.border_left_width),
        ]
    }

    pub fn is_out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }

    pub fn keeps_spaces(&self) -> bool {
        matches!(
            self.white_space,
            WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::BreakSpaces
        )
    }

    pub fn wraps(&self) -> bool {
        !matches!(self.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre)
    }

    pub fn is_transformed(&self) -> bool {
        !self.transform.is_still()
    }

    pub fn clips(&self) -> bool {
        self.overflow_x != Overflow::Visible || self.overflow_y != Overflow::Visible
    }

    pub fn scrolls(&self) -> bool {
        matches!(self.overflow_y, Overflow::Auto | Overflow::Scroll)
    }
}
