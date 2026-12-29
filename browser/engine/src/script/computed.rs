use crate::css::{
    self, Ease, Extent, LineHeight, Moved, Pick, Property, Rgba, Size, Style, VerticalAlign, transform_matrix,
};
use crate::dom::NodeId;
use crate::page::Page;

fn round(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0 + 0.0
}

fn px(value: f32) -> String {
    format!("{}px", round(value))
}

fn colour(value: Rgba) -> String {
    let [a, r, g, b] = value.0.to_be_bytes();
    match a {
        255 => format!("rgb({r}, {g}, {b})"),
        _ => format!("rgba({r}, {g}, {b}, {})", round(f32::from(a) / 255.0)),
    }
}

fn extent(value: Extent) -> String {
    match (value.is_relative(), value.px) {
        (false, own) => px(own),
        (true, 0.0) => format!("{}%", round(value.percent)),
        (true, own) => format!("calc({}% + {})", round(value.percent), px(own)),
    }
}

fn size(value: Size, automatic: &str) -> String {
    match value {
        Size::Auto => automatic.into(),
        Size::Fixed(fixed) => extent(fixed),
        Size::MinContent => "min-content".into(),
        Size::MaxContent => "max-content".into(),
        Size::FitContent => "fit-content".into(),
        Size::Either(first, second, pick) => {
            let name = match pick {
                Pick::Lesser => "min",
                Pick::Greater => "max",
            };
            format!("{name}({}, {})", extent(first), extent(second))
        }
    }
}

fn list<T>(values: &[T], first: &str, write: impl Fn(&T) -> String) -> String {
    match values {
        [] => first.into(),
        values => values.iter().map(write).collect::<Vec<_>>().join(", "),
    }
}

fn seconds(value: &f32) -> String {
    format!("{}s", round(*value / 1000.0))
}

fn ease(value: &Ease) -> String {
    match value {
        known if *known == Ease::EASE => "ease".into(),
        Ease::Linear => "linear".into(),
        Ease::Curve([a, b, c, d]) => format!("cubic-bezier({a}, {b}, {c}, {d})"),
        Ease::Steps(count, true) => format!("steps({count}, start)"),
        Ease::Steps(count, false) => format!("steps({count})"),
    }
}

fn moved(value: &Moved) -> String {
    match value {
        Moved::All => "all".into(),
        Moved::Nothing => "none".into(),
        Moved::Only(property) => property.name().into(),
        Moved::Several(properties) => list(properties, "none", |p| p.name().into()),
    }
}

fn flag(value: bool, yes: &str, no: &str) -> String {
    if value { yes } else { no }.into()
}

fn motion_part(style: &Style, name: &str) -> Option<String> {
    let motion = &style.motion;
    Some(match name {
        "transition-property" => list(&motion.moved, "all", moved),
        "transition-duration" => list(&motion.durations, "0s", seconds),
        "transition-delay" => list(&motion.delays, "0s", seconds),
        "transition-timing-function" => list(&motion.eases, "ease", ease),
        "animation-name" => list(&motion.names, "none", |n| n.to_string()),
        "animation-duration" => list(&motion.lengths, "0s", seconds),
        "animation-delay" => list(&motion.waits, "0s", seconds),
        "animation-timing-function" => list(&motion.curves, "ease", ease),
        "animation-iteration-count" => list(&motion.counts, "1", |count| match count.is_finite() {
            true => count.to_string(),
            false => "infinite".into(),
        }),
        "animation-play-state" => list(&motion.paused, "running", |paused| flag(*paused, "paused", "running")),
        "animation-direction" => list(&motion.directions, "normal", |way| {
            match way {
                (false, false) => "normal",
                (true, false) => "reverse",
                (false, true) => "alternate",
                (true, true) => "alternate-reverse",
            }
            .into()
        }),
        "animation-fill-mode" => list(&motion.fills, "none", |fill| {
            match fill {
                (false, false) => "none",
                (true, false) => "backwards",
                (false, true) => "forwards",
                (true, true) => "both",
            }
            .into()
        }),
        _ => return None,
    })
}

