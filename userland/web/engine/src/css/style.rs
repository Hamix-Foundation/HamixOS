use std::collections::HashMap;
use std::rc::Rc;

use super::color::Rgba;
use super::token::Token;
use crate::atom::Atom;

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
}

impl Size {
    pub const ZERO: Self = Self::Fixed(Extent::ZERO);

    pub fn of(self, whole: f32) -> Option<f32> {
        match self {
            Self::Fixed(extent) => Some(extent.of(whole)),
            _ => None,
        }
    }

    pub fn definite(self, whole: Option<f32>) -> Option<f32> {
        match (self, whole) {
            (Self::Fixed(extent), Some(whole)) => Some(extent.of(whole)),
            (Self::Fixed(extent), None) if !extent.is_relative() => Some(extent.px),
            _ => None,
        }
    }
}

macro_rules! keywords {
    ($name:ident, $default:ident; $($variant:ident $text:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    UpperRoman "upper-roman", LowerLatin "lower-latin", UpperLatin "upper-latin");
keywords!(FlexDirection, Row; Row "row", RowReverse "row-reverse", Column "column", ColumnReverse "column-reverse");
keywords!(FlexWrap, NoWrap; NoWrap "nowrap", Wrap "wrap", Reverse "wrap-reverse");
keywords!(Align, Auto; Auto "auto", Normal "normal", Stretch "stretch", Start "start", End "end", FlexStart "flex-start",
    FlexEnd "flex-end", Center "center", Baseline "baseline", Between "space-between", Around "space-around",
    Evenly "space-evenly", Left "left", Right "right", SelfStart "self-start", SelfEnd "self-end");
keywords!(GridFlow, Row; Row "row", Column "column", Dense "dense");
keywords!(CaptionSide, Top; Top "top", Bottom "bottom");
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

#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub angle: f32,
    pub radial: bool,
    pub stops: Vec<(Option<Extent>, Option<Rgba>)>,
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

pub type Variables = HashMap<Atom, Rc<[Token]>>;
pub type Counters = Rc<[(Atom, i32)]>;

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub variables: Rc<Variables>,
    pub display: Display,
    pub position: Position,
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
    pub background_image: Rc<[Image]>,
    pub background_position_x: Extent,
    pub background_position_y: Extent,
    pub background_size: BackgroundSize,
    pub background_repeat: Repeat,
    pub mask_image: Option<Rc<str>>,
    pub mask_size: BackgroundSize,
    pub mask_position_x: Extent,
    pub mask_position_y: Extent,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub mono: bool,
    pub line_height: LineHeight,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub text_align: TextAlign,
    pub underline: bool,
    pub strike: bool,
    pub decoration_color: Option<Rgba>,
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
    pub translate_x: Extent,
    pub translate_y: Extent,
    pub clipped: bool,
    pub aspect_ratio: Option<f32>,
    pub object_fit: ObjectFit,
    pub pointer: bool,
    pub inert: bool,
    pub fill: Option<Rgba>,
    pub accent: Option<Rgba>,
    pub bare: bool,
}

const FLEXIBLE: Track = Track {
    min: Breadth::Auto,
    max: Breadth::Auto,
};

impl Style {
    pub fn initial() -> Self {
        Self {
            variables: Rc::default(),
            display: Display::Inline,
            position: Position::Static,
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
            background_image: Rc::new([]),
            background_position_x: Extent::ZERO,
            background_position_y: Extent::ZERO,
            background_size: BackgroundSize::Auto,
            background_repeat: Repeat::Both,
            mask_image: None,
            mask_size: BackgroundSize::Auto,
            mask_position_x: Extent::ZERO,
            mask_position_y: Extent::ZERO,
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            mono: false,
            line_height: LineHeight::Normal,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            text_align: TextAlign::Start,
            underline: false,
            strike: false,
            decoration_color: None,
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
            translate_x: Extent::ZERO,
            translate_y: Extent::ZERO,
            clipped: false,
            aspect_ratio: None,
            object_fit: ObjectFit::Fill,
            pointer: false,
            inert: false,
            fill: None,
            accent: None,
            bare: false,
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
            line_height: parent.line_height,
            letter_spacing: parent.letter_spacing,
            word_spacing: parent.word_spacing,
            text_align: parent.text_align,
            text_transform: parent.text_transform,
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
            fill: parent.fill,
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

    pub fn clips(&self) -> bool {
        self.overflow_x != Overflow::Visible || self.overflow_y != Overflow::Visible
    }

    pub fn scrolls(&self) -> bool {
        matches!(self.overflow_y, Overflow::Auto | Overflow::Scroll)
    }
}
