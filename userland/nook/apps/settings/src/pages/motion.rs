use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxrt::println;
use nook_ui::app::{AppWindow, MOTIONS, MotionStyle, chosen_motion, save_motion};
use nook_ui::icons::Icon;
use nook_ui::{NodeId, Response, Role, Spec, Ui};

use super::rows;

const TRIAL: u32 = 3;
const COLUMNS: usize = 2;
const PICTURES: [&str; 4] = [
    "<rect x=\"30\" y=\"30\" width=\"36\" height=\"26\" rx=\"2\" opacity=\"0.25\"/>\
     <rect x=\"30\" y=\"21\" width=\"36\" height=\"26\" rx=\"2\" opacity=\"0.45\"/>\
     <rect x=\"30\" y=\"10\" width=\"36\" height=\"26\" rx=\"2\"/>",
    "<rect x=\"40\" y=\"25\" width=\"16\" height=\"12\" rx=\"2\"/>\
     <rect x=\"33\" y=\"19\" width=\"30\" height=\"24\" rx=\"2\" opacity=\"0.45\"/>\
     <rect x=\"25\" y=\"12\" width=\"46\" height=\"38\" rx=\"2\" opacity=\"0.3\"/>",
    "<rect x=\"28\" y=\"11\" width=\"40\" height=\"10\" rx=\"2\"/>\
     <rect x=\"28\" y=\"23\" width=\"40\" height=\"12\" rx=\"2\" opacity=\"0.45\"/>\
     <rect x=\"28\" y=\"37\" width=\"40\" height=\"14\" rx=\"2\" opacity=\"0.25\"/>",
    "<rect x=\"28\" y=\"16\" width=\"40\" height=\"30\" rx=\"2\"/>",
];

pub struct MotionPage {
    cards: Vec<(NodeId, MotionStyle)>,
    trial: NodeId,
}

fn picture(style: &MotionStyle, shapes: &str) -> Icon {
    Icon {
        name: Cow::Owned(format!("motion-{}", style.id)),
        svg: Cow::Owned(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 -17 96 96\" fill=\"currentColor\">{shapes}</svg>"
        )),
    }
}

impl MotionPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let chosen = chosen_motion();
        let mut cards = Vec::new();
        let styles = MOTIONS.into_iter().zip(PICTURES);
        rows::grid(ui, page, "motions", COLUMNS, styles, |ui, row, (style, shapes)| {
            let spec = Spec::new("card").role(Role::Item).checked(style == chosen).grow(1);
            let card = ui.add(row, spec);
            ui.add(card, Spec::image(&picture(&style, shapes)).class("motion-picture"));
            ui.add(card, Spec::label(style.name));
            ui.add(card, Spec::label(style.hint).class("hint"));
            cards.push((card, style));
        });
        let rows = rows::group(ui, page);
        let row = rows::row(
            ui,
            rows,
            "See how it moves",
            "Opens a small window with the chosen style",
        );
        let trial = ui.add(row, Spec::button("Try it"));
        Self { cards, trial }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let cards = self
            .cards
            .iter()
            .map(|(card, style)| (format!("motion {}", style.id), *card));
        cards.chain([(String::from("motion trial"), self.trial)]).collect()
    }

    pub fn respond(&self, window: &mut AppWindow, response: Response) -> bool {
        match response {
            Response::Clicked(id) if id == self.trial => {
                let text = "Close this window to see how it leaves.";
                if let Err(e) = window.message(TRIAL, "Animation", text, &["Close"]) {
                    println!("nook-settings: cannot show the animation: {e:?}");
                }
                true
            }
            Response::Selected(id) => {
                let Some((_, style)) = self.cards.iter().find(|(card, _)| *card == id) else {
                    return false;
                };
                for (card, _) in &self.cards {
                    window.ui().set_checked(*card, *card == id);
                }
                match save_motion(style) {
                    Ok(()) => println!("nook-settings: motion {}", style.id),
                    Err(e) => println!("nook-settings: cannot save the animations: {e:?}"),
                }
                window.refresh_theme();
                true
            }
            _ => false,
        }
    }
}
