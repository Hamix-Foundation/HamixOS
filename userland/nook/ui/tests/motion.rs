use hxdraw::{ImageMut, Rect};
use nook_ui::{Face, Fonts, Spec, Theme, Ui};

const WIDTH: u32 = 200;
const HEIGHT: u32 = 60;
const MILLISECOND: u64 = 1_000_000;
const CSS: &str = "window { background: #000000 } button { height: 40px; background: #000000; transition: all 100ms } \
                   button:hover { background: #ffffff } box { width: 100px }";

fn ui() -> Ui {
    let sans: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSans-Regular.ttf");
    let mono: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSansMono-Regular.ttf");
    let fonts = Fonts::new(Face::parse(sans), None, Face::parse(mono)).unwrap();
    Ui::new(Theme::parse(CSS), fonts, Spec::new("window"))
}

struct Screen(Vec<u32>);

impl Screen {
    fn new() -> Self {
        Self(vec![0; (WIDTH * HEIGHT) as usize])
    }

    fn draw(&mut self, paint: impl FnOnce(&mut ImageMut)) {
        paint(&mut ImageMut::new(&mut self.0, WIDTH, HEIGHT, WIDTH as usize).unwrap());
    }

    fn brightness(&self, x: i32, y: i32) -> u32 {
        self.0[(y as u32 * WIDTH + x as u32) as usize] & 0xff
    }
}

#[test]
fn hover_fades_between_the_two_styles() {
    let (mut ui, mut screen) = (ui(), Screen::new());
    ui.add(0, Spec::button(""));
    ui.set_animated(true);
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    ui.pointer(20, 20);
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    assert!(ui.is_animating());
    let area = ui.animate(50 * MILLISECOND);
    screen.draw(|image| ui.repaint(image, area));
    assert!((1..255).contains(&screen.brightness(20, 20)));
    let area = ui.animate(100 * MILLISECOND);
    screen.draw(|image| ui.repaint(image, area));
    assert_eq!(screen.brightness(20, 20), 255);
    assert!(!ui.is_animating());
}

#[test]
fn a_still_interface_changes_at_once() {
    let (mut ui, mut screen) = (ui(), Screen::new());
    ui.add(0, Spec::button(""));
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    ui.pointer(20, 20);
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    assert_eq!(screen.brightness(20, 20), 255);
    assert!(!ui.is_animating());
}

#[test]
fn only_shrinking_children_give_way() {
    let (mut ui, mut screen) = (ui(), Screen::new());
    let row = ui.add(0, Spec::new("row").row());
    let shrinking = [0; 2].map(|_| ui.add(row, Spec::new("box").shrink()));
    let fixed = ui.add(row, Spec::new("box"));
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    assert_eq!(shrinking.map(|id| ui.frame(id).width), [50, 50]);
    assert_eq!(ui.frame(fixed), Rect::new(100, 0, 100, ui.frame(fixed).height));
}
