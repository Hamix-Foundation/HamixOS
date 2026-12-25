use alloc::vec::Vec;

use hxdraw::{Color, Image, ImageMut, Rect};
use nook_ui::app::chosen_wallpaper;
use nook_ui::wallpaper::{self, Wallpaper};
use nook_ui::{NodeId, Role, Spec, Ui};

pub const THUMB: (u32, u32) = (88, 52);

pub struct WallpaperCard {
    pub card: NodeId,
    thumb: NodeId,
    pub wallpaper: Wallpaper,
    pixels: Vec<u32>,
}

pub struct Wallpapers {
    pub cards: Vec<WallpaperCard>,
}

fn thumbnail(wallpaper: Wallpaper) -> Vec<u32> {
    let (w, h) = THUMB;
    let mut pixels = alloc::vec![Color::BLACK.0; (w * h) as usize];
    if let Ok(mut image) = ImageMut::new(&mut pixels, w, h, w as usize) {
        wallpaper::paint(&mut image, wallpaper);
    }
    pixels
}

impl Wallpapers {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        ui.add(page, Spec::label("Background").class("section-title"));
        ui.add(page, Spec::label("The picture behind the desktop icons.").class("hint"));
        let cards = ui.add(page, Spec::new("box").class("cards").class("wallpapers").row());
        let chosen = chosen_wallpaper();
        let cards = Wallpaper::ALL
            .iter()
            .map(|&w| {
                let card = ui.add(cards, Spec::new("card").role(Role::Item).checked(w == chosen));
                let thumb = ui.add(card, Spec::new("box").class("thumb"));
                ui.add(card, Spec::label(w.name()));
                WallpaperCard {
                    card,
                    thumb,
                    wallpaper: w,
                    pixels: thumbnail(w),
                }
            })
            .collect();
        Self { cards }
    }

    pub fn paint_thumbnails(&self, image: &mut ImageMut, ui: &Ui) {
        for card in &self.cards {
            let frame = ui.frame(card.thumb);
            let Ok(source) = Image::new(&card.pixels, THUMB.0, THUMB.1, THUMB.0 as usize) else {
                continue;
            };
            let inner = Rect::new(
                frame.x + 1,
                frame.y + 1,
                frame.width.saturating_sub(2),
                frame.height.saturating_sub(2),
            );
            let from = Rect::new(0, 0, inner.width.min(THUMB.0), inner.height.min(THUMB.1));
            image.copy(&source, from, inner.x, inner.y);
        }
    }
}
