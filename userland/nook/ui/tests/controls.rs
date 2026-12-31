use hxdraw::{ImageMut, Rect};
use nook_ui::access::Kind;
use nook_ui::{Column, DEFAULT_THEME, Face, Fonts, Key, ROOT, Response, Row, Spec, Theme, Ui};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 200;

fn ui() -> Ui {
    let sans: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSans-Regular.ttf");
    let mono: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSansMono-Regular.ttf");
    let fonts = Fonts::new(Face::parse(sans), None, Face::parse(mono)).unwrap();
    Ui::new(Theme::parse(DEFAULT_THEME), fonts, Spec::new("window"))
}

fn render(ui: &mut Ui) {
    let mut pixels = vec![0u32; (WIDTH * HEIGHT) as usize];
    let mut image = ImageMut::new(&mut pixels, WIDTH, HEIGHT, WIDTH as usize).unwrap();
    ui.render(&mut image, Rect::sized(WIDTH, HEIGHT));
}

fn middle(ui: &Ui, id: nook_ui::NodeId) -> (i32, i32) {
    let frame = ui.frame(id);
    (frame.x + frame.width as i32 / 2, frame.y + frame.height as i32 / 2)
}

fn click(ui: &mut Ui, id: nook_ui::NodeId) -> Option<Response> {
    let (x, y) = middle(ui, id);
    ui.press(x, y);
    ui.release()
}

fn numbered(count: usize) -> Vec<Row> {
    (0..count).map(|i| Row::new(&format!("row {i}"))).collect()
}

#[test]
fn a_long_list_builds_only_the_rows_in_view() {
    let mut ui = ui();
    let list = ui.add_virtual_list(ROOT, Spec::new("list").grow(1));
    ui.set_rows(list, numbered(10_000));
    render(&mut ui);
    assert!(ui.node_count() < 40, "{}", ui.node_count());
    let first = ui.row_node(list, 0).unwrap();
    assert_eq!(click(&mut ui, first), Some(Response::Picked(list, 0)));
    assert_eq!(ui.row_of(first), Some((list, 0)));
    ui.focus(list);
    assert_eq!(ui.key(Key::End, false), Some(Response::Picked(list, 9_999)));
    render(&mut ui);
    let last = ui.row_node(list, 9_999).unwrap();
    let (frame, view) = (ui.frame(last), ui.frame(list));
    assert!(
        frame.y >= view.y && frame.bottom() <= view.bottom(),
        "{frame:?} {view:?}"
    );
    assert!(ui.is_checked(last));
    assert!(ui.row_node(list, 0).is_none());
    assert!(ui.node_count() < 40);
    assert_eq!(ui.key(Key::Up, false), Some(Response::Picked(list, 9_998)));
    assert_eq!(ui.key(Key::Enter, false), Some(Response::Opened(list, 9_998)));
    assert_eq!(ui.selected_row(list), Some(9_998));
}

#[test]
fn the_wheel_brings_further_rows() {
    let mut ui = ui();
    let list = ui.add_virtual_list(ROOT, Spec::new("list").grow(1));
    ui.set_rows(list, numbered(500));
    render(&mut ui);
    let (x, y) = middle(&ui, list);
    ui.pointer(x, y);
    for _ in 0..20 {
        ui.wheel_by(100, false);
        ui.animate(0);
        render(&mut ui);
    }
    let shown = ui.node_at(x, y).and_then(|n| ui.row_of(n)).unwrap();
    assert!(shown.1 > 20, "{shown:?}");
}

#[test]
fn a_table_lines_its_cells_up() {
    let mut ui = ui();
    let columns = [
        Column {
            title: "Name",
            width: None,
        },
        Column {
            title: "Size",
            width: Some(60),
        },
    ];
    let table = ui.add_table(ROOT, &columns);
    ui.set_rows(
        table,
        vec![Row::new("a").cell("1"), Row::new("a longer name").cell("200")],
    );
    render(&mut ui);
    let [first, second] = [0, 1].map(|i| ui.row_node(table, i).unwrap());
    let size = |ui: &Ui, row| ui.frame(ui.children(row)[1]);
    assert_eq!(size(&ui, first).x, size(&ui, second).x);
    assert_eq!(size(&ui, first).width, 60);
}

