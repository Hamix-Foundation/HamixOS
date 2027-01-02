use nook_ui::panel::{Edge, Item, MOST_ITEMS, Panel, Size};

fn names(panel: &Panel) -> Vec<String> {
    panel.items().iter().map(|item| item.name().into_owned()).collect()
}

#[test]
fn the_usual_panel_survives_saving() {
    let usual = Panel::default();
    assert_eq!(Panel::parse(&usual.text()), usual);
    assert_eq!(Panel::parse(""), usual);
    assert_eq!(Panel::parse("nonsense separator:nonsense program:"), usual);
}

#[test]
fn every_choice_survives_saving() {
    for item in Panel::parse("program:x").absent() {
        for choice in 0..item.choices().len().max(1) {
            let mut panel = Panel::parse("program:x");
            let chosen = item.with_choice(choice);
            assert_eq!(chosen.choice(), choice);
            assert!(panel.insert(1, chosen.clone()));
            assert_eq!(Panel::parse(&panel.text()).items()[1], chosen);
        }
    }
}

#[test]
fn a_program_with_an_awkward_name_survives_saving() {
    let mut panel = Panel::default();
    assert!(panel.insert(1, Item::program("Моя гра #1 100%.desktop")));
    let text = panel.text();
    assert!(!text.contains(['#', '/', '=']));
    assert!(Panel::parse(&text).items()[1].is_program("Моя гра #1 100%"));
}

#[test]
fn damaged_programs_are_left_out() {
    let panel = Panel::parse("clock program:%zz program:%ff program:a%2fb program:% program:ok");
    assert_eq!(names(&panel), ["Clock", "ok"]);
}

#[test]
fn only_separators_repeat() {
    let panel = Panel::parse("clock clock:other separator:line separator:line program:a program:a");
    assert_eq!(names(&panel), ["Clock", "Separator", "Separator", "a"]);
}

#[test]
fn items_move_and_leave_but_never_all() {
    let mut panel = Panel::parse("applications windows clock");
    assert!(panel.carry(2, 0));
    assert_eq!(names(&panel), ["Clock", "Applications", "Windows"]);
    assert!(!panel.carry(0, 3) && !panel.carry(1, 1));
    assert!(panel.remove(1) && panel.remove(1));
    assert!(!panel.remove(0));
    assert_eq!(names(&panel), ["Clock"]);
}

#[test]
fn a_new_program_stands_after_the_others() {
    let panel = Panel::parse("applications program:a windows clock");
    assert_eq!(panel.usual_place(&Item::program("b")), 2);
    assert_eq!(panel.usual_place(&Item::Session), 4);
    assert_eq!(Panel::parse("clock").usual_place(&Item::program("b")), 0);
}

#[test]
fn the_panel_does_not_grow_without_end() {
    let words = vec!["separator:line"; 4 * MOST_ITEMS].join(" ");
    assert_eq!(Panel::parse(&words).items().len(), MOST_ITEMS);
}

#[test]
fn unknown_edges_and_sizes_are_usual() {
    assert_eq!((Edge::named("top"), Edge::named("middle")), (Edge::Top, Edge::Bottom));
    assert_eq!((Size::named("large"), Size::named("")), (Size::Large, Size::Normal));
}
