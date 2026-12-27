use crate::css::{Declaration, simple};
use crate::dom::{Document, Element, NodeId};

fn dimension(value: &str) -> Option<String> {
    let value = value.trim();
    let digits = value.trim_end_matches('%').trim_end_matches("px");
    let number: f32 = digits.trim().parse().ok()?;
    Some(match value.ends_with('%') {
        true => format!("{number}%"),
        false => format!("{number}px"),
    })
}

fn color(value: &str) -> String {
    let value = value.trim();
    let bare_hex = matches!(value.len(), 3 | 6) && value.bytes().all(|b| b.is_ascii_hexdigit());
    match bare_hex && value.bytes().any(|b| b.is_ascii_digit()) {
        true => format!("#{value}"),
        false => value.into(),
    }
}

fn table_of(document: &Document, id: NodeId) -> Option<&Element> {
    document
        .ancestors(id)
        .filter_map(|a| document.element(a))
        .find(|e| e.tag == "table")
}

const DRAWN: [&str; 24] = [
    "fill",
    "stroke",
    "stroke-width",
    "fill-opacity",
    "stroke-opacity",
    "fill-rule",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-dasharray",
    "stroke-dashoffset",
    "vector-effect",
    "stop-color",
    "stop-opacity",
    "opacity",
    "color",
    "display",
    "visibility",
    "text-anchor",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "letter-spacing",
    "transform-origin",
];

fn vector(element: &Element, out: &mut Vec<Declaration>) {
    for (name, value) in &element.attributes {
        let name = name.as_str();
        if !DRAWN.contains(&name) {
            continue;
        }
        let is_bare = matches!(name, "font-size" | "letter-spacing") && value.trim().parse::<f32>().is_ok();
        match is_bare {
            true => out.extend(simple(name, &format!("{}px", value.trim()))),
            false => out.extend(simple(name, value)),
        }
    }
}

fn finished(element: &Element, mut out: Vec<Declaration>) -> Vec<Declaration> {
    if element.has("hidden") {
        out.extend(simple("display", "none"));
    }
    out
}

const TIGHT: &str = "()[]{}|‖⟨⟩⌊⌋⌈⌉,;.!′″^¯~ˆ˜→/∣\u{2061}\u{2062}\u{2063}∂∇¬∫∑∏";

fn mathematical(document: &Document, id: NodeId, element: &Element) -> Vec<Declaration> {
    let text = || document.text_content(id);
    match element.tag.as_str() {
        "mi" => match element.get("mathvariant") == Some("normal") || text().trim().chars().count() > 1 {
            true => simple("font-style", "normal"),
            false => Vec::new(),
        },
        "mo" => {
            let text = text();
            let is_tight = text.trim().chars().all(|c| TIGHT.contains(c));
            let is_comma = matches!(text.trim(), "," | ";");
            match (is_comma, is_tight) {
                (true, _) => simple("margin-right", "0.2em"),
                (_, true) => Vec::new(),
                _ => simple("margin", "0 0.22em"),
            }
        }
        "mspace" => {
            let mut out = simple("display", "inline-block");
            out.extend(simple("width", element.get("width").unwrap_or("0")));
            out
        }
        _ => Vec::new(),
    }
}

pub fn presentational(document: &Document, id: NodeId, element: &Element) -> Vec<Declaration> {
    let mut out = Vec::new();
    if element.foreign && element.tag != "svg" {
        let mut out = mathematical(document, id, element);
        vector(element, &mut out);
        return out;
    }
    let tag = element.tag.as_str();
    let mut set = |name: &str, value: &str| out.extend(simple(name, value));
    if tag == "textarea" {
        let count = |name: &str, default: u32| element.get(name).and_then(|v| v.trim().parse().ok()).unwrap_or(default);
        set("width", &format!("calc({}ch * 1.1 + 6px)", count("cols", 20).min(1000)));
        set("height", &format!("calc({}lh + 6px)", count("rows", 2).min(1000)));
    }
    if tag == "input"
        && let Some(size) = element.get("size").and_then(|v| v.trim().parse::<u32>().ok())
    {
        set("width", &format!("calc({}ch + 10px)", size.clamp(1, 1000)));
    }
    if element.attributes.is_empty() && !matches!(tag, "td" | "th") {
        return out;
    }
    let sized = matches!(
        tag,
        "img" | "table" | "td" | "th" | "video" | "iframe" | "svg" | "col" | "hr" | "object" | "embed"
    );
    if sized {
        for name in ["width", "height"] {
            if let Some(value) = element.get(name).and_then(dimension) {
                set(name, &value);
            }
        }
    }
    if matches!(tag, "img" | "video")
        && let (Some(w), Some(h)) = (element.get("width"), element.get("height"))
        && let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>())
        && w > 0.0
        && h > 0.0
    {
        set("aspect-ratio", &format!("{w} / {h}"));
    }
    match tag {
        "td" | "th" => {
            if let Some(table) = table_of(document, id) {
                if let Some(padding) = table.get("cellpadding").and_then(dimension) {
                    set("padding", &padding);
                }
                if table.get("border").is_some_and(|b| b.trim() != "0") {
                    set("border", "1px solid gray");
                }
            }
            if element.has("nowrap") {
                set("white-space", "nowrap");
            }
        }
        "table" => {
            if let Some(spacing) = element.get("cellspacing").and_then(dimension) {
                set("border-spacing", &spacing);
            }
            if let Some(border) = element.get("border").and_then(dimension) {
                set("border", &format!("{border} solid gray"));
            }
        }
        "font" => {
            if let Some(value) = element.get("color") {
                set("color", &color(value));
            }
            let size = match element.get("size") {
                Some("1") => "x-small",
                Some("2" | "-1") => "small",
                Some("4" | "+1") => "large",
                Some("5" | "+2") => "x-large",
                Some("6" | "+3") => "xx-large",
                Some("7" | "+4") => "xxx-large",
                _ => "",
            };
            set("font-size", size);
        }
        "body" => {
            if let Some(value) = element.get("text") {
                set("color", &color(value));
            }
        }
        "ol" | "li" => {
            let kind = match element.get("type") {
                Some("a") => "lower-alpha",
                Some("A") => "upper-alpha",
                Some("i") => "lower-roman",
                Some("I") => "upper-roman",
                Some("1") => "decimal",
                _ => "",
            };
            set("list-style-type", kind);
        }
        "svg" => {
            vector(element, &mut out);
            return finished(element, out);
        }
        _ => {}
    }
    if matches!(tag, "body" | "table" | "tr" | "td" | "th" | "tbody" | "thead" | "tfoot")
        && let Some(value) = element.get("bgcolor")
    {
        set("background-color", &color(value));
    }
    if let Some(value) = element.get("valign") {
        set("vertical-align", value);
    }
    if let Some(value) = element.get("align") {
        match (tag, value.to_ascii_lowercase().as_str()) {
            ("img" | "table" | "iframe", side @ ("left" | "right")) => set("float", side),
            ("table", "center") => set("margin-inline", "auto"),
            ("img", "middle") => set("vertical-align", "middle"),
            ("div" | "td" | "th" | "tr" | "tbody" | "thead", "center") => set("text-align", "-webkit-center"),
            (_, value) => set("text-align", value),
        }
    }
    if let Some(value) = element.get("dir") {
        set("direction", value);
    }
    finished(element, out)
}
