use hxdraw::{Path, Transform};
use nook_ui::icons::{self, BUILTIN};
use nook_ui::svg;

const SIZE: u32 = 48;

fn paths(source: &str) -> impl Iterator<Item = &str> {
    source.split(" d=\"").skip(1).filter_map(|rest| rest.split('"').next())
}

#[test]
fn every_builtin_icon_is_understood() {
    for icon in BUILTIN {
        assert!(svg::render(&icon.svg, SIZE).is_ok(), "{}", icon.name);
        for data in paths(&icon.svg) {
            assert!(
                icons::trace(&mut Path::new(Transform::IDENTITY), data).is_some(),
                "{}: {data}",
                icon.name
            );
        }
    }
}

#[test]
fn broken_arcs_are_refused() {
    for data in ["M0 0a5 5 0 2 1 3 3", "M0 0a5 5 0 1", "M0 0a5 3 45 1 1 3 3", "M0 0a5"] {
        assert!(
            icons::trace(&mut Path::new(Transform::IDENTITY), data).is_none(),
            "{data}"
        );
    }
}
