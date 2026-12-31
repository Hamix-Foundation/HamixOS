use hxdraw::{ImageMut, Rect};
use nook_ui::{DEFAULT_THEME, Face, Fonts, NodeId, ROOT, ScrollStep, Spec, Theme, Ui};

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
    ui.add(ROOT, Spec::button(""));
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
    ui.add(ROOT, Spec::button(""));
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    ui.pointer(20, 20);
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    assert_eq!(screen.brightness(20, 20), 255);
    assert!(!ui.is_animating());
}

#[test]
fn only_shrinking_children_give_way() {
    let (mut ui, mut screen) = (ui(), Screen::new());
    let row = ui.add(ROOT, Spec::new("row").row());
    let shrinking = [0; 2].map(|_| ui.add(row, Spec::new("box").shrink()));
    let fixed = ui.add(row, Spec::new("box"));
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    assert_eq!(shrinking.map(|id| ui.frame(id).width), [50, 50]);
    assert_eq!(ui.frame(fixed), Rect::new(100, 0, 100, ui.frame(fixed).height));
}

#[test]
fn changes_repaint_only_their_place_and_look_like_a_whole_redraw() {
    let sans: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSans-Regular.ttf");
    let mono: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSansMono-Regular.ttf");
    let area = Rect::sized(400, 300);
    let build = || {
        let fonts = Fonts::new(Face::parse(sans), None, Face::parse(mono)).unwrap();
        let mut ui = Ui::new(Theme::parse(DEFAULT_THEME), fonts, Spec::new("window"));
        let list = ui.add(ROOT, Spec::new("box").class("rows"));
        ui.add_radio_row(list, "One", "First", true);
        ui.add_radio_row(list, "Two", "Second", false);
        ui.add(ROOT, Spec::button("Save"));
        ui.add_entry(ROOT, "", "Name");
        let slider = ui.add_slider(ROOT, 10, 100);
        ui.add(ROOT, Spec::label("Status").wrap());
        let hidden = ui.add(ROOT, Spec::label("Later"));
        ui.set_hidden(hidden, true);
        (ui, list, slider)
    };
    let (mut ui, list, slider) = build();
    let radio = ui.children(list)[1];
    let [button, entry, _, status, hidden] = [2, 3, 4, 5, 6].map(|i| ui.children(ROOT)[i - 1]);
    let mut pixels = vec![0u32; 400 * 300];
    ui.render(&mut ImageMut::new(&mut pixels, 400, 300, 400).unwrap(), area);
    let centre = |ui: &Ui, id: NodeId| {
        let f = ui.frame(id);
        (f.x + f.width as i32 / 2, f.y + f.height as i32 / 2)
    };
    let steps: [&dyn Fn(&mut Ui); 9] = [
        &|ui| _ = ui.pointer(centre(ui, button).0, centre(ui, button).1),
        &|ui| _ = ui.press(centre(ui, button).0, centre(ui, button).1),
        &|ui| _ = ui.release(),
        &|ui| _ = ui.press(centre(ui, radio).0, centre(ui, radio).1),
        &|ui| _ = ui.release(),
        &|ui| {
            ui.focus(entry);
            ui.insert_text(entry, "abc");
        },
        &|ui| {
            ui.set_text(
                status,
                "A much longer status that has to take more than one line of the window to be read",
            )
        },
        &|ui| ui.set_hidden(hidden, false),
        &|ui| ui.set_level(slider, 80),
    ];
    for (index, step) in steps.iter().enumerate() {
        step(&mut ui);
        let changed = ui.update(area).expect("a small change");
        let covered: u64 = changed.rects().iter().map(Rect::area).sum();
        assert!(covered > 0 || index == 2, "step {index} changed nothing");
        assert!(covered < area.area(), "step {index} repainted everything");
        for &rect in changed.rects() {
            let mut image = ImageMut::new(&mut pixels, 400, 300, 400).unwrap();
            let rect = rect.intersect(&area);
            for y in rect.y..rect.y + rect.height as i32 {
                image.row_mut(y as u32)[rect.x as usize..][..rect.width as usize].fill(0);
            }
            ui.repaint(&mut image, rect);
        }
        let mut whole = vec![0u32; 400 * 300];
        ui.repaint(&mut ImageMut::new(&mut whole, 400, 300, 400).unwrap(), area);
        assert!(pixels == whole, "step {index} left something behind");
    }
}

#[test]
fn a_touchpad_moves_the_list_without_laying_it_out_again() {
    let (mut ui, mut screen) = (ui(), Screen::new());
    let list = ui.add(ROOT, Spec::new("list").scroll().grow(1));
    let rows: Vec<_> = (0..10).map(|_| ui.add(list, Spec::button(""))).collect();
    ui.set_animated(true);
    ui.set_time(10 * MILLISECOND);
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    ui.pointer(20, 20);
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    ui.scroll(ScrollStep::Touched);
    ui.scroll(ScrollStep::Moved(16 * 25));
    assert!(ui.is_animating() && !ui.is_dirty());
    let changed = ui.animate(20 * MILLISECOND);
    assert_eq!(changed.union(&ui.frame(list)), changed);
    assert_eq!((ui.frame(rows[0]).y, ui.frame(rows[1]).y), (-25, 15));
    ui.scroll(ScrollStep::Moved(-16 * 65));
    ui.animate(30 * MILLISECOND);
    assert!((1..40).contains(&ui.frame(rows[0]).y));
    ui.scroll(ScrollStep::Released { coasts: true });
    ui.restate();
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    for step in 4..200 {
        ui.animate(step * 10 * MILLISECOND);
    }
    assert_eq!(ui.frame(rows[0]).y, 0);
    assert!(!ui.is_animating());
}

#[test]
fn without_animations_the_list_stops_at_its_edge() {
    let (mut ui, mut screen) = (ui(), Screen::new());
    let list = ui.add(ROOT, Spec::new("list").scroll().grow(1));
    let row = ui.add(list, Spec::button(""));
    ui.add(list, Spec::button(""));
    screen.draw(|image| ui.render(image, Rect::sized(WIDTH, HEIGHT)));
    ui.pointer(20, 20);
    ui.scroll(ScrollStep::Moved(-16 * 30));
    ui.animate(20 * MILLISECOND);
    assert_eq!(ui.frame(row).y, 0);
    assert!(!ui.is_animating());
}
