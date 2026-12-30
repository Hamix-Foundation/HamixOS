use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame, save_setting};
use nook_ui::{NodeId, Response, Spec, icons};

use crate::pages::clock::ClockPage;
use crate::pages::desktop::{self, Toggle};
use crate::pages::keyboard::KeyboardPage;
use crate::pages::login::LoginPage;
use crate::pages::network::NetworkPage;
use crate::pages::sound::SoundPage;
use crate::pages::theme::ThemePage;
use crate::pages::wallpaper::Wallpapers;
use crate::pages::{FIRST_SYSTEM_PAGE, PAGES, Page, about, starting_page};

const WIDTH: u32 = 780;
const HEIGHT: u32 = 520;
const SHADOW_MARGIN: u32 = 24;
const CHECK_NS: u64 = 200_000_000;
const REFRESH_NS: u64 = 1_000_000_000;

pub enum Next {
    Stay,
    Quit,
}

pub struct Settings<'c> {
    pub window: AppWindow<'c>,
    nav: Vec<NodeId>,
    pages: Vec<NodeId>,
    title: NodeId,
    current: usize,
    themes: ThemePage,
    wallpapers: Wallpapers,
    toggles: Vec<Toggle>,
    keyboard: KeyboardPage,
    sound: SoundPage,
    network: NetworkPage,
    clock: ClockPage,
    login: LoginPage,
    refreshed: u64,
    reported: bool,
}

impl<'c> Settings<'c> {
    pub fn open(connection: &'c Connection) -> Result<Self, WindowError> {
        let frame = Frame {
            class: "settings",
            title: Some("Settings"),
            width: WIDTH,
            height: HEIGHT,
            margin: SHADOW_MARGIN,
            resizable: true,
        };
        let screen = connection.screen()?;
        let mut window = AppWindow::open(connection, frame)?;
        window.set_brand("Settings", &icons::SETTINGS);
        let content = window.content();
        let ui = window.ui();
        let body = ui.add(content, Spec::new("box").class("settings-body").row().grow(1));
        let sidebar = ui.add(body, Spec::new("box").class("nav").scroll());
        ui.add(sidebar, Spec::label("PERSONAL").class("side-title"));
        let mut nav = Vec::new();
        for (i, info) in PAGES.iter().enumerate() {
            if i == FIRST_SYSTEM_PAGE {
                ui.add(sidebar, Spec::label("SYSTEM").class("side-title"));
            }
            nav.push(ui.add(sidebar, Spec::button(info.title).class("side-item").icon(info.icon)));
        }
        let main = ui.add(body, Spec::new("box").class("settings-main").grow(1));
        let title = ui.add(main, Spec::label("").class("page-title"));
        let mut pages = Vec::new();
        let mut page = || {
            let node = ui.add(main, Spec::new("box").class("page").scroll().grow(1));
            pages.push(node);
            node
        };
        let (theme, wallpaper, desktop, keyboard, sound) = (page(), page(), page(), page(), page());
        let (network, clock, login, about) = (page(), page(), page(), page());
        let themes = ThemePage::build(ui, theme);
        let wallpapers = Wallpapers::build(ui, wallpaper);
        let toggles = desktop::build(ui, desktop);
        let keyboard = KeyboardPage::build(ui, keyboard);
        let sound = SoundPage::build(ui, sound);
        let network = NetworkPage::build(ui, network);
        let clock = ClockPage::build(ui, clock);
        let login = LoginPage::build(ui, login);
        about::build(ui, about, (screen.width, screen.height));
        let mut settings = Self {
            window,
            nav,
            pages,
            title,
            current: 0,
            themes,
            wallpapers,
            toggles,
            keyboard,
            sound,
            network,
            clock,
            login,
            refreshed: 0,
            reported: false,
        };
        settings.show_page(starting_page());
        Ok(settings)
    }

    fn show_page(&mut self, index: usize) {
        self.current = index;
        let ui = self.window.ui();
        for (i, (&button, &page)) in self.nav.iter().zip(&self.pages).enumerate() {
            ui.set_checked(button, i == index);
            ui.set_hidden(page, i != index);
        }
        ui.set_text(self.title, PAGES[index].title);
        println!("nook-settings: page {}", PAGES[index].id);
        self.reported = false;
        self.refreshed = 0;
        self.refresh();
    }

    pub fn redraw(&mut self) -> Result<(), WindowError> {
        match PAGES[self.current].page {
            Page::Wallpaper => {
                let wallpapers = &self.wallpapers;
                self.window
                    .redraw_with(|image, ui| wallpapers.paint_thumbnails(image, ui))?;
            }
            _ => self.window.redraw()?,
        }
        self.report_positions();
        Ok(())
    }

    fn report_positions(&mut self) {
        if self.reported {
            return;
        }
        let page: Vec<(String, NodeId)> = match PAGES[self.current].page {
            Page::Network => self.network.spots(),
            Page::Theme => self.themes.spots(),
            Page::Keyboard => self.keyboard.spots(),
            Page::Clock => self.clock.spots(),
            Page::Login => self.login.spots(),
            _ => Vec::new(),
        };
        self.reported = true;
        let sidebar = PAGES.iter().zip(&self.nav);
        let sidebar = sidebar.map(|(info, &node)| (format!("side {}", info.id), node));
        for (name, node) in sidebar.chain(page) {
            let at = self.window.on_screen(self.window.frame_of(node));
            println!(
                "nook-settings: {name} at {},{}",
                at.x + at.width as i32 / 2,
                at.y + at.height as i32 / 2
            );
        }
    }

    pub fn refresh(&mut self) {
        let page = PAGES[self.current].page;
        if self.login.is_waiting() {
            self.login.refresh(self.window.ui());
            self.window.wake_after(CHECK_NS);
        }
        let now = hxrt::time::monotonic_ns();
        if !matches!(page, Page::Sound | Page::Network) || now.saturating_sub(self.refreshed) < REFRESH_NS / 2 {
            return;
        }
        self.refreshed = now;
        let ui = self.window.ui();
        match page {
            Page::Sound => self.sound.refresh(ui),
            _ => self.network.refresh(ui),
        }
        if self.network.take_change() {
            self.reported = false;
        }
        self.window.wake_after(REFRESH_NS);
    }

    fn choose(&mut self, card: NodeId) {
        if let Some(w) = self
            .wallpapers
            .cards
            .iter()
            .find(|c| c.card == card)
            .map(|c| c.wallpaper)
        {
            match save_setting("wallpaper", w.name()) {
                Ok(()) => println!("nook-settings: wallpaper {}", w.name()),
                Err(e) => println!("nook-settings: cannot save the wallpaper: {e:?}"),
            }
        }
    }

    pub fn respond(&mut self, response: Response) -> Next {
        if self.themes.respond(&mut self.window, response) || self.login.respond(&mut self.window, response) {
            return Next::Stay;
        }
        let ui = self.window.ui();
        if self.keyboard.respond(ui, response)
            || self.sound.respond(ui, response)
            || self.network.respond(ui, response)
            || self.clock.respond(response)
        {
            return Next::Stay;
        }
        match response {
            Response::Close | Response::Command('q') => return Next::Quit,
            Response::Clicked(id) => {
                if let Some(i) = self.nav.iter().position(|&n| n == id) {
                    self.show_page(i);
                }
            }
            Response::Toggled(id, on) => {
                if let Some(toggle) = self.toggles.iter().find(|t| t.switch == id) {
                    toggle.save(on);
                }
            }
            Response::Selected(id) => self.choose(id),
            _ => {}
        }
        Next::Stay
    }
}
