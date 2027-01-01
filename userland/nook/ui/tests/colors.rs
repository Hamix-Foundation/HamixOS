use hxdraw::{Color, ImageMut, Rect};
use nook_ui::colors::{Hsv, hex_of, luminance, readable};
use nook_ui::{DEFAULT_THEME, Fonts, Key, NodeId, ROOT, Response, Spec, Theme, Ui};

const WIDTH: u32 = 340;
const HEIGHT: u32 = 360;

fn render(ui: &mut Ui) -> Vec<u32> {
    let mut pixels = vec![0u32; (WIDTH * HEIGHT) as usize];
    let mut image = ImageMut::new(&mut pixels, WIDTH, HEIGHT, WIDTH as usize).unwrap();
    ui.render(&mut image, Rect::sized(WIDTH, HEIGHT));
    pixels
}

fn picker(color: Color) -> (Ui, NodeId) {
    let mut ui = Ui::new(
        Theme::parse(DEFAULT_THEME),
        Fonts::bitmap_only().unwrap(),
        Spec::new("window"),
    );
    let picker = ui.add_color_picker(ROOT, color);
    render(&mut ui);
    (ui, picker)
}

fn child(ui: &Ui, picker: NodeId, index: usize) -> NodeId {
    ui.children(picker)[index]
}

#[test]
fn colours_survive_the_way_there_and_back() {
    for r in (0..=255).step_by(15) {
        for g in (0..=255).step_by(17) {
            for b in (0..=255).step_by(51) {
                let color = Color::rgb(r as u8, g as u8, b as u8);
                let back = Hsv::of(color).color();
                let far = |shift: u32| (color.0 >> shift & 0xff).abs_diff(back.0 >> shift & 0xff);
                assert!(far(0) <= 3 && far(8) <= 3 && far(16) <= 3, "{color:?} {back:?}");
            }
        }
    }
}

#[test]
fn known_colours_have_known_hues() {
    let hue = |r, g, b| Hsv::of(Color::rgb(r, g, b)).hue;
    assert_eq!((hue(255, 0, 0), hue(255, 255, 0), hue(0, 255, 0)), (0, 60, 120));
    assert_eq!((hue(0, 255, 255), hue(0, 0, 255), hue(255, 0, 255)), (180, 240, 300));
    assert_eq!(hex_of(Color::rgb(1, 0xab, 0)), "01ab00");
}

#[test]
fn the_field_picks_by_place_and_by_keys() {
    let (mut ui, picker) = picker(Color::rgb(200, 0, 0));
    let field = child(&ui, picker, 0);
    let frame = ui.frame(field);
    assert_eq!(
        ui.press(frame.right() as i32 - 1, frame.y),
        Some(Response::Changed(picker))
    );
    assert_eq!(ui.picked_color(picker), Some(Color::rgb(255, 0, 0)));
    let dragged = ui.pointer(frame.x - 50, frame.y - 50);
    assert_eq!(dragged, Some(Response::Changed(picker)));
    assert_eq!(ui.picked_color(picker), Some(Color::WHITE));
    ui.release();
    assert_eq!(ui.key(Key::Down, false), Some(Response::Changed(picker)));
    assert_eq!(ui.picked_color(picker), Some(Color::rgb(247, 247, 247)));
}

#[test]
fn the_strip_turns_the_hue() {
    let (mut ui, picker) = picker(Color::rgb(255, 0, 0));
    let strip = child(&ui, picker, 1);
    let frame = ui.frame(strip);
    let middle = (frame.x + frame.width as i32 / 2, frame.y + 4);
    assert_eq!(ui.press(middle.0, middle.1), Some(Response::Changed(picker)));
    let hue = Hsv::of(ui.picked_color(picker).unwrap()).hue;
    assert!((175..=185).contains(&hue), "{hue}");
}

#[test]
fn a_swatch_is_taken_and_painted() {
    let (mut ui, picker) = picker(Color::BLACK);
    let swatch = ui.swatches_of(picker)[12];
    let frame = ui.frame(swatch);
    let at = (frame.x + frame.width as i32 / 2, frame.y + frame.height as i32 / 2);
    let pixel = render(&mut ui)[at.1 as usize * WIDTH as usize + at.0 as usize];
    ui.press(at.0, at.1);
    assert_eq!(ui.release(), Some(Response::Changed(picker)));
    assert_eq!(ui.picked_color(picker).map(|c| c.0), Some(pixel));
}

#[test]
fn a_typed_colour_is_taken_only_when_it_is_whole() {
    let (mut ui, picker) = picker(Color::BLACK);
    let row = child(&ui, picker, 2);
    let entry = ui.children(row)[2];
    ui.focus(entry);
    ui.select_all(entry);
    for c in "#336".chars() {
        ui.key(Key::Char(c), false);
    }
    assert_eq!(ui.picked_color(picker), Some(Color::rgb(0x33, 0x33, 0x66)));
    ui.key(Key::Char('6'), false);
    ui.key(Key::Char('9'), false);
    assert_eq!(ui.picked_color(picker), Some(Color::rgb(0x33, 0x33, 0x66)));
    ui.key(Key::Char('9'), false);
    assert_eq!(ui.picked_color(picker), Some(Color::rgb(0x33, 0x66, 0x99)));
    assert_eq!(ui.text(entry), "#336699");
}

#[test]
fn text_is_kept_readable_on_any_ground() {
    for ground in [
        Color::BLACK,
        Color::WHITE,
        Color::rgb(0x2b, 0x21, 0x1b),
        Color::rgb(120, 130, 125),
    ] {
        for color in [
            Color::BLACK,
            Color::WHITE,
            Color::rgb(0x34, 0x65, 0xa4),
            Color::rgb(0xfc, 0xe9, 0x4f),
        ] {
            let shown = readable(color, ground, 60);
            assert!(luminance(shown).abs_diff(luminance(ground)) >= 60);
        }
    }
    let clear = Color::rgb(0xd3, 0xd7, 0xcf);
    assert_eq!(readable(clear, Color::BLACK, 60), clear);
}
