use alloc::string::String;

use hxdraw::{Image, ImageMut, Rect};
use hximage::{Bitmap, ImageError};

const DIRECTORY: &str = "/usr/share/nook/wallpapers";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    pub id: &'static str,
    pub name: &'static str,
    pub origin: &'static str,
}

const fn wallpaper(id: &'static str, name: &'static str, origin: &'static str) -> Wallpaper {
    Wallpaper { id, name, origin }
}

pub const WALLPAPERS: [Wallpaper; 14] = [
    wallpaper("facets", "Facets", "HamixOS"),
    wallpaper("graphite", "Graphite", "HamixOS"),
    wallpaper(
        "snake-river",
        "Snake River",
        "Ansel Adams, The Tetons and the Snake River, 1942",
    ),
    wallpaper(
        "great-wave",
        "Great Wave",
        "Katsushika Hokusai, Under the Wave off Kanagawa, 1831",
    ),
    wallpaper(
        "sierra",
        "Sierra Nevada",
        "Albert Bierstadt, Among the Sierra Nevada, 1868",
    ),
    wallpaper(
        "twilight",
        "Twilight",
        "Frederic Edwin Church, Twilight in the Wilderness, 1860",
    ),
    wallpaper("sunrise", "Sunrise", "Claude Monet, Impression, Sunrise, 1872"),
    wallpaper("earthrise", "Earthrise", "NASA, William Anders, Apollo 8, 1968"),
    wallpaper(
        "dnieper-morning",
        "Dnieper Morning",
        "Arkhip Kuindzhi, Dnieper in the Morning, 1881",
    ),
    wallpaper(
        "lake-george",
        "Lake George",
        "John Frederick Kensett, Lake George, 1869",
    ),
    wallpaper(
        "wilderness",
        "Wilderness",
        "Sanford Robinson Gifford, A Wilderness, 1860",
    ),
    wallpaper(
        "yosemite",
        "Yosemite",
        "Albert Bierstadt, Looking Down Yosemite Valley, 1865",
    ),
    wallpaper(
        "golden-bay",
        "Golden Bay",
        "Sanford Robinson Gifford, Sunset over New York Bay, 1873",
    ),
    wallpaper(
        "shrewsbury",
        "Shrewsbury River",
        "John Frederick Kensett, View of the Shrewsbury River, 1859",
    ),
];

impl Wallpaper {
    pub fn named(name: &str) -> Option<Self> {
        WALLPAPERS.into_iter().find(|w| w.id.eq_ignore_ascii_case(name))
    }

    pub fn path(self) -> String {
        alloc::format!("{DIRECTORY}/{}.jpg", self.id)
    }

    pub fn preview_path(self) -> String {
        alloc::format!("{DIRECTORY}/previews/{}.jpg", self.id)
    }
}

fn covering(picture: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let (width, height) = (u64::from(picture.0.max(1)), u64::from(picture.1.max(1)));
    let (wide, high) = (u64::from(room.0), u64::from(room.1));
    if wide * height >= high * width {
        (room.0, (height * wide).div_ceil(width) as u32)
    } else {
        ((width * high).div_ceil(height) as u32, room.1)
    }
}

pub fn cover(target: &mut ImageMut, picture: &Bitmap) -> Result<(), ImageError> {
    let room = target.bounds();
    if room.is_empty() {
        return Ok(());
    }
    let (width, height) = covering((picture.width, picture.height), (room.width, room.height));
    let scaled = picture.resized(width, height)?;
    let source = Image::new(&scaled.pixels, width, height, width as usize).map_err(|_| ImageError::Malformed)?;
    let (left, top) = ((width - room.width) / 2, (height - room.height) / 2);
    target.copy(
        &source,
        Rect::new(left as i32, top as i32, room.width, room.height),
        0,
        0,
    );
    Ok(())
}