fn text_part(style: &Style, name: &str) -> Option<String> {
    let families = || {
        list(&style.families, "serif", |family| match family.contains(' ') {
            true => format!("\"{family}\""),
            false => family.to_string(),
        })
    };
    let spacing = |value: f32| if value == 0.0 { "normal".into() } else { px(value) };
    let slant = flag(style.italic, "italic", "normal");
    Some(match name {
        "color" => colour(style.color),
        "font-size" => px(style.font_size),
        "font-weight" => style.font_weight.to_string(),
        "font-style" => slant,
        "font-family" => families(),
        "font" => format!("{slant} {} {} {}", style.font_weight, px(style.font_size), families()),
        "line-height" => match style.line_height {
            LineHeight::Normal => "normal".into(),
            _ => px(style.line_height_px()),
        },
        "letter-spacing" => spacing(style.letter_spacing),
        "word-spacing" => px(style.word_spacing),
        "text-align" => style.text_align.name().into(),
        "text-transform" => style.text_transform.name().into(),
        "text-indent" => extent(style.text_indent),
        "text-overflow" => flag(style.ellipsis, "ellipsis", "clip"),
        "text-decoration" | "text-decoration-line" => match (style.underline, style.strike) {
            (true, true) => "underline line-through".into(),
            (true, false) => "underline".into(),
            (false, true) => "line-through".into(),
            (false, false) => "none".into(),
        },
        "white-space" => style.white_space.name().into(),
        "word-break" => flag(style.break_all, "break-all", "normal"),
        "overflow-wrap" | "word-wrap" => flag(style.break_words, "break-word", "normal"),
        "direction" => style.direction.name().into(),
        "vertical-align" => match style.vertical_align {
            VerticalAlign::Baseline => "baseline".into(),
            VerticalAlign::Sub => "sub".into(),
            VerticalAlign::Super => "super".into(),
            VerticalAlign::Top => "top".into(),
            VerticalAlign::Middle => "middle".into(),
            VerticalAlign::Bottom => "bottom".into(),
            VerticalAlign::TextTop => "text-top".into(),
            VerticalAlign::TextBottom => "text-bottom".into(),
            VerticalAlign::Shift(shift) => extent(shift),
        },
        "list-style-type" => style.list_style.name().into(),
        "-webkit-line-clamp" => style.line_clamp.map_or("none".into(), |lines| lines.to_string()),
        _ => return None,
    })
}

fn flow_part(style: &Style, name: &str) -> Option<String> {
    let basis = || size(style.flex_basis, "auto");
    Some(match name {
        "flex-direction" => style.flex_direction.name().into(),
        "flex-wrap" => style.flex_wrap.name().into(),
        "flex-grow" => style.flex_grow.to_string(),
        "flex-shrink" => style.flex_shrink.to_string(),
        "flex-basis" => basis(),
        "flex" => format!("{} {} {}", style.flex_grow, style.flex_shrink, basis()),
        "order" => style.order.to_string(),
        "align-items" => style.align_items.name().into(),
        "align-self" => style.align_self.name().into(),
        "align-content" => style.align_content.name().into(),
        "justify-content" => style.justify_content.name().into(),
        "justify-items" => style.justify_items.name().into(),
        "justify-self" => style.justify_self.name().into(),
        "row-gap" => extent(style.row_gap),
        "column-gap" => style.column_gap.map_or("normal".into(), extent),
        "column-count" => style.column_count.map_or("auto".into(), |count| count.to_string()),
        "column-width" => style.column_width.map_or("auto".into(), px),
        "grid-auto-flow" => style.grid_flow.name().into(),
        "object-fit" => style.object_fit.name().into(),
        "scroll-snap-align" => style.snap_align.name().into(),
        "aspect-ratio" => style.aspect_ratio.map_or("auto".into(), |ratio| ratio.to_string()),
        "clear" => style.clear.name().into(),
        "border-collapse" => flag(style.border_collapse, "collapse", "separate"),
        "table-layout" => flag(style.fixed_table, "fixed", "auto"),
        _ => return None,
    })
}

