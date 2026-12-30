use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;

use hxdraw::{Color, ImageMut, Radii, Rect};

use crate::codec::{Reader, Writer};
use crate::{
    Bitmap, Fill, FontStyle, Group, Item, Layer, Layers, Matrix, Offsets, Painter, Scale, Scene, TextRun, Typefaces,
    View, picture_places,
};

const SANS: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Bold.ttf");
const MONO: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf");
const RED: Color = Color::rgb(255, 0, 0);

fn solid(area: Rect, color: Color) -> Item {
    Item::Box {
        area,
        corners: Radii::default(),
        fill: Fill::Solid(color),
    }
}

fn scene(items: vec::Vec<Item>) -> Scene {
    Scene {
        width: 20,
        height: 200,
        background: Color::WHITE,
        items,
    }
}

fn painted(scene: &Scene, scroll: i32) -> vec::Vec<u32> {
    let faces = Typefaces::parse(SANS, BOLD, MONO).unwrap();
    let mut pixels = vec![0u32; 400];
    let mut image = ImageMut::new(&mut pixels, 20, 20, 20).unwrap();
    let painter = Painter {
        faces: &faces,
        pictures: &BTreeMap::new(),
        offsets: &BTreeMap::new(),
        sketches: &BTreeMap::new(),
    };
    let area = Rect::sized(20, 20);
    painter.paint(&mut image, scene, View { area, scroll });
    pixels
}

#[test]
fn a_scene_survives_the_wire() {
    let original = scene(vec![
        Item::PushLayer(Layer::Sticky {
            top: 1,
            from: 2,
            least: 0,
            most: 3,
        }),
        solid(Rect::new(1, 2, 3, 4), RED),
        Item::Text(TextRun {
            x: 1.5,
            baseline: 12.0,
            width: 30.0,
            size: 14.0,
            spacing: 0.0,
            style: FontStyle::default(),
            color: Color::BLACK,
            text: String::from("Вікіпедія"),
        }),
        Item::Pop,
    ]);
    let mut writer = Writer::default();
    original.write(&mut writer);
    assert_eq!(Scene::read(&mut Reader::new(&writer.bytes)), Some(original));
    for end in 0..writer.bytes.len() {
        assert_eq!(Scene::read(&mut Reader::new(&writer.bytes[..end])), None);
    }
}

#[test]
fn unbalanced_scenes_are_refused() {
    for items in [
        vec![Item::Pop],
        vec![Item::PushClip(Rect::sized(1, 1), Radii::default())],
    ] {
        let mut writer = Writer::default();
        scene(items).write(&mut writer);
        assert_eq!(Scene::read(&mut Reader::new(&writer.bytes)), None);
    }
}

#[test]
fn fixed_layers_ignore_scrolling() {
    let page = scene(vec![
        solid(Rect::new(0, 0, 20, 5), Color::BLACK),
        Item::PushLayer(Layer::Fixed),
        solid(Rect::new(0, 0, 5, 5), RED),
        Item::Pop,
    ]);
    let pixels = painted(&page, 10);
    assert_eq!(pixels[0], RED.0);
    assert_eq!(pixels[10], Color::WHITE.0);
}

#[test]
fn sticky_layers_stop_at_their_limit() {
    let page = scene(vec![
        Item::PushLayer(Layer::Sticky {
            top: 0,
            from: 5,
            least: 0,
            most: 10,
        }),
        solid(Rect::new(0, 5, 20, 5), RED),
        Item::Pop,
    ]);
    assert_eq!(painted(&page, 0)[5 * 20], RED.0);
    assert_eq!(painted(&page, 12)[0], RED.0);
    assert_eq!(painted(&page, 18)[2 * 20], Color::WHITE.0);
}

