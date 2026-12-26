use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::{Color, ImageMut, Rect};
use hxrt::println;
use nook_ui::app::{AppWindow, chosen_wallpaper};
use nook_ui::{NodeId, ROOT, Response, Spec, icons, wallpaper};

use crate::broker::{Broker, News, Person};

const NO_PEOPLE: &str = "No account can sign in here. Use the console.";
const CHECKING: &str = "Checking...";
const NO_ANSWER: &str = "The login service does not answer.";

pub enum Next {
    Stay,
    Leave,
}

struct Row {
    item: NodeId,
    name: String,
}

pub struct LoginScreen<'c> {
    pub window: AppWindow<'c>,
    people: NodeId,
    rows: Vec<Row>,
    chosen: Option<usize>,
    password: NodeId,
    enter: NodeId,
    status: NodeId,
    restart: NodeId,
    shut_down: NodeId,
    is_waiting: bool,
}

fn background(width: u32, height: u32) -> Vec<u32> {
    let mut pixels = alloc::vec![Color::BLACK.0; width as usize * height as usize];
    if let Ok(mut image) = ImageMut::new(&mut pixels, width, height, width as usize) {
        wallpaper::paint(&mut image, chosen_wallpaper());
    }
    pixels
}

impl<'c> LoginScreen<'c> {
    pub fn open(connection: &'c Connection) -> Result<Self, WindowError> {
        let screen = connection.screen()?;
        let area = Rect::new(0, 0, screen.width, screen.height);
        let mut window = AppWindow::fixed(connection, Spec::new("desktop"), area, 0)?;
        window.set_underlay(background(screen.width, screen.height));
        let ui = window.ui();
        ui.add(ROOT, Spec::new("box").grow(1));
        let middle = ui.add(ROOT, Spec::new("box").row());
        ui.add(middle, Spec::new("box").grow(1));
        let card = ui.add(middle, Spec::new("box").class("login-card"));
        ui.add(middle, Spec::new("box").grow(1));
        let brand = ui.add(card, Spec::new("box").row());
        ui.add(brand, Spec::image(&icons::LOGO).class("login-logo"));
        ui.add(brand, Spec::label("HamixOS").class("title"));
        let people = ui.add(card, Spec::new("list"));
        let password = ui.add(card, Spec::entry("").placeholder("Password").masked());
        let status = ui.add(card, Spec::label(" ").class("hint").wrap());
        let buttons = ui.add(card, Spec::new("box").row());
        ui.add(buttons, Spec::new("box").grow(1));
        let enter = ui.add(buttons, Spec::button("Sign In").class("primary"));
        ui.add(ROOT, Spec::new("box").grow(1));
        let power = ui.add(ROOT, Spec::new("box").class("login-power").row());
        ui.add(power, Spec::new("box").grow(1));
        let restart = ui.add(power, Spec::button("Restart").icon(&icons::REFRESH));
        let shut_down = ui.add(power, Spec::button("Shut Down").icon(&icons::SHUT_DOWN));
        Ok(Self {
            window,
            people,
            rows: Vec::new(),
            chosen: None,
            password,
            enter,
            status,
            restart,
            shut_down,
            is_waiting: false,
        })
    }

    fn add_person(&mut self, person: Person) {
        let title = match person.full_name.is_empty() {
            true => &person.name,
            false => &person.full_name,
        };
        let item = self.window.ui().add(self.people, Spec::item(title));
        self.rows.push(Row {
            item,
            name: person.name,
        });
    }

    fn choose(&mut self, index: usize) {
        self.chosen = Some(index);
        let ui = self.window.ui();
        for (i, row) in self.rows.iter().enumerate() {
            ui.set_checked(row.item, i == index);
        }
        ui.set_text(self.password, "");
        ui.focus(self.password);
    }

    fn report_positions(&mut self) {
        for (name, node) in [
            ("password", self.password),
            ("sign in", self.enter),
            ("restart", self.restart),
            ("shut down", self.shut_down),
        ] {
            let at = self.window.on_screen(self.window.frame_of(node));
            println!(
                "nook-dm: {name} at {},{}",
                at.x + at.width as i32 / 2,
                at.y + at.height as i32 / 2
            );
        }
    }

    pub fn learn(&mut self, news: News) -> Result<Next, WindowError> {
        match news {
            News::Person(person) => self.add_person(person),
            News::Select(name) => {
                if let Some(index) = self.rows.iter().position(|row| row.name == name) {
                    self.choose(index);
                }
            }
            News::Ready => {
                match (self.rows.is_empty(), self.chosen) {
                    (true, _) => {
                        let ui = self.window.ui();
                        ui.set_text(self.status, NO_PEOPLE);
                        ui.set_disabled(self.enter, true);
                        ui.set_disabled(self.password, true);
                    }
                    (false, None) => self.choose(0),
                    (false, Some(_)) => {}
                }
                self.window.show()?;
                self.report_positions();
                println!("nook-dm: ready, {} accounts", self.rows.len());
            }
            News::Refused(reason) => {
                self.is_waiting = false;
                let ui = self.window.ui();
                ui.set_text(self.status, &reason);
                ui.set_text(self.password, "");
                ui.focus(self.password);
                println!("nook-dm: refused");
            }
            News::Accepted | News::Gone => return Ok(Next::Leave),
        }
        Ok(Next::Stay)
    }

    fn enter(&mut self) {
        let Some(row) = self.chosen.and_then(|index| self.rows.get(index)) else {
            return;
        };
        if self.is_waiting {
            return;
        }
        let ui = self.window.ui();
        let password = String::from(ui.text(self.password));
        ui.set_text(self.password, "");
        self.is_waiting = Broker::log_in(&row.name, &password);
        let shown = if self.is_waiting { CHECKING } else { NO_ANSWER };
        ui.set_text(self.status, shown);
    }

    pub fn respond(&mut self, response: Response) {
        match response {
            Response::Activated(id) if id == self.password => self.enter(),
            Response::Clicked(id) if id == self.enter => self.enter(),
            Response::Clicked(id) if id == self.restart => {
                Broker::restart();
            }
            Response::Clicked(id) if id == self.shut_down => {
                Broker::shut_down();
            }
            Response::Selected(id) | Response::Activated(id) => {
                if let Some(index) = self.rows.iter().position(|row| row.item == id) {
                    self.choose(index);
                }
            }
            _ => {}
        }
    }
}
