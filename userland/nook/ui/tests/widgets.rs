use hxdraw::{ImageMut, Rect};
use nook_ui::{Cursor, DEFAULT_THEME, Face, Fonts, Key, Response, Spec, Tabs, Theme, Ui};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

fn noto() -> Fonts {
    let sans: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSans-Regular.ttf");
    let mono: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSansMono-Regular.ttf");
    Fonts::new(Face::parse(sans), None, Face::parse(mono)).unwrap()
}

fn ui() -> Ui {
    Ui::new(Theme::parse(DEFAULT_THEME), noto(), Spec::new("window"))
}

fn render(ui: &mut Ui) {
    let mut pixels = vec![0u32; (WIDTH * HEIGHT) as usize];
    let mut image = ImageMut::new(&mut pixels, WIDTH, HEIGHT, WIDTH as usize).unwrap();
    ui.render(&mut image, Rect::sized(WIDTH, HEIGHT));
}

fn click(ui: &mut Ui, id: usize) -> Option<Response> {
    let frame = ui.frame(id);
    let (x, y) = (frame.x + frame.width as i32 / 2, frame.y + frame.height as i32 / 2);
    ui.press(x, y);
    ui.release()
}

#[test]
fn checkboxes_and_switches_toggle() {
    let mut ui = ui();
    let check = ui.add_checkbox(0, "Wrap lines", false);
    let switch = ui.add_switch(0, "Wi-Fi", true);
    render(&mut ui);
    assert_eq!(click(&mut ui, check), Some(Response::Toggled(check, true)));
    assert!(ui.is_checked(check));
    assert_eq!(click(&mut ui, switch), Some(Response::Toggled(switch, false)));
    let spacer = ui.children(ui.children(switch)[1])[0];
    assert!(ui.is_hidden(spacer));
    ui.focus(check);
    assert_eq!(ui.key(Key::Char(' '), false), Some(Response::Toggled(check, false)));
}

#[test]
fn radios_choose_one_of_a_group() {
    let mut ui = ui();
    let group = ui.add(0, Spec::new("box"));
    let first = ui.add_radio(group, "Small", true);
    let second = ui.add_radio(group, "Large", false);
    render(&mut ui);
    assert_eq!(click(&mut ui, second), Some(Response::Toggled(second, true)));
    assert!(ui.is_checked(second) && !ui.is_checked(first));
}

#[test]
fn sliders_follow_the_pointer_and_keys() {
    let mut ui = ui();
    let slider = ui.add_slider(0, 0, 100);
    render(&mut ui);
    let frame = ui.frame(slider);
    let end = frame.x + frame.width as i32 - 1;
    assert_eq!(ui.press(end, frame.y + 5), Some(Response::Changed(slider)));
    assert_eq!(ui.level(slider), 100);
    assert_eq!(ui.pointer(frame.x, frame.y + 5), Some(Response::Changed(slider)));
    assert_eq!(ui.level(slider), 0);
    ui.release();
    assert_eq!(ui.pointer(end, frame.y + 5), None);
    assert_eq!(ui.key(Key::Right, false), Some(Response::Changed(slider)));
    assert_eq!(ui.level(slider), 5);
    assert_eq!(ui.key(Key::End, false), Some(Response::Changed(slider)));
    assert_eq!(ui.level(slider), 100);
}

#[test]
fn fractions_share_the_free_space() {
    let mut ui = ui();
    let bar = ui.add(0, Spec::new("box").row());
    let half = ui.add(bar, Spec::new("box").fraction(500));
    let rest = ui.add(bar, Spec::new("box").grow(1));
    render(&mut ui);
    let inner = ui.frame(bar).width;
    assert_eq!(ui.frame(half).width, inner / 2);
    assert_eq!(ui.frame(half).width + ui.frame(rest).width, inner);
    let progress = ui.add_progress(0, 25, 100);
    render(&mut ui);
    let fill = ui.children(progress)[0];
    let room = ui.frame(progress).width - 2;
    assert_eq!(ui.frame(fill).width, room / 4);
}