#[test]
fn a_kept_layer_paints_the_same_and_is_not_reused_after_a_change() {
    let faces = Typefaces::parse(SANS, BOLD, MONO).unwrap();
    let mut layers = Layers::default();
    let mut kept = |scene: &Scene| {
        let mut pixels = vec![0u32; 400];
        let mut image = ImageMut::new(&mut pixels, 20, 20, 20).unwrap();
        let painter = Painter {
            faces: &faces,
            pictures: &BTreeMap::new(),
            offsets: &BTreeMap::new(),
            sketches: &BTreeMap::new(),
        };
        let area = Rect::sized(20, 20);
        painter.paint_keeping(&mut image, scene, View { area, scroll: 0 }, &mut layers);
        pixels
    };
    let grouped = |scale: f32, color: Color| {
        scene(vec![
            Item::PushGroup(Box::new(Group {
                area: Rect::new(2, 2, 12, 12),
                matrix: Matrix([scale, 0.0, 0.0, scale, 1.0, 1.0]),
                opacity: 200,
                blur: 0,
                veil: None,
            })),
            solid(Rect::new(2, 2, 12, 6), color),
            solid(Rect::new(2, 8, 12, 6), Color::BLACK),
            Item::Pop,
        ])
    };
    for (scale, color) in [(1.2, RED), (0.8, RED), (0.8, Color::BLACK)] {
        let drawn = grouped(scale, color);
        assert_eq!(kept(&drawn), painted(&drawn, 0), "scale {scale}");
    }
}

#[test]
fn an_enlarged_picture_repeats_its_pixels() {
    let faces = Typefaces::parse(SANS, BOLD, MONO).unwrap();
    let bitmap = Bitmap {
        width: 2,
        height: 2,
        opaque: true,
        pixels: vec![RED.0, Color::BLACK.0, Color::BLACK.0, RED.0],
    };
    let pictures = BTreeMap::from([(1, bitmap)]);
    let painter = Painter {
        faces: &faces,
        pictures: &pictures,
        offsets: &BTreeMap::new(),
        sketches: &BTreeMap::new(),
    };
    let shown = scene(vec![Item::Picture {
        area: Rect::new(0, 0, 8, 8),
        corners: Radii::default(),
        image: 1,
    }]);
    let mut pixels = vec![0u32; 400];
    let mut image = ImageMut::new(&mut pixels, 20, 20, 20).unwrap();
    let area = Rect::sized(20, 20);
    painter.paint(&mut image, &shown, View { area, scroll: 0 });
    for (at, pixel) in pixels.iter().enumerate() {
        let (x, y) = (at % 20, at / 20);
        let wanted = match (x < 8 && y < 8, (x < 4) == (y < 4)) {
            (false, _) => Color::WHITE,
            (true, true) => RED,
            (true, false) => Color::BLACK,
        };
        assert_eq!(*pixel, wanted.0, "{x} {y}");
    }
}

