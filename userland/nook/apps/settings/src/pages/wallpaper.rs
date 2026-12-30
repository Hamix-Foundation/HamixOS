use alloc::vec::Vec;

use hxdraw::{Image, ImageMut, Rect};
use hximage::Bitmap;
use nook_ui::app::{chosen_wallpaper, wallpaper_preview};
use nook_ui::wallpaper::{WALLPAPERS, Wallpaper};
use nook_ui::{NodeId, Role, Spec, Ui};

use super::rows;

const COLUMNS: usize = 4;

pub struct WallpaperCard {
    pub card: NodeId,
    thumb: NodeId,
    pub wallpaper: Wallpaper,
    preview: Option<Bitmap>,
}

pub struct Wallpapers {
    pub cards: Vec<WallpaperCard>,
}

impl Wallpapers {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let chosen = chosen_wallpaper();
        let mut cards = Vec::new();
        rows::grid(ui, page, "wallpapers", COLUMNS, WALLPAPERS, |ui, row, wallpaper| {
            let spec = Spec::new("card").role(Role::Item).checked(wallpaper == chosen);
            let card = ui.add(row, spec.tooltip(wallpaper.origin).grow(1));
            let thumb = ui.add(card, Spec::new("box").class("thumb"));
            ui.add(card, Spec::label(wallpaper.name));
            cards.push(WallpaperCard {
                card,
                thumb,
                wallpaper,
                preview: wallpaper_preview(wallpaper),
            });
        });
        Self { cards }
    }

    pub fn paint_thumbnails(&self, image: &mut ImageMut, ui: &Ui) {
        for card in &self.cards {
            let frame = ui.frame(card.thumb);
            let (width, height) = (frame.width.saturating_sub(2), frame.height.saturating_sub(2));
            let Some(Ok(small)) = card.preview.as_ref().map(|preview| preview.resized(width, height)) else {
                continue;
            };
            if let Ok(source) = Image::new(&small.pixels, width, height, width as usize) {
                image.copy(&source, Rect::sized(width, height), frame.x + 1, frame.y + 1);
            }
        }
    }
}
