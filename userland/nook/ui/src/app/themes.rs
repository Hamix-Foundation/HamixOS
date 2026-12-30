use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::{Color, ImageMut};
use hximage::Bitmap;

use super::files::{THEMES, config_value, list_dir, read_bytes, read_file, setting};
use crate::icons;
use crate::theme::Theme;
use crate::value;
use crate::wallpaper::{WALLPAPERS, Wallpaper, cover};
use crate::{DEFAULT_THEME, DEFAULT_THEME_NAME};

const THEME_FILE: &str = "nook.css";
const MANIFEST: &str = "theme.conf";
const PREVIEW: &str = "preview.svg";
const ICONS: &str = "icons";
pub const ACCENT_KEY: &str = "accent";
const SVG_SUFFIX: &str = ".svg";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accent {
    pub name: String,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub theme: String,
    pub accent: Option<Accent>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub dark: bool,
    pub wallpaper: Option<String>,
    pub accents: Vec<Accent>,
}

fn parse_accents(list: &str) -> Vec<Accent> {
    list.split_whitespace()
        .filter_map(|entry| {
            let (name, digits) = entry.split_once(':')?;
            let color = value::hex(digits).filter(|c| c.is_opaque())?;
            Some(Accent {
                name: String::from(name),
                color,
            })
        })
        .collect()
}

pub fn theme_name() -> String {
    config_value("theme").unwrap_or_else(|| String::from(DEFAULT_THEME_NAME))
}

pub fn theme_info(id: &str) -> ThemeInfo {
    let manifest = read_file(&alloc::format!("{THEMES}/{id}/{MANIFEST}")).unwrap_or_default();
    let field = |key: &str| setting(&manifest, key);
    ThemeInfo {
        id: String::from(id),
        name: field("name").unwrap_or_else(|| String::from(id)),
        description: field("description").unwrap_or_default(),
        author: field("author").unwrap_or_default(),
        dark: field("kind").as_deref() == Some("dark"),
        wallpaper: field("wallpaper"),
        accents: field("accents").map_or_else(Vec::new, |list| parse_accents(&list)),
    }
}

pub fn current_look() -> Look {
    let theme = theme_name();
    let accents = theme_info(&theme).accents;
    let chosen = config_value(ACCENT_KEY).and_then(|name| accents.iter().find(|a| a.name == name).cloned());
    Look {
        accent: chosen.or_else(|| accents.into_iter().next()),
        theme,
    }
}

pub fn installed_themes() -> Vec<ThemeInfo> {
    let mut ids: Vec<String> = list_dir(THEMES)
        .into_iter()
        .filter(|id| read_file(&alloc::format!("{THEMES}/{id}/{THEME_FILE}")).is_some())
        .collect();
    ids.sort();
    ids.iter().map(|id| theme_info(id)).collect()
}

pub fn theme_preview(id: &str) -> Option<String> {
    read_file(&alloc::format!("{THEMES}/{id}/{PREVIEW}"))
}

pub fn chosen_wallpaper() -> Wallpaper {
    let own = config_value("wallpaper").and_then(|name| Wallpaper::named(&name));
    let of_theme = || {
        theme_info(&theme_name())
            .wallpaper
            .and_then(|name| Wallpaper::named(&name))
    };
    own.or_else(of_theme).unwrap_or(WALLPAPERS[0])
}

pub fn wallpaper_pixels(wallpaper: Wallpaper, width: u32, height: u32) -> Vec<u32> {
    let mut pixels = alloc::vec![Color::BLACK.0; width as usize * height as usize];
    let picture = read_bytes(&wallpaper.path()).and_then(|bytes| hximage::decode(&bytes).ok());
    let image = ImageMut::new(&mut pixels, width, height, width as usize);
    let is_shown = match (picture, image) {
        (Some(picture), Ok(mut image)) => cover(&mut image, &picture).is_ok(),
        _ => false,
    };
    if !is_shown {
        hxrt::println!("nook-ui: cannot show the wallpaper {}", wallpaper.id);
    }
    pixels
}

pub fn wallpaper_preview(wallpaper: Wallpaper) -> Option<Bitmap> {
    hximage::decode(&read_bytes(&wallpaper.preview_path())?).ok()
}

fn add_icon_overrides(theme: &mut Theme, directory: &str) {
    for file in list_dir(directory) {
        let Some(name) = file.strip_suffix(SVG_SUFFIX) else {
            continue;
        };
        if icons::builtin(name).is_none() {
            continue;
        }
        if let Some(svg) = read_file(&alloc::format!("{directory}/{file}")) {
            theme.add_icon(name, svg);
        }
    }
}

pub fn load_theme(look: &Look) -> Theme {
    let directory = alloc::format!("{THEMES}/{}", look.theme);
    let path = alloc::format!("{directory}/{THEME_FILE}");
    let mut theme = Theme::load(&path, &mut |p| read_file(p)).unwrap_or_else(|_| Theme::parse(DEFAULT_THEME));
    if let Some(accent) = &look.accent {
        theme.set_accent(accent.color);
    }
    add_icon_overrides(&mut theme, &alloc::format!("{directory}/{ICONS}"));
    theme
}