#[test]
fn entries_are_single_lines_with_selection_and_paste() {
    let mut ui = ui();
    let entry = ui.add_entry(0, "", "Search");
    render(&mut ui);
    ui.focus(entry);
    for c in "hello".chars() {
        ui.key(Key::Char(c), false);
    }
    assert_eq!(ui.key(Key::Enter, false), Some(Response::Activated(entry)));
    assert_eq!(ui.text(entry), "hello");
    ui.key(Key::Left, true);
    ui.key(Key::Left, true);
    assert_eq!(ui.selected_text(entry).as_deref(), Some("lo"));
    ui.insert_text(entry, "p\nme");
    assert_eq!(ui.text(entry), "helpme");
    ui.select_all(entry);
    ui.key(Key::Backspace, false);
    assert_eq!(ui.text(entry), "");
    assert_eq!(ui.caret(entry), (0, 0));
}

#[test]
fn cursors_come_from_code_css_and_roles() {
    let mut ui = ui();
    let button = ui.add(0, Spec::button("OK"));
    let editor = ui.add(0, Spec::editor("text").grow(1));
    let busy = ui.add(0, Spec::label("busy").cursor(Cursor::Wait).tooltip("Working"));
    render(&mut ui);
    let centre = |id: usize| {
        let f = ui.frame(id);
        (f.x + f.width as i32 / 2, f.y + f.height as i32 / 2)
    };
    let (bx, by) = centre(button);
    assert_eq!(ui.cursor_at(bx, by), Cursor::Default);
    let (ex, ey) = centre(editor);
    assert_eq!(ui.cursor_at(ex, ey), Cursor::Text);
    let (wx, wy) = centre(busy);
    assert_eq!(ui.cursor_at(wx, wy), Cursor::Wait);
    assert_eq!(ui.tooltip_at(wx, wy), Some((busy, "Working")));
    assert_eq!(ui.tooltip_at(bx, by), None);
    assert_eq!(Cursor::parse("ew-resize"), Some(Cursor::ResizeEw));
    assert_eq!(Cursor::parse("sideways"), None);
}

#[test]
fn tabs_show_one_page() {
    let mut ui = ui();
    let mut tabs = Tabs::new(&mut ui, 0);
    let general = tabs.add(&mut ui, "General");
    let advanced = tabs.add(&mut ui, "Advanced");
    render(&mut ui);
    assert!(!ui.is_hidden(general) && ui.is_hidden(advanced));
    let tab = ui.children(ui.parent(general).unwrap())[0];
    let second = ui.children(tab)[1];
    let response = click(&mut ui, second).unwrap();
    assert_eq!(tabs.on(&mut ui, response), Some(1));
    assert!(ui.is_hidden(general) && !ui.is_hidden(advanced));
    assert_eq!(tabs.selected(&ui), Some(1));
}

#[test]
fn inserted_nodes_keep_their_place() {
    let mut ui = ui();
    let first = ui.add(0, Spec::label("a"));
    let last = ui.add(0, Spec::label("c"));
    let middle = ui.insert(0, 1, Spec::label("b"));
    assert_eq!(ui.children(0), [first, middle, last]);
}

#[test]
fn a_long_hint_wraps_beside_the_indicator() {
    let mut ui = ui();
    let list = ui.add(0, Spec::new("box").class("rows"));
    let hint = "Type the name and the password in the console, the desktop starts right after that and stays there";
    let short = ui.add_radio_row(list, "Short", "Hint", true);
    let long = ui.add_radio_row(list, "Long", hint, false);
    render(&mut ui);
    let middle = ui.children(long)[1];
    let (row, indicator) = (ui.frame(long), ui.frame(ui.children(middle)[1]));
    assert!(indicator.height == indicator.width && indicator.height > 0);
    assert!(indicator.right() <= row.right() && row.right() <= WIDTH.into());
    assert!(row.height > ui.frame(short).height);
    let words = ui.children(ui.children(long)[0])[1];
    assert!(ui.frame(words).bottom() <= row.bottom());
    assert_eq!(click(&mut ui, long), Some(Response::Toggled(long, true)));
    assert!(ui.is_checked(long) && !ui.is_checked(short));
}