fn box_part(page: &Page, node: NodeId, style: &Style, name: &str) -> Option<String> {
    let padding = |extent: Extent| px(extent.of(page.medium.width));
    let borders = style.border_widths();
    let bounds = page.bounds(node);
    let inner = |outer: f32, around: f32| px((outer - around).max(0.0));
    let edge = |own: Option<Rgba>| colour(own.unwrap_or(style.color));
    Some(match name {
        "width" => match bounds {
            Some(b) => {
                let sides = style.padding_left.of(b.width) + style.padding_right.of(b.width) + borders[1] + borders[3];
                let sides = if style.box_sizing == css::BoxSizing::Border {
                    0.0
                } else {
                    sides
                };
                inner(b.width, sides)
            }
            None => size(style.width, "auto"),
        },
        "height" => match bounds {
            Some(b) => {
                let sides = style.padding_top.of(b.width) + style.padding_bottom.of(b.width) + borders[0] + borders[2];
                let sides = if style.box_sizing == css::BoxSizing::Border {
                    0.0
                } else {
                    sides
                };
                inner(b.height, sides)
            }
            None => size(style.height, "auto"),
        },
        "min-width" => size(style.min_width, "auto"),
        "min-height" => size(style.min_height, "auto"),
        "max-width" => size(style.max_width, "none"),
        "max-height" => size(style.max_height, "none"),
        "top" => size(style.top, "auto"),
        "right" => size(style.right, "auto"),
        "bottom" => size(style.bottom, "auto"),
        "left" => size(style.left, "auto"),
        "margin-top" => size(style.margin_top, "auto"),
        "margin-right" => size(style.margin_right, "auto"),
        "margin-bottom" => size(style.margin_bottom, "auto"),
        "margin-left" => size(style.margin_left, "auto"),
        "padding-top" => padding(style.padding_top),
        "padding-right" => padding(style.padding_right),
        "padding-bottom" => padding(style.padding_bottom),
        "padding-left" => padding(style.padding_left),
        "border-top-width" => px(borders[0]),
        "border-right-width" => px(borders[1]),
        "border-bottom-width" => px(borders[2]),
        "border-left-width" => px(borders[3]),
        "border-top-style" => style.border_top_style.name().into(),
        "border-right-style" => style.border_right_style.name().into(),
        "border-bottom-style" => style.border_bottom_style.name().into(),
        "border-left-style" => style.border_left_style.name().into(),
        "border-top-color" => edge(style.border_top_color),
        "border-right-color" => edge(style.border_right_color),
        "border-bottom-color" => edge(style.border_bottom_color),
        "border-left-color" => edge(style.border_left_color),
        "border-top-left-radius" => extent(style.radius_top_left),
        "border-top-right-radius" => extent(style.radius_top_right),
        "border-bottom-right-radius" => extent(style.radius_bottom_right),
        "border-bottom-left-radius" => extent(style.radius_bottom_left),
        "outline-width" => px(style.outline.width),
        "outline-style" => style.outline.style.name().into(),
        "outline-color" => edge(style.outline.color),
        _ => return None,
    })
}

fn look_part(page: &Page, node: NodeId, style: &Style, name: &str) -> Option<String> {
    Some(match name {
        "display" => style.display.name().into(),
        "position" => style.position.name().into(),
        "visibility" => style.visibility.name().into(),
        "float" | "cssfloat" => style.float.name().into(),
        "overflow" if style.overflow_x == style.overflow_y => style.overflow_x.name().into(),
        "overflow" => format!("{} {}", style.overflow_x.name(), style.overflow_y.name()),
        "overflow-x" => style.overflow_x.name().into(),
        "overflow-y" => style.overflow_y.name().into(),
        "box-sizing" => style.box_sizing.name().into(),
        "background-color" => colour(style.background_color),
        "background-image" => {
            let urls: Vec<_> = style.background.urls().map(|u| format!("url(\"{u}\")")).collect();
            list(&urls, "none", Clone::clone)
        }
        "opacity" => style.opacity.to_string(),
        "z-index" => style.z_index.map_or("auto".into(), |z| z.to_string()),
        "pointer-events" => flag(style.inert, "none", "auto"),
        "cursor" => flag(style.pointer, "pointer", "auto"),
        "zoom" => style.zoom.to_string(),
        "filter" if style.blur > 0.0 => format!("blur({})", px(style.blur)),
        "transform" if style.is_transformed() => {
            let bounds = page.bounds(node).map_or((0.0, 0.0), |b| (b.width, b.height));
            let origin = (Extent::ZERO, Extent::ZERO);
            let centred = css::Transform {
                origin,
                ..(*style.transform).clone()
            };
            let matrix = transform_matrix(&centred, bounds).0;
            format!("matrix({})", matrix.map(|part| round(part).to_string()).join(", "))
        }
        "transform" | "filter" | "content" | "clip-path" | "box-shadow" | "backdrop-filter" => "none".into(),
        name if name.starts_with("--") => page.variable(node, name),
        _ => return None,
    })
}

pub fn computed(page: &Page, node: NodeId, name: &str) -> String {
    let Some(style) = page.looks.styles.get(&node) else {
        return match name == "display" && page.document.is_connected(node) {
            true => "none".into(),
            false => String::new(),
        };
    };
    look_part(page, node, style, name)
        .or_else(|| box_part(page, node, style, name))
        .or_else(|| text_part(style, name))
        .or_else(|| flow_part(style, name))
        .or_else(|| motion_part(style, name))
        .or_else(|| {
            let known = Property::named(name)?;
            (known.name() != name).then(|| computed(page, node, known.name()))
        })
        .unwrap_or_default()
}
