use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use hxdraw::Color;

use crate::theme::Theme;

const SYSTEM_CONFIG: &str = "/etc/nook.conf";
const USER_CONFIG: &str = ".config/nook.conf";
const THEMES: &str = "/usr/share/nook/themes";
const DEFAULT_THEME: &str = "Nook-Walnut";
const STYLE: &str = "nook.css";
const MANIFEST: &str = "theme.conf";
const MAX_IMPORTS: usize = 4;

type Colours = BTreeMap<String, Color>;

fn setting(text: &str, key: &str) -> Option<String> {
    let pairs = text.lines().filter_map(|line| line.split_once('='));
    pairs
        .map(|(name, value)| (name.trim(), value.trim()))
        .find(|(name, value)| *name == key && !value.is_empty() && !value.contains('/'))
        .map(|(_, value)| value.into())
}

fn colour(digits: &str) -> Option<Color> {
    let is_plain = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    let value = u32::from_str_radix(digits, 16).ok().filter(|_| is_plain)?;
    Some(Color(0xff00_0000 | value))
}

fn accent(list: &str, wanted: Option<&str>) -> Option<Color> {
    let known = || {
        list.split_whitespace()
            .filter_map(|entry| entry.split_once(':'))
            .filter_map(|(name, digits)| Some((name, colour(digits)?)))
    };
    known()
        .find(|(name, _)| Some(*name) == wanted)
        .or_else(|| known().next())
        .map(|(_, accent)| accent)
}

fn collect(style: &str, colours: &mut Colours) {
    for line in style.lines() {
        let named = line.trim().strip_prefix("--").and_then(|l| l.split_once(':'));
        let Some((name, value)) = named else {
            continue;
        };
        let value = value.trim().trim_end_matches(';').strip_prefix('#');
        if let Some(value) = value.and_then(colour) {
            colours.insert(name.trim().into(), value);
        }
    }
}

fn imported(style: &str) -> Option<&str> {
    let named = style.lines().find_map(|l| l.trim().strip_prefix("@import"))?;
    let path = named.trim().trim_end_matches(';').trim_matches('"');
    let parts = Path::new(path).components();
    let is_near = parts
        .enumerate()
        .all(|(index, part)| matches!(part, Component::Normal(_)) || index == 0 && part == Component::ParentDir);
    is_near.then_some(path)
}

fn theme_colours(read: &impl Fn(&Path) -> Option<String>, folder: &Path) -> Colours {
    let mut styles = Vec::new();
    let mut next = Some(folder.join(STYLE));
    while let Some(path) = next.take().filter(|_| styles.len() < MAX_IMPORTS) {
        let Some(style) = read(&path) else {
            break;
        };
        next = imported(&style).and_then(|other| Some(path.parent()?.join(other)));
        styles.push(style);
    }
    let mut colours = Colours::new();
    for style in styles.iter().rev() {
        collect(style, &mut colours);
    }
    colours
}

fn look(read: &impl Fn(&Path) -> Option<String>, home: Option<&Path>) -> Theme {
    let own = home.and_then(|h| read(&h.join(USER_CONFIG))).unwrap_or_default();
    let config = format!("{own}\n{}", read(Path::new(SYSTEM_CONFIG)).unwrap_or_default());
    let name = setting(&config, "theme").unwrap_or_else(|| DEFAULT_THEME.into());
    let folder = Path::new(THEMES).join(name);
    let manifest = read(&folder.join(MANIFEST)).unwrap_or_default();
    let base = match setting(&manifest, "kind").as_deref() {
        Some("light") => Theme::LIGHT,
        _ => Theme::DARK,
    };
    let colours = theme_colours(read, &folder);
    let named = |name: &str, usual: Color| colours.get(name).copied().unwrap_or(usual);
    let accents = setting(&manifest, "accents").unwrap_or_default();
    let chosen = accent(&accents, setting(&config, "accent").as_deref());
    Theme {
        strip: named("window", base.strip),
        bar: named("view", base.bar),
        popover: named("popover", base.popover),
        text: named("text", base.text),
        muted: named("muted", base.muted),
        disabled: named("disabled-text", base.disabled),
        edge: named("edge-soft", base.edge),
        ..base
    }
    .with_accent(chosen.unwrap_or_else(|| named("accent", base.accent)))
}

pub fn hamixos_look() -> Theme {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    look(&|path| std::fs::read_to_string(path).ok(), home.as_deref())
}

#[cfg(test)]
mod tests {
    use super::{Path, look};
    use crate::theme::Theme;
    use hxdraw::Color;

    fn read(user: &'static str) -> impl Fn(&Path) -> Option<String> {
        move |path| {
            let text = match path.to_str()? {
                "/home/ada/.config/nook.conf" => user,
                "/etc/nook.conf" => "theme = Nook-Dark\n",
                "/usr/share/nook/themes/Nook/theme.conf" => {
                    include_str!("../../../userland/nook/themes/Nook/theme.conf")
                }
                "/usr/share/nook/themes/Nook/nook.css" => include_str!("../../../userland/nook/themes/Nook/nook.css"),
                "/usr/share/nook/themes/Nook-Dark/theme.conf" => {
                    include_str!("../../../userland/nook/themes/Nook-Dark/theme.conf")
                }
                "/usr/share/nook/themes/Nook-Dark/../Nook/nook.css" => {
                    include_str!("../../../userland/nook/themes/Nook/nook.css")
                }
                "/usr/share/nook/themes/Nook-Dark/nook.css" => {
                    include_str!("../../../userland/nook/themes/Nook-Dark/nook.css")
                }
                "/usr/share/nook/themes/Sea/nook.css" => "@import \"/etc/passwd\";\n:root {\n  --window: #102030;\n}",
                _ => return None,
            };
            Some(text.into())
        }
    }

    fn seen(user: &'static str) -> Theme {
        look(&read(user), Some(Path::new("/home/ada")))
    }

    #[test]
    fn the_window_takes_the_theme_and_the_accent_of_the_system() {
        let plain = seen("");
        assert!(plain.is_dark);
        assert_eq!((plain.strip, plain.text), (Color(0xff25_2523), Color(0xfff2_f2ee)));
        assert_eq!(plain.accent, Color(0xff8e_95a0));
        assert_eq!(seen("accent = Violet").accent, Color(0xffa4_7fe0));
        let light = seen("theme = Nook\naccent = Green");
        assert!(!light.is_dark);
        assert_eq!((light.strip, light.accent), (Color(0xffd9_d9d5), Color(0xff2e_8b57)));
    }

    #[test]
    fn a_strange_theme_changes_only_what_it_names() {
        let sea = seen("theme = Sea\naccent = Pink");
        assert_eq!((sea.strip, sea.bar), (Color(0xff10_2030), Theme::DARK.bar));
        assert_eq!(sea.accent, Theme::DARK.accent);
        assert_eq!(seen("theme = ../../etc").strip, seen("").strip);
    }
}
