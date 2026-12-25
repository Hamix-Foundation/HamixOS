#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame};
use nook_ui::{NodeId, Response, Spec, Ui};

hxrt::main!(main);

const WIDTH: u32 = 460;
const HEIGHT: u32 = 520;
const SHADOW_MARGIN: u32 = 24;
const TICK_NS: u64 = 1_000_000_000;
const PRICE_GROWTH_PERCENT: u64 = 115;

struct Upgrade {
    name: &'static str,
    detail: &'static str,
    base_price: u64,
    per_click: u64,
    per_second: u64,
}

const UPGRADES: [Upgrade; 4] = [
    Upgrade {
        name: "Flint",
        detail: "+1 spark per click",
        base_price: 15,
        per_click: 1,
        per_second: 0,
    },
    Upgrade {
        name: "Ember keeper",
        detail: "+1 spark every second",
        base_price: 50,
        per_click: 0,
        per_second: 1,
    },
    Upgrade {
        name: "Bellows",
        detail: "+8 sparks every second",
        base_price: 500,
        per_click: 0,
        per_second: 8,
    },
    Upgrade {
        name: "Forge",
        detail: "+64 sparks every second",
        base_price: 6000,
        per_click: 0,
        per_second: 64,
    },
];

struct Shelf {
    button: NodeId,
    owned: u64,
}

struct Game {
    sparks: u64,
    total: u64,
    clicks: u64,
    shelves: Vec<Shelf>,
}

impl Game {
    fn per_click(&self) -> u64 {
        1 + self.bought(|u| u.per_click)
    }

    fn per_second(&self) -> u64 {
        self.bought(|u| u.per_second)
    }

    fn bought(&self, gain: impl Fn(&Upgrade) -> u64) -> u64 {
        UPGRADES
            .iter()
            .zip(&self.shelves)
            .map(|(u, s)| gain(u).saturating_mul(s.owned))
            .fold(0, u64::saturating_add)
    }

    fn price(&self, index: usize) -> u64 {
        let owned = self.shelves[index].owned;
        (0..owned).fold(UPGRADES[index].base_price, |price, _| {
            price.saturating_mul(PRICE_GROWTH_PERCENT) / 100
        })
    }

    fn earn(&mut self, amount: u64) {
        self.sparks = self.sparks.saturating_add(amount);
        self.total = self.total.saturating_add(amount);
    }

    fn buy(&mut self, index: usize) -> bool {
        let price = self.price(index);
        if self.sparks < price {
            return false;
        }
        self.sparks -= price;
        self.shelves[index].owned += 1;
        true
    }
}

fn grouped(value: u64) -> String {
    let digits = format!("{value}");
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

struct View {
    count: NodeId,
    rate: NodeId,
    spark: NodeId,
    stats: NodeId,
}

fn shelf_text(game: &Game, index: usize) -> String {
    let u = &UPGRADES[index];
    format!(
        "{}  ·  {}  ·  {} sparks  ·  owned {}",
        u.name,
        u.detail,
        grouped(game.price(index)),
        game.shelves[index].owned
    )
}

fn put(ui: &mut Ui, id: NodeId, text: &str) {
    if ui.text(id) != text {
        ui.set_text(id, text);
    }
}

fn show(ui: &mut Ui, view: &View, game: &Game, affordable: &mut [bool]) {
    put(ui, view.count, &format!("{} sparks", grouped(game.sparks)));
    put(
        ui,
        view.rate,
        &format!(
            "{} per click  ·  {} per second",
            grouped(game.per_click()),
            grouped(game.per_second())
        ),
    );
    put(
        ui,
        view.stats,
        &format!(
            "{} clicks  ·  {} sparks gathered in all",
            grouped(game.clicks),
            grouped(game.total)
        ),
    );
    for (index, (shelf, was)) in game.shelves.iter().zip(affordable.iter_mut()).enumerate() {
        put(ui, shelf.button, &shelf_text(game, index));
        let now = game.sparks >= game.price(index);
        if now != *was {
            ui.set_disabled(shelf.button, !now);
            *was = now;
        }
    }
}

fn build(ui: &mut Ui, content: NodeId) -> (View, Vec<NodeId>) {
    let page = ui.add(content, Spec::new("box").class("page").grow(1));
    ui.add(page, Spec::label("Spark").class("page-title"));
    let count = ui.add(page, Spec::label("0 sparks").class("version"));
    let rate = ui.add(page, Spec::label("").class("muted"));
    let spark = ui.add(page, Spec::button("Strike a spark").class("primary"));
    ui.add(page, Spec::label("Helpers").class("section-title"));
    let buttons = (0..UPGRADES.len())
        .map(|_| ui.add(page, Spec::button("").disabled(true)))
        .collect();
    let footer = ui.add(content, Spec::new("box").class("footer").row());
    let stats = ui.add(footer, Spec::label("").class("muted").grow(1));
    (
        View {
            count,
            rate,
            spark,
            stats,
        },
        buttons,
    )
}

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let frame = Frame {
        class: "clicker-window",
        title: Some("Spark"),
        width: WIDTH,
        height: HEIGHT,
        margin: SHADOW_MARGIN,
        resizable: false,
    };
    let mut window = AppWindow::open(&connection, frame)?;
    window.identify("clicker");
    let content = window.content();
    let (view, buttons) = build(window.ui(), content);
    let mut game = Game {
        sparks: 0,
        total: 0,
        clicks: 0,
        shelves: buttons.into_iter().map(|button| Shelf { button, owned: 0 }).collect(),
    };
    let mut affordable = alloc::vec![false; UPGRADES.len()];
    show(window.ui(), &view, &game, &mut affordable);
    window.ui().focus(view.spark);
    window.show()?;
    window.wake_after(TICK_NS);
    let mut next_tick = hxrt::time::monotonic_ns().saturating_add(TICK_NS);
    println!("clicker: ready");
    loop {
        for response in window.pump()? {
            match response {
                Response::Close | Response::Command('q') => {
                    println!(
                        "clicker: closed after {} clicks with {} sparks",
                        game.clicks, game.sparks
                    );
                    return Ok(());
                }
                Response::Clicked(id) if id == view.spark => {
                    game.clicks += 1;
                    game.earn(game.per_click());
                }
                Response::Clicked(id) => {
                    if let Some(index) = game.shelves.iter().position(|s| s.button == id)
                        && game.buy(index)
                    {
                        println!("clicker: bought {}", UPGRADES[index].name);
                    }
                }
                _ => {}
            }
        }
        let now = hxrt::time::monotonic_ns();
        if now >= next_tick {
            let ticks = (now - next_tick) / TICK_NS + 1;
            game.earn(game.per_second().saturating_mul(ticks));
            next_tick = next_tick.saturating_add(ticks * TICK_NS);
            window.wake_after(next_tick - now);
        }
        show(window.ui(), &view, &game, &mut affordable);
        window.redraw_if_dirty()?;
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("clicker: {e:?}");
            1
        }
    }
}
