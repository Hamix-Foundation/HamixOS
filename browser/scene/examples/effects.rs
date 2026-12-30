use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hxdraw::ImageMut;
use hxweb_scene::{
    Bitmap, Blend, Color, Fill, FontStyle, Group, Item, Matrix, Painter, Picture, Radii, Rect, Scene, Shade, Stop,
    TextRun, Tile, Typefaces, View,
};

const SANS: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Bold.ttf");
const MONO: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf");
const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const PHOTO: u32 = 1;
const GLASS: u32 = 2;
const ROUNDS: usize = 7;

fn cards(radius: u32) -> impl Iterator<Item = (Rect, Radii)> {
    (0..24).map(move |i| {
        let area = Rect::new(40 + (i % 6) * 310, 40 + (i / 6) * 255, 270, 215);
        (area, Radii::all(radius))
    })
}

fn blend(shade: Shade) -> Fill {
    let stop = |at, color| Stop { at, color };
    Fill::Blend(Blend {
        shade,
        tile: Tile {
            x: 0.0,
            y: 0.0,
            width: WIDTH as f32,
            height: HEIGHT as f32,
        },
        repeats: false,
        stops: vec![
            stop(0.0, Color::rgb(20, 40, 200)),
            stop(0.4, Color::rgba(240, 60, 90, 200)),
            stop(1.0, Color::rgb(250, 220, 40)),
        ],
    })
}

fn full(fill: Fill) -> Item {
    Item::Box {
        area: Rect::sized(WIDTH, HEIGHT),
        corners: Radii::default(),
        fill,
    }
}

fn solid((area, corners): (Rect, Radii)) -> Item {
    Item::Box {
        area,
        corners,
        fill: Fill::Solid(Color::rgba(30, 90, 160, 220)),
    }
}

fn grouped(area: Rect, matrix: Matrix, opacity: u8, blur: u32, inside: Vec<Item>) -> Vec<Item> {
    let group = Group {
        area,
        matrix,
        opacity,
        blur,
        veil: None,
    };
    let mut items = vec![Item::PushGroup(Box::new(group))];
    items.extend(inside);
    items.push(Item::Pop);
    items
}

fn photo(area: Rect, radius: u32, image: u32) -> Item {
    Item::Picture {
        area,
        corners: Radii::all(radius),
        image,
    }
}

fn text() -> Vec<Item> {
    let line = "The quick brown fox jumps over the lazy dog, а потім ще раз — 0123456789. ".repeat(3);
    let run = |i: i32| TextRun {
        x: 20.0,
        baseline: 24.0 + i as f32 * 20.0,
        width: 1800.0,
        size: 15.0,
        spacing: 0.0,
        style: FontStyle::default(),
        color: Color::BLACK,
        text: line.clone(),
    };
    (0..52).map(run).map(Item::Text).collect()
}

