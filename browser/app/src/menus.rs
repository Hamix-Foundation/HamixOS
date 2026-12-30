use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use nook_browser_core::{Action, Icon as Picture, Row, Task};
use nook_ui::app::{Menu, MenuItem};
use nook_ui::icons::{self, Icon};

const LONGEST_LABEL: usize = 40;

macro_rules! picture {
    ($constant:ident, $name:literal) => {
        pub const $constant: Icon = Icon {
            name: Cow::Borrowed(concat!("nook-browser-", $name)),
            svg: Cow::Borrowed(include_str!(concat!("../data/icons/", $name, ".svg"))),
        };
    };
}

picture!(STAR, "star");
picture!(STAR_FILLED, "star-filled");
picture!(LOCK, "lock");
picture!(WARNING, "warning");
picture!(DOWNLOAD, "download");
picture!(FIND_PREVIOUS, "find-previous");

const fn icon_of(picture: Picture) -> Option<Icon> {
    Some(match picture {
        Picture::Back => icons::BACK,
        Picture::Forward => icons::FORWARD,
        Picture::Reload => icons::REFRESH,
        Picture::Close => icons::CLOSE,
        Picture::Plus => icons::NEW,
        Picture::Star => STAR,
        Picture::Search => icons::SEARCH,
        Picture::Clock => icons::CLOCK,
        Picture::File | Picture::Page => icons::DOCUMENT,
        Picture::Down => DOWNLOAD,
        _ => return None,
    })
}

fn shortened(label: &str) -> String {
    match label.chars().count() > LONGEST_LABEL {
        true => label.chars().take(LONGEST_LABEL - 1).chain(['…']).collect(),
        false => label.into(),
    }
}

pub fn items(rows: Vec<Row<Task>>, tasks: &mut Vec<Task>) -> Vec<MenuItem> {
    rows.into_iter()
        .map(|row| {
            let label = shortened(&row.label);
            match row.action {
                Action::Line => MenuItem::Separator,
                Action::Open(rows) => MenuItem::Submenu(Menu {
                    title: label,
                    items: items(rows, tasks),
                }),
                Action::Do(task) => {
                    let command = tasks.len() as u32;
                    tasks.push(task);
                    let item = MenuItem::action(&label, command).hint(row.hint).enabled(row.is_enabled);
                    match (row.is_checked, row.icon.and_then(icon_of)) {
                        (Some(is_checked), _) => item.checked(is_checked),
                        (None, Some(icon)) => item.icon(&icon),
                        (None, None) => item,
                    }
                }
            }
        })
        .collect()
}