#[test]
fn a_grid_wraps_its_cells() {
    let mut ui = ui();
    let grid = ui.add(ROOT, Spec::new("box").class("cells").grid(90));
    let cells: Vec<_> = (0..5).map(|_| ui.add(grid, Spec::label("cell"))).collect();
    render(&mut ui);
    let columns = cells.iter().filter(|&&c| ui.frame(c).y == ui.frame(cells[0]).y).count();
    assert!(columns > 1 && columns < 5, "{columns}");
    assert_eq!(ui.frame(cells[columns]).x, ui.frame(cells[0]).x);
    assert!(ui.frame(cells[columns]).y > ui.frame(cells[0]).y);
}

#[test]
fn a_row_scrolls_sideways() {
    let mut ui = ui();
    let strip = ui.add(ROOT, Spec::new("list").row().scroll());
    let cells: Vec<_> = (0..20).map(|_| ui.add(strip, Spec::item("wide cell"))).collect();
    render(&mut ui);
    let before = ui.frame(cells[0]).x;
    let (x, y) = (10, ui.frame(cells[0]).y + 2);
    ui.pointer(x, y);
    ui.wheel_by(80, false);
    ui.animate(0);
    render(&mut ui);
    assert_eq!(ui.frame(cells[0]).x, before - 80);
}

#[test]
fn a_dropdown_and_a_spinbox_change_their_value() {
    let mut ui = ui();
    let dropdown = ui.add_dropdown(ROOT, &["Small", "Large"], 0);
    let spinbox = ui.add_spinbox(ROOT, 5, 0, 10, 4);
    render(&mut ui);
    assert_eq!(click(&mut ui, dropdown), Some(Response::Clicked(dropdown)));
    ui.focus(dropdown);
    assert_eq!(ui.key(Key::Down, false), Some(Response::Changed(dropdown)));
    assert_eq!(ui.chosen(dropdown), Some(1));
    assert_eq!(ui.key(Key::Down, false), None);
    let more = ui.children(spinbox)[2];
    assert_eq!(click(&mut ui, more), Some(Response::Changed(spinbox)));
    assert_eq!(click(&mut ui, more), Some(Response::Changed(spinbox)));
    assert_eq!(ui.level(spinbox), 10);
    assert_eq!(click(&mut ui, more), None);
    ui.focus(spinbox);
    assert_eq!(ui.key(Key::Left, false), Some(Response::Changed(spinbox)));
    assert_eq!(ui.level(spinbox), 6);
}

#[test]
fn a_dragged_item_is_dropped_on_a_target() {
    let mut ui = ui();
    let source = ui.add(ROOT, Spec::item("file").draggable());
    let target = ui.add(ROOT, Spec::item("folder").drop_target());
    let other = ui.add(ROOT, Spec::item("other"));
    render(&mut ui);
    let (from, to) = (middle(&ui, source), middle(&ui, target));
    ui.press(from.0, from.1);
    ui.pointer(to.0, to.1);
    assert!(ui.is_carrying() && ui.has_class(target, "drop-target"));
    assert_eq!(ui.release(), Some(Response::Dropped(source, target)));
    assert!(!ui.has_class(target, "drop-target") && !ui.has_class(source, "dragging"));
    let nowhere = middle(&ui, other);
    ui.press(from.0, from.1);
    ui.pointer(nowhere.0, nowhere.1);
    assert_eq!(ui.release(), None);
    ui.press(from.0, from.1);
    ui.pointer(to.0, to.1);
    ui.key(Key::Escape, false);
    assert_eq!(ui.release(), None);
    ui.press(from.0, from.1);
    ui.pointer(from.0 + 2, from.1);
    assert_eq!(ui.release(), Some(Response::Selected(source)));
}

#[test]
fn the_tree_is_described_for_assistive_programs() {
    let mut ui = ui();
    let toolbar = ui.add_toolbar(ROOT);
    ui.add_tool(toolbar, &nook_ui::icons::NEW, "New document");
    ui.add_checkbox(ROOT, "Wrap lines", true);
    let secret = ui.add(ROOT, Spec::entry("hunter2").masked().placeholder("Password"));
    render(&mut ui);
    let told = ui.describe();
    let named = |kind| told.iter().find(|a| a.kind == kind).unwrap();
    assert_eq!(named(Kind::Button).name, "New document");
    assert_eq!(named(Kind::CheckBox).name, "Wrap lines");
    assert!(named(Kind::CheckBox).is_checked);
    assert_eq!(named(Kind::Password).id, secret);
    assert_eq!(named(Kind::Password).name, "Password");
    assert_eq!(named(Kind::Password).value, "");
}
