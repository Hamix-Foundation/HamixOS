use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{
    ACCENT_KEY, Accent, AppWindow, current_look, installed_themes, save_setting, theme_info, theme_name, theme_preview,
};
use nook_ui::icons::Icon;
use nook_ui::{NodeId, Response, Role, Spec, Ui};

const COLUMNS: usize = 3;

pub struct ThemePage {
    cards: Vec<(NodeId, String)>,
    accent_title: NodeId,
    accent_row: NodeId,
    swatches: Vec<(NodeId, String)>,
}

fn swatch_icon(accent: &Accent) -> Icon {
    let digits = accent.color.0 & 0x00ff_ffff;
    Icon {
        name: Cow::Owned(alloc::format!("accent-{digits:06x}")),
        svg: Cow::Owned(alloc::format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\">\
             <rect x=\"1\" y=\"1\" width=\"22\" height=\"22\" rx=\"3\" fill=\"#{digits:06x}\"/></svg>"
        )),
    }
}

fn preview(ui: &mut Ui, card: NodeId, id: &str, dark: bool) {
    match theme_preview(id) {
        Some(svg) => {
            let icon = Icon {
                name: Cow::Owned(alloc::format!("theme-preview-{id}")),
                svg: Cow::Owned(svg),
            };
            ui.add(card, Spec::image(&icon).class("theme-preview"));
        }
        None => {
            let look = if dark { "dark" } else { "light" };
            let frame = ui.add(card, Spec::new("box").class("preview").class(look));
            let mini = ui.add(frame, Spec::new("box").class("mini").grow(1));
            ui.add(mini, Spec::new("box").class("mini-bar"));
        }
    }
}

impl ThemePage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let current = theme_name();
        ui.add(
            page,
            Spec::label("Colours and shapes of windows, panels and menus.").class("hint"),
        );
        let grid = ui.add(page, Spec::new("box").class("theme-grid"));
        let themes = installed_themes();
        let mut cards = Vec::new();
        for row_themes in themes.chunks(COLUMNS) {
            let row = ui.add(grid, Spec::new("box").class("cards").row());
            for info in row_themes {
                let card = ui.add(
                    row,
                    Spec::new("card").role(Role::Item).checked(info.id == current).grow(1),
                );
                preview(ui, card, &info.id, info.dark);
                ui.add(card, Spec::label(&info.name));
                ui.add(card, Spec::label(&info.description).class("hint").wrap());
                cards.push((card, info.id.clone()));
            }
            for _ in row_themes.len()..COLUMNS {
                ui.add(row, Spec::new("card").class("card-gap").grow(1));
            }
        }
        let accent_title = ui.add(page, Spec::label("Accent colour").class("section-title"));
        let accent_row = ui.add(page, Spec::new("box").class("accents").row());
        let mut built = Self {
            cards,
            accent_title,
            accent_row,
            swatches: Vec::new(),
        };
        built.show_accents(ui);
        built
    }

    fn show_accents(&mut self, ui: &mut Ui) {
        let look = current_look();
        let accents = theme_info(&look.theme).accents;
        ui.remove_children(self.accent_row);
        ui.set_hidden(self.accent_title, accents.is_empty());
        ui.set_hidden(self.accent_row, accents.is_empty());
        self.swatches = accents
            .into_iter()
            .map(|accent| {
                let swatch = Spec::new("swatch")
                    .role(Role::Item)
                    .icon(&swatch_icon(&accent))
                    .tooltip(&accent.name)
                    .checked(look.accent.as_ref() == Some(&accent));
                (ui.add(self.accent_row, swatch), accent.name)
            })
            .collect();
    }

    fn choose_accent(&self, window: &mut AppWindow, chosen: NodeId, name: &str) {
        if let Err(e) = save_setting(ACCENT_KEY, name) {
            println!("nook-settings: cannot save the accent: {e:?}");
            return;
        }
        for (swatch, _) in &self.swatches {
            window.ui().set_checked(*swatch, *swatch == chosen);
        }
        window.refresh_theme();
        println!("nook-settings: accent {name}");
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        self.cards
            .iter()
            .map(|(card, id)| (alloc::format!("theme {id}"), *card))
            .chain(
                self.swatches
                    .iter()
                    .map(|(swatch, name)| (alloc::format!("accent {name}"), *swatch)),
            )
            .collect()
    }

    pub fn respond(&mut self, window: &mut AppWindow, response: Response) -> bool {
        let (Response::Selected(id) | Response::Clicked(id)) = response else {
            return false;
        };
        if let Some((swatch, name)) = self.swatches.iter().find(|(swatch, _)| *swatch == id) {
            self.choose_accent(window, *swatch, name);
            return true;
        }
        let Some((_, name)) = self.cards.iter().find(|(card, _)| *card == id) else {
            return false;
        };
        if *name == theme_name() {
            return true;
        }
        match save_setting("theme", name) {
            Ok(()) => {
                for (card, _) in &self.cards {
                    window.ui().set_checked(*card, *card == id);
                }
                window.refresh_theme();
                println!("nook-settings: theme {name}");
                self.show_accents(window.ui());
            }
            Err(e) => println!("nook-settings: cannot save the theme: {e:?}"),
        }
        true
    }
}
