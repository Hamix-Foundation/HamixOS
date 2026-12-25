use std::fs;
use std::path::Path;

pub const SOURCE: &str = "logo.svg";
pub const OUTPUT: &str = "microhx/boot/src/logo.rs";
const MAIN_CLASS: &str = "hx-main";
const FACET_CLASS: &str = "hx-facet";
const DARK_SCHEME: &str = "prefers-color-scheme: dark";

struct Shape {
    facet: bool,
    points: Vec<(i64, i64)>,
}

fn attribute<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = element.find(&key)? + key.len();
    element[start..].split('"').next()
}

fn number(text: &str) -> Result<i64, String> {
    text.trim()
        .parse::<f64>()
        .map(|v| v.round() as i64)
        .map_err(|_| format!("logo: bad number {text:?}"))
}

fn shape(element: &str) -> Result<Option<Shape>, String> {
    let facet = match attribute(element, "class") {
        Some(MAIN_CLASS) => false,
        Some(FACET_CLASS) => true,
        _ => return Ok(None),
    };
    let points = if element.starts_with("<polygon") {
        let list = attribute(element, "points").ok_or("logo: polygon without points")?;
        list.split_whitespace()
            .map(|pair| {
                let (x, y) = pair.split_once(',').ok_or(format!("logo: bad point {pair:?}"))?;
                Ok((number(x)?, number(y)?))
            })
            .collect::<Result<Vec<_>, String>>()?
    } else if element.starts_with("<rect") {
        let get = |name: &str| {
            attribute(element, name)
                .ok_or(format!("logo: rect without {name}"))
                .and_then(number)
        };
        let (x, y, w, h) = (get("x")?, get("y")?, get("width")?, get("height")?);
        vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
    } else {
        return Ok(None);
    };
    Ok(Some(Shape { facet, points }))
}

fn dark_colour(svg: &str, class: &str) -> Result<(u8, u8, u8), String> {
    let dark = svg
        .split_once(DARK_SCHEME)
        .map(|(_, rest)| rest)
        .ok_or("logo: no dark colour scheme")?;
    let rule = dark
        .split_once(&format!(".{class}"))
        .map(|(_, rest)| rest)
        .ok_or(format!("logo: no dark colour for {class}"))?;
    let hex = rule
        .split_once('#')
        .and_then(|(_, rest)| rest.get(..6))
        .ok_or(format!("logo: no colour for {class}"))?;
    let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| format!("logo: bad colour {hex}"));
    Ok((channel(0)?, channel(2)?, channel(4)?))
}

fn view_size(svg: &str) -> Result<i64, String> {
    let view = attribute(svg, "viewBox").ok_or("logo: no viewBox")?;
    let parts: Vec<i64> = view.split_whitespace().map(number).collect::<Result<_, _>>()?;
    match parts.as_slice() {
        [0, 0, w, h] if w == h => Ok(*w),
        _ => Err(format!(
            "logo: the viewBox must be a square at the origin, got {view:?}"
        )),
    }
}

pub fn render(svg: &str) -> Result<String, String> {
    let size = view_size(svg)?;
    let shapes: Vec<Shape> = svg
        .split('<')
        .skip(1)
        .map(|e| shape(&format!("<{e}")))
        .filter_map(Result::transpose)
        .collect::<Result<_, _>>()?;
    let colour = |c: (u8, u8, u8)| format!("Rgb({:#04x}, {:#04x}, {:#04x})", c.0, c.1, c.2);
    let mut out = String::from("use crate::splash::{Rgb, Shape};\n\n");
    out += &format!("pub const SIZE: i64 = {size};\n");
    out += &format!("pub const MAIN: Rgb = {};\n", colour(dark_colour(svg, MAIN_CLASS)?));
    out += &format!("pub const FACET: Rgb = {};\n\n", colour(dark_colour(svg, FACET_CLASS)?));
    out += &format!("pub const SHAPES: [Shape; {}] = [\n", shapes.len());
    for s in &shapes {
        let points: Vec<String> = s.points.iter().map(|(x, y)| format!("({x}, {y})")).collect();
        out += &format!(
            "    Shape {{\n        facet: {},\n        points: &[{}],\n    }},\n",
            s.facet,
            points.join(", ")
        );
    }
    out += "];\n";
    Ok(out)
}

pub fn generate(root: &Path, update: bool) -> Result<(), String> {
    let svg = fs::read_to_string(root.join(SOURCE)).map_err(|e| format!("{SOURCE}: {e}"))?;
    let wanted = render(&svg)?;
    let path = root.join(OUTPUT);
    if update {
        return fs::write(&path, wanted).map_err(|e| format!("{OUTPUT}: {e}"));
    }
    match fs::read_to_string(&path) {
        Ok(current) if current == wanted => Ok(()),
        _ => Err(format!(
            "{OUTPUT} is out of date with {SOURCE}: run `cargo xtask logo --update`"
        )),
    }
}
