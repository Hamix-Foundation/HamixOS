use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::Color;
use nook_ui::app::{FileError, config_value, home_directory, list_dir, read_bytes, save_settings};
use nook_ui::colors::{hex_of, readable};
use nook_ui::style::Fill;
use nook_ui::{Face, Style, value};

const BACKGROUND_KEY: &str = "terminal-background";
const TEXT_KEY: &str = "terminal-text";
const FONT_KEY: &str = "terminal-font";
const FONT_SIZE_KEY: &str = "terminal-font-size";
const OF_THEME: &str = "theme";
const FONT_DIRECTORIES: [&str; 3] = ["/usr/share/fonts", "/usr/share/fonts/noto", "/usr/local/share/fonts"];
const USER_FONTS: &str = ".local/share/fonts";
const TEXT_CONTRAST: u32 = 110;
const REGULAR: &str = "-Regular";
pub const DEFAULT_FONT: &str = "Noto Sans Mono";
pub const BITMAP_FONT: &str = "Terminus";
pub const SIZES: (u32, u32) = (9, 32);
pub const DEFAULT_SIZE: u32 = 14;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Looks {
    pub background: Option<Color>,
    pub text: Option<Color>,
    pub font: String,
    pub size: u32,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            background: None,
            text: None,
            font: String::from(DEFAULT_FONT),
            size: DEFAULT_SIZE,
        }
    }
}

impl Looks {
    pub fn saved() -> Self {
        let color = |key| config_value(key).and_then(|digits| value::hex(&digits).filter(|c| c.is_opaque()));
        let size = config_value(FONT_SIZE_KEY).and_then(|text| text.parse::<u32>().ok());
        Self {
            background: color(BACKGROUND_KEY),
            text: color(TEXT_KEY),
            font: config_value(FONT_KEY).unwrap_or_else(|| String::from(DEFAULT_FONT)),
            size: size.unwrap_or(DEFAULT_SIZE).clamp(SIZES.0, SIZES.1),
        }
    }

    pub fn save(&self) -> Result<(), FileError> {
        let color = |chosen: Option<Color>| chosen.map_or_else(|| String::from(OF_THEME), hex_of);
        save_settings(&[
            (BACKGROUND_KEY, color(self.background)),
            (TEXT_KEY, color(self.text)),
            (FONT_KEY, self.font.clone()),
            (FONT_SIZE_KEY, alloc::format!("{}", self.size)),
        ])
    }
}

impl Looks {
    pub fn dress(&self, style: &Style) -> Style {
        let mut style = style.clone();
        (style.font_size, style.mono, style.bold) = (self.size, true, false);
        let ground = self.background.unwrap_or_else(|| background_of(&style));
        style.fill = Fill::Solid(ground);
        style.color = self
            .text
            .unwrap_or_else(|| readable(style.color, ground, TEXT_CONTRAST));
        style
    }
}

pub fn background_of(style: &Style) -> Color {
    match style.fill {
        Fill::Solid(color) => color,
        _ => Color::WHITE,
    }
}

struct Font {
    name: String,
    bytes: &'static [u8],
}

pub struct FontShelf(Vec<Font>);

fn name_of(file: &str) -> Option<String> {
    let stem = file.strip_suffix(".ttf")?;
    let stem = match stem.strip_suffix(REGULAR) {
        Some(family) => family,
        None if stem.contains('-') => return None,
        None => stem,
    };
    let mut name = String::new();
    let mut before = ' ';
    for c in stem.chars() {
        if c.is_uppercase() && before.is_lowercase() {
            name.push(' ');
        }
        name.push(if c == '_' { ' ' } else { c });
        before = c;
    }
    Some(name)
}

impl FontShelf {
    pub fn fill() -> Self {
        let own = home_directory().map(|home| alloc::format!("{home}/{USER_FONTS}"));
        let directories = FONT_DIRECTORIES.map(String::from).into_iter().chain(own);
        let mut fonts: Vec<Font> = Vec::new();
        for directory in directories {
            for file in list_dir(&directory) {
                let Some(name) = name_of(&file).filter(|name| fonts.iter().all(|font| font.name != *name)) else {
                    continue;
                };
                let Some(bytes) = read_bytes(&alloc::format!("{directory}/{file}")) else {
                    continue;
                };
                if Face::is_fixed(&bytes) {
                    fonts.push(Font {
                        name,
                        bytes: bytes.leak(),
                    });
                }
            }
        }
        fonts.sort_by(|a, b| a.name.cmp(&b.name));
        Self(fonts)
    }

    pub fn names(&self) -> Vec<&str> {
        let vector = self.0.iter().map(|font| font.name.as_str());
        vector.chain([BITMAP_FONT]).collect()
    }

    pub fn face(&self, name: &str) -> Option<Face> {
        if name == BITMAP_FONT {
            return None;
        }
        let named = |name: &str| self.0.iter().find(|font| font.name == name);
        Face::parse(named(name).or_else(|| named(DEFAULT_FONT))?.bytes)
    }
}
