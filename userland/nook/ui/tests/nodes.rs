use hxdraw::{ImageMut, Rect};
use nook_ui::{DEFAULT_THEME, Face, Fonts, ROOT, Response, Spec, Theme, Ui};

fn ui() -> Ui {
    let sans: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSans-Regular.ttf");
    let mono: &'static [u8] = include_bytes!("../../../font/fonts/noto/NotoSansMono-Regular.ttf");
    let fonts = Fonts::new(Face::parse(sans), None, Face::parse(mono)).unwrap();
    Ui::new(Theme::parse(DEFAULT_THEME), fonts, Spec::new("window"))
}

fn render(ui: &mut Ui) {
    let mut pixels = vec![0u32; 200 * 200];
    let mut image = ImageMut::new(&mut pixels, 200, 200, 200).unwrap();
    ui.render(&mut image, Rect::sized(200, 200));
}

#[test]
fn rebuilding_a_list_does_not_keep_the_old_nodes() {
    let mut ui = ui();
    let list = ui.add(ROOT, Spec::new("list").scroll().grow(1));
    for _ in 0..100 {
        ui.remove_children(list);
        for name in ["a", "b", "c"] {
            let row = ui.add(list, Spec::new("box").row());
            ui.add(row, Spec::label(name));
        }
        render(&mut ui);
    }
    assert_eq!(ui.node_count(), 8);
}

#[test]
fn an_identifier_of_a_removed_node_touches_nothing() {
    let mut ui = ui();
    let group = ui.add(ROOT, Spec::new("box"));
    let old = ui.add(group, Spec::button("old"));
    ui.focus(old);
    render(&mut ui);
    ui.remove_children(group);
    let new = ui.add(group, Spec::button("new"));
    assert_ne!(old, new);
    assert!(!ui.exists(old));
    assert_eq!(ui.focused(), None);
    ui.set_text(old, "changed");
    ui.set_hidden(old, true);
    ui.set_checked(old, true);
    ui.set_disabled(old, true);
    ui.set_level(old, 3);
    ui.remove_children(old);
    assert_eq!(ui.text(new), "new");
    assert_eq!(ui.text(old), "");
    let orphan = ui.add(old, Spec::label("nowhere"));
    assert!(!ui.exists(orphan));
    render(&mut ui);
    let frame = ui.frame(new);
    ui.press(frame.x + 1, frame.y + 1);
    assert_eq!(ui.release(), Some(Response::Clicked(new)));
}
