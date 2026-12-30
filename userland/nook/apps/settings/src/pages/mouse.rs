use alloc::string::String;
use alloc::vec::Vec;

use hxproto::window::Pointing;
use hxrt::println;
use nook_ui::app::{SPEEDS, chosen_pointing, save_pointing};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows::{self, Level};

const SPEED_STEP: u32 = 5;
const SAVE_AFTER_NS: u64 = 250_000_000;
const TRIAL_LINES: usize = 40;

pub struct MousePage {
    pointing: Pointing,
    unsaved: Option<u64>,
    levels: [(Level, Speed); 4],
    switches: [(NodeId, Choice); 5],
    hands: Vec<NodeId>,
    trial: NodeId,
}

#[derive(Clone, Copy)]
enum Speed {
    Pointer,
    Wheel,
    Touchpad,
    Scroll,
}

#[derive(Clone, Copy)]
enum Choice {
    WheelGlides,
    WheelReversed,
    TapsClick,
    ScrollNatural,
    ScrollCoasts,
}

const fn speed_of(pointing: &mut Pointing, speed: Speed) -> &mut u16 {
    match speed {
        Speed::Pointer => &mut pointing.pointer_speed,
        Speed::Wheel => &mut pointing.wheel_speed,
        Speed::Touchpad => &mut pointing.touchpad_speed,
        Speed::Scroll => &mut pointing.scroll_speed,
    }
}

const fn choice_of(pointing: &mut Pointing, choice: Choice) -> &mut bool {
    match choice {
        Choice::WheelGlides => &mut pointing.wheel_glides,
        Choice::WheelReversed => &mut pointing.is_wheel_reversed,
        Choice::TapsClick => &mut pointing.taps_click,
        Choice::ScrollNatural => &mut pointing.is_scroll_natural,
        Choice::ScrollCoasts => &mut pointing.scroll_coasts,
    }
}

impl MousePage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let mut pointing = chosen_pointing();
        let limits = (u32::from(*SPEEDS.start()), u32::from(*SPEEDS.end()));
        let mut level = |ui: &mut Ui, rows: NodeId, text: &str, speed: Speed| {
            let level = rows::level(ui, rows, text, limits, "%");
            level.show(ui, u32::from(*speed_of(&mut pointing, speed)));
            (level, speed)
        };
        let mouse = rows::section(ui, page, "Mouse");
        let pointer = level(ui, mouse, "Pointer speed", Speed::Pointer);
        let wheel = level(ui, mouse, "Scroll speed", Speed::Wheel);
        let is_left = usize::from(chosen_pointing().is_left_handed);
        let hands = rows::choice(ui, mouse, "Main button", &["Left", "Right"], Some(is_left));
        let mut pointing = chosen_pointing();
        let mut switch = |ui: &mut Ui, rows: NodeId, text: &str, hint: &str, choice: Choice| {
            let is_on = *choice_of(&mut pointing, choice);
            (rows::switch(ui, rows, text, hint, is_on), choice)
        };
        let glides = switch(
            ui,
            mouse,
            "Smooth wheel",
            "Glide between the steps",
            Choice::WheelGlides,
        );
        let reversed = switch(ui, mouse, "Reverse the wheel", "", Choice::WheelReversed);
        let touchpad = rows::section(ui, page, "Touchpad");
        let limits_of = |ui: &mut Ui, text: &str, speed: Speed| {
            let level = rows::level(ui, touchpad, text, limits, "%");
            level.show(ui, u32::from(*speed_of(&mut chosen_pointing(), speed)));
            (level, speed)
        };
        let finger = limits_of(ui, "Pointer speed", Speed::Touchpad);
        let scroll = limits_of(ui, "Scroll speed", Speed::Scroll);
        let natural = switch(
            ui,
            touchpad,
            "Natural scrolling",
            "The page follows your fingers",
            Choice::ScrollNatural,
        );
        let coasts = switch(
            ui,
            touchpad,
            "Inertia",
            "The page keeps moving after a flick",
            Choice::ScrollCoasts,
        );
        let taps = switch(
            ui,
            touchpad,
            "Tap to click",
            "Two fingers for the menu",
            Choice::TapsClick,
        );
        ui.add(page, Spec::label("Try it here").class("section-title"));
        let trial = ui.add(page, Spec::new("list").class("scroll-trial").scroll());
        for line in 1..=TRIAL_LINES {
            ui.add(trial, Spec::label(&alloc::format!("Line {line}")).class("trial-line"));
        }
        Self {
            pointing: chosen_pointing(),
            unsaved: None,
            levels: [pointer, wheel, finger, scroll],
            switches: [glides, reversed, natural, coasts, taps],
            hands,
            trial,
        }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let nodes = [
            ("scroll trial", self.trial),
            ("natural scrolling", self.switches[2].0),
            ("scroll speed", self.levels[1].0.slider),
        ];
        nodes.map(|(name, node)| (String::from(name), node)).into()
    }

    pub fn is_waiting(&self) -> bool {
        self.unsaved.is_some()
    }

    pub fn save_when_still(&mut self) {
        let now = hxrt::time::monotonic_ns();
        if self.unsaved.is_some_and(|at| now.saturating_sub(at) >= SAVE_AFTER_NS) {
            self.save();
        }
    }

    pub fn save(&mut self) {
        if self.unsaved.take().is_none() {
            return;
        }
        match save_pointing(&self.pointing) {
            Ok(()) => println!("nook-settings: mouse and touchpad saved"),
            Err(e) => println!("nook-settings: cannot save the mouse and touchpad: {e:?}"),
        }
    }

    pub fn respond(&mut self, ui: &mut Ui, response: Response) -> bool {
        match response {
            Response::Changed(id) => {
                let Some((level, speed)) = self.levels.iter().find(|(level, _)| level.slider == id) else {
                    return false;
                };
                let percent = level.read(ui, SPEED_STEP).min(u32::from(*SPEEDS.end()));
                *speed_of(&mut self.pointing, *speed) = percent as u16;
            }
            Response::Toggled(id, on) => {
                if let Some((_, choice)) = self.switches.iter().find(|(switch, _)| *switch == id) {
                    *choice_of(&mut self.pointing, *choice) = on;
                } else if let Some(hand) = self.hands.iter().position(|&hand| hand == id) {
                    self.pointing.is_left_handed = hand == 1;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        self.unsaved = Some(hxrt::time::monotonic_ns());
        true
    }
}