fn cases() -> Vec<(&'static str, Vec<Item>)> {
    let shadow = |(area, corners): (Rect, Radii)| Item::Shadow {
        area,
        corners,
        blur: 30,
        color: Color::rgba(0, 0, 0, 90),
        hole: area,
        hole_corners: corners,
    };
    let inset = |(area, corners): (Rect, Radii)| Item::Inset {
        area,
        corners,
        blur: 24,
        color: Color::rgba(0, 0, 0, 120),
        hole: area,
        hole_corners: corners,
    };
    let clipped = |(area, corners): (Rect, Radii)| {
        let inside = Rect::new(area.x - 9, area.y - 9, area.width + 30, area.height + 30);
        [Item::PushClip(area, corners), photo(inside, 0, PHOTO), Item::Pop]
    };
    let large = Rect::new(300, 100, 1300, 900);
    let turned = Matrix([0.9, 0.2, -0.2, 0.9, 200.0, -60.0]);
    let larger = Matrix([1.3, 0.0, 0.0, 1.3, -200.0, -100.0]);
    vec![
        ("rounded", cards(24).map(solid).collect()),
        ("shadow", cards(16).map(shadow).collect()),
        ("inset", cards(16).map(inset).collect()),
        ("diagonal", vec![full(blend(Shade::Linear { x: 0.6, y: 0.8 }))]),
        ("vertical", vec![full(blend(Shade::Linear { x: 0.0, y: 1.0 }))]),
        (
            "radial",
            vec![full(blend(Shade::Radial {
                x: 900.0,
                y: 500.0,
                across: 1000.0,
                along: 700.0,
            }))],
        ),
        (
            "conic",
            vec![full(blend(Shade::Conic {
                x: 900.0,
                y: 500.0,
                turn: 0.1,
            }))],
        ),
        ("photo", vec![photo(Rect::new(100, 40, 1700, 1000), 0, PHOTO)]),
        ("photo-round", vec![photo(Rect::new(100, 40, 1700, 1000), 40, PHOTO)]),
        ("photo-glass", vec![photo(Rect::new(100, 40, 1700, 1000), 0, GLASS)]),
        ("photo-clip", cards(30).flat_map(clipped).collect()),
        (
            "blur",
            grouped(large, Matrix::IDENTITY, 255, 20, cards(24).map(solid).collect()),
        ),
        (
            "opacity",
            grouped(large, Matrix::IDENTITY, 140, 0, cards(24).map(solid).collect()),
        ),
        (
            "rotate",
            grouped(
                large,
                turned,
                255,
                0,
                vec![photo(large, 0, PHOTO), solid((large, Radii::all(9)))],
            ),
        ),
        (
            "zoom",
            grouped(
                large,
                larger,
                255,
                0,
                vec![photo(large, 0, PHOTO), solid((large, Radii::all(9)))],
            ),
        ),
        ("text", text()),
    ]
}

fn bitmap(opaque: bool) -> Bitmap {
    let (width, height) = (1000, 640);
    let at = |i: u32| {
        let (x, y) = (i % width, i / width);
        let alpha = if opaque { 255 } else { (x * 255 / width) as u8 };
        Color::rgba((x ^ y) as u8, (x / 4) as u8, (y / 3) as u8, alpha).0
    };
    Bitmap {
        width,
        height,
        opaque,
        pixels: (0..width * height).map(at).collect(),
    }
}

fn mark_of(pixels: &[u32]) -> u32 {
    let step = |mark: u32, pixel: &u32| (mark ^ pixel).wrapping_mul(0x0100_0193).rotate_left(5);
    pixels.iter().fold(0x811c_9dc5, step)
}

fn main() -> ExitCode {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let Some(faces) = Typefaces::parse(SANS, BOLD, MONO) else {
        return ExitCode::FAILURE;
    };
    let pictures = Picture::from([(PHOTO, bitmap(true)), (GLASS, bitmap(false))]);
    let painter = Painter {
        faces: &faces,
        pictures: &pictures,
        offsets: &BTreeMap::new(),
        sketches: &BTreeMap::new(),
    };
    let mut pixels = vec![0; (WIDTH * HEIGHT) as usize];
    let area = Rect::sized(WIDTH, HEIGHT);
    for (name, items) in cases() {
        if !wanted.is_empty() && !wanted.iter().any(|w| w == name) {
            continue;
        }
        let scene = Scene {
            width: WIDTH,
            height: HEIGHT,
            background: Color::WHITE,
            items,
        };
        let mut best = Duration::MAX;
        for _ in 0..ROUNDS {
            let Ok(mut target) = ImageMut::new(&mut pixels, WIDTH, HEIGHT, WIDTH as usize) else {
                return ExitCode::FAILURE;
            };
            let started = Instant::now();
            painter.paint(&mut target, &scene, View { area, scroll: 0 });
            best = best.min(started.elapsed());
        }
        println!(
            "{name:<12}{:>8.2} ms  {:08x}",
            best.as_secs_f64() * 1000.0,
            mark_of(&pixels)
        );
    }
    ExitCode::SUCCESS
}