#[test]
fn a_new_picture_beside_a_scaled_group_repaints_only_its_own_place() {
    let picture = |x, image| Item::Picture {
        area: Rect::new(x, 0, 10, 10),
        corners: Radii::default(),
        image,
    };
    let group = Group {
        area: Rect::new(100, 0, 10, 10),
        matrix: Matrix([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
        opacity: 128,
        blur: 0,
        veil: None,
    };
    let shown = scene(vec![
        picture(0, 1),
        Item::PushGroup(Box::new(group)),
        picture(100, 2),
        Item::Pop,
    ]);
    let view = View {
        area: Rect::sized(400, 400),
        scroll: 0,
    };
    let places = |image| picture_places(&shown, &[image], view, &Offsets::new()).rects().to_vec();
    let first = places(1);
    assert!(
        first.len() == 1 && first[0].contains(9, 9) && !first[0].contains(14, 0),
        "{first:?}"
    );
    let second = places(2);
    assert!(
        second.len() == 1 && second[0].contains(219, 19) && !second[0].contains(9, 9),
        "{second:?}"
    );
}

#[test]
fn a_scene_painted_in_strips_is_the_scene_painted_whole() {
    const SIZE: u32 = 160;
    let faces = Typefaces::parse(SANS, BOLD, MONO).unwrap();
    let card = Rect::new(20, 20, 110, 100);
    let shadow = Item::Shadow {
        area: card,
        corners: Radii::all(12),
        blur: 15,
        color: Color::rgba(0, 0, 0, 120),
        hole: card,
        hole_corners: Radii::all(12),
    };
    let blurred = Group {
        area: Rect::new(30, 30, 70, 90),
        matrix: Matrix::IDENTITY,
        opacity: 200,
        blur: 18,
        veil: None,
    };
    let fixed = Group {
        blur: 9,
        ..blurred.clone()
    };
    let scene = Scene {
        width: SIZE,
        height: SIZE,
        background: Color::WHITE,
        items: vec![
            shadow,
            Item::PushGroup(Box::new(blurred)),
            solid(Rect::new(40, 40, 50, 60), RED),
            Item::Pop,
            Item::PushGroup(Box::new(fixed)),
            Item::PushLayer(Layer::Fixed),
            solid(Rect::new(60, 50, 30, 60), Color::BLACK),
            Item::Pop,
            Item::Pop,
        ],
    };
    let painter = Painter {
        faces: &faces,
        pictures: &BTreeMap::new(),
        offsets: &BTreeMap::new(),
        sketches: &BTreeMap::new(),
    };
    let view = View {
        area: Rect::sized(SIZE, SIZE),
        scroll: 0,
    };
    let drawn = |strips: u32| {
        let mut pixels = vec![0u32; (SIZE * SIZE) as usize];
        let mut image = ImageMut::new(&mut pixels, SIZE, SIZE, SIZE as usize).unwrap();
        let height = SIZE.div_ceil(strips);
        for strip in 0..strips {
            image.set_clip(Rect::new(0, (strip * height) as i32, SIZE, height));
            painter.paint(&mut image, &scene, view);
        }
        pixels
    };
    let whole = drawn(1);
    assert!(whole.iter().any(|p| *p != Color::WHITE.0));
    assert!(drawn(7) == whole);
}

#[test]
fn a_scaled_scene_keeps_neighbours_together() {
    let scale = Scale(1.25);
    let left = Rect::new(3, 5, 7, 9);
    let right = Rect::new(10, 5, 1, 9);
    assert_eq!(scale.rect(left).right() as i32, scale.rect(right).x);
    assert_eq!(scale.rect(Rect::new(0, 0, 1, 0)), Rect::new(0, 0, 1, 0));
    let scene = Scene {
        width: 100,
        height: 40,
        background: Color(0xffff_ffff),
        items: alloc::vec![
            Item::PushLayer(Layer::Fixed),
            Item::PushClip(left, Radii::default()),
            Item::Pop,
            Item::Pop
        ],
    };
    let larger = scene.scaled(Scale(2.0));
    assert_eq!((larger.width, larger.height), (200, 80));
    assert_eq!(
        larger.items[1],
        Item::PushClip(Rect::new(6, 10, 14, 18), Radii::default())
    );
    assert_eq!(scene.scaled(Scale(1.0)), scene);
}

#[test]
fn a_fixed_rounded_window_is_cut_the_same_in_every_band() {
    const SIZE: u32 = 400;
    let faces = Typefaces::parse(SANS, BOLD, MONO).unwrap();
    let window = Rect::new(20, 30, 360, 340);
    let scene = Scene {
        width: SIZE,
        height: SIZE,
        background: Color::WHITE,
        items: vec![
            Item::PushLayer(Layer::Fixed),
            Item::PushClip(window, Radii::all(40)),
            solid(Rect::sized(SIZE, SIZE), RED),
            Item::Pop,
            Item::Pop,
        ],
    };
    let painter = Painter {
        faces: &faces,
        pictures: &BTreeMap::new(),
        offsets: &BTreeMap::new(),
        sketches: &BTreeMap::new(),
    };
    let paint = |areas: &[Rect]| {
        let mut pixels = vec![0u32; (SIZE * SIZE) as usize];
        let mut target = ImageMut::new(&mut pixels, SIZE, SIZE, SIZE as usize).unwrap();
        for area in areas {
            target.set_clip(*area);
            let view = View {
                area: Rect::sized(SIZE, SIZE),
                scroll: 0,
            };
            painter.paint(&mut target, &scene, view);
        }
        pixels
    };
    let shared = paint(&[Rect::sized(SIZE, SIZE)]);
    let lines: vec::Vec<_> = (0..SIZE as i32).map(|y| Rect::new(0, y, SIZE, 1)).collect();
    assert!(shared == paint(&lines));
    let at = |x: usize, y: usize| shared[y * SIZE as usize + x];
    assert_eq!((at(20, 30), at(200, 200)), (Color::WHITE.0, RED.0));
}
