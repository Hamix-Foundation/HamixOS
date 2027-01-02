use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame, save_setting};
use nook_ui::{NodeId, Response, Spec, icons};

use crate::pages::clock::ClockPage;
use crate::pages::desktop::DesktopPage;
use crate::pages::display::DisplayPage;
use crate::pages::keyboard::KeyboardPage;
use crate::pages::login::LoginPage;
use crate::pages::motion::MotionPage;
use crate::pages::mouse::MousePage;
use crate::pages::network::NetworkPage;
use crate::pages::panel::PanelPage;
use crate::pages::power::PowerPage;
use crate::pages::sound::SoundPage;
use crate::pages::theme::ThemePage;
use crate::pages::wallpaper::Wallpapers;
use crate::pages::{PAGES, Page, Place, about, index_of, starting_page};

const WIDTH: u32 = 780;
const HEIGHT: u32 = 590;
const SHADOW_MARGIN: u32 = 24;
const CHECK_NS: u64 = 200_000_000;
const REFRESH_NS: u64 = 1_000_000_000;

pub enum Next {
    Stay,
    Quit,
}

pub struct Settings<'c> {
    pub window: AppWindow<'c>,
    connection: &'c Connection,
    nav: Vec<(NodeId, usize)>,
    groups: Vec<NodeId>,
    search: NodeId,
    pages: Vec<NodeId>,
    back: NodeId,
    title: NodeId,
    hint: NodeId,
    current: usize,
    themes: ThemePage,
    wallpapers: Wallpapers,
    motion: MotionPage,
    desktop: DesktopPage,
    panel: PanelPage,
    display: DisplayPage,
    power: PowerPage,
    mouse: MousePage,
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
        let search = ui.add(sidebar, Spec::entry("").placeholder("Search").class("nav-search"));
        let (mut nav, mut groups, mut last) = (Vec::new(), Vec::new(), "");
        for (i, info) in PAGES.iter().enumerate() {
            let Place::Group(group) = info.place else {
                continue;
            };
            if core::mem::replace(&mut last, group) != group {
                groups.push(ui.add(sidebar, Spec::label(group).class("side-title")));
            }
            let button = Spec::button(info.title).class("side-item").icon(info.icon);
            nav.push((ui.add(sidebar, button), i));
        }
        let main = ui.add(body, Spec::new("box").class("settings-main").grow(1).shrink());
        let head = ui.add(main, Spec::new("box").class("page-head").row());
        let back = ui.add(head, Spec::button("").class("tool").icon(&icons::BACK).tooltip("Back"));
        let words = ui.add(head, Spec::new("box").grow(1).shrink());
        let title = ui.add(words, Spec::label("").class("page-title"));
        let hint = ui.add(words, Spec::label("").class("hint"));
        let pages: Vec<NodeId> = PAGES
            .iter()
            .map(|_| ui.add(main, Spec::new("box").class("page").scroll().grow(1)))
            .collect();
        let page = |page: Page| pages[index_of(page)];
        let themes = ThemePage::build(ui, page(Page::Theme));
        let wallpapers = Wallpapers::build(ui, page(Page::Wallpaper));
        let motion = MotionPage::build(ui, page(Page::Motion));
        let desktop = DesktopPage::build(ui, page(Page::Desktop));
        let panel = PanelPage::build(ui, page(Page::Panel), page(Page::PanelItems));
        let display = DisplayPage::build(ui, page(Page::Display), connection, screen);
        let power = PowerPage::build(ui, page(Page::Power));
        let mouse = MousePage::build(ui, page(Page::Mouse));
        let keyboard = KeyboardPage::build(ui, page(Page::Keyboard), page(Page::Layouts));
        let sound = SoundPage::build(ui, page(Page::Sound));
        let network = NetworkPage::build(ui, page(Page::Network));
        let clock = ClockPage::build(ui, page(Page::Clock), page(Page::Zones));
        let login = LoginPage::build(ui, page(Page::Login));
        about::build(ui, page(Page::About), (screen.width, screen.height));
        let mut settings = Self {
            window,
            connection,
            nav,
            groups,
            search,
            pages,
            back,
            title,
            hint,
            current: 0,
            themes,
            wallpapers,
            motion,
            desktop,
            panel,
            display,
            power,
            mouse,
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
        let info = &PAGES[index];
        let shown_in_nav = match info.place {
            Place::Under(parent) => index_of(parent),
            Place::Group(_) => index,
        };
        let ui = self.window.ui();
        for &(button, page) in &self.nav {
            ui.set_checked(button, page == shown_in_nav);
        }
        for (i, &page) in self.pages.iter().enumerate() {
            ui.set_hidden(page, i != index);
        }
        ui.set_scroll(self.pages[index], 0);
        ui.set_hidden(self.back, matches!(info.place, Place::Group(_)));
        ui.set_text(self.title, info.title);
        ui.set_text(self.hint, info.hint);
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
            Page::Motion => self.motion.spots(),
            Page::Desktop => self.desktop.spots(),
            Page::Panel => self.panel.spots(),
            Page::PanelItems => self.panel.item_spots(),
            Page::Power => self.power.spots(),
            Page::Mouse => self.mouse.spots(),
            Page::Keyboard => self.keyboard.spots(),
            Page::Layouts => self.keyboard.layout_spots(),
            Page::Clock => self.clock.spots(),
            Page::Zones => self.clock.zone_spots(),
            Page::Login => self.login.spots(),
            Page::Display => self.display.spots(),
            _ => Vec::new(),
        };
        self.reported = true;
        let sidebar = self.nav.iter();
        let sidebar = sidebar.map(|&(node, page)| (format!("side {}", PAGES[page].id), node));
        let sidebar = sidebar.chain([(String::from("search"), self.search)]);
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
        if self.mouse.is_waiting() {
            self.mouse.save_when_still();
            self.window.wake_after(CHECK_NS);
        }
        if self.display.is_waiting() {
            self.display.end_trial_in_time(&mut self.window);
            self.reported &= self.display.is_waiting();
            self.window.wake_after(CHECK_NS);
        }
        let now = hxrt::time::monotonic_ns();
        let is_live = matches!(
            page,
            Page::Sound | Page::Network | Page::Power | Page::Display | Page::Panel
        );
        if !is_live || now.saturating_sub(self.refreshed) < REFRESH_NS / 2 {
            return;
        }
        self.refreshed = now;
        let ui = self.window.ui();
        match page {
            Page::Sound => self.sound.refresh(ui),
            Page::Panel => self.reported &= !self.panel.refresh(ui),
            Page::Power => self.power.refresh(ui),
            Page::Display => self.display.refresh(ui, self.connection),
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
            for other in &self.wallpapers.cards {
                self.window.ui().set_checked(other.card, other.card == card);
            }
            match save_setting("wallpaper", w.id) {
                Ok(()) => println!("nook-settings: wallpaper {}", w.id),
                Err(e) => println!("nook-settings: cannot save the wallpaper: {e:?}"),
            }
        }
    }

    fn filter(&mut self) {
        let ui = self.window.ui();
        let query = String::from(ui.text(self.search));
        for &(button, page) in &self.nav {
            ui.set_hidden(button, !PAGES[page].matches(&query));
        }
        for &group in &self.groups {
            ui.set_hidden(group, !query.is_empty());
        }
    }

    fn open_found(&mut self) {
        let query = String::from(self.window.ui().text(self.search));
        let found = self.nav.iter().find(|&&(_, page)| PAGES[page].matches(&query));
        if let Some(&(_, page)) = found {
            self.window.ui().set_text(self.search, "");
            self.filter();
            self.show_page(page);
        }
    }

    fn go_back(&mut self) {
        if let Place::Under(parent) = PAGES[self.current].place {
            self.show_page(index_of(parent));
        }
    }

    pub fn respond(&mut self, response: Response) -> Next {
        if self.themes.respond(&mut self.window, response)
            || self.login.respond(&mut self.window, response)
            || self.motion.respond(&mut self.window, response)
        {
            return Next::Stay;
        }
        if self.display.respond(&mut self.window, response) {
            self.reported = false;
            return Next::Stay;
        }
        if let Some(page) = self.panel.respond(self.window.ui(), response) {
            match page == PAGES[self.current].page {
                true => self.reported = false,
                false => self.show_page(index_of(page)),
            }
            return Next::Stay;
        }
        let ui = self.window.ui();
        if self.keyboard.respond(ui, response)
            || self.sound.respond(ui, response)
            || self.network.respond(ui, response)
            || self.clock.respond(ui, response)
            || self.mouse.respond(ui, response)
            || self.desktop.respond(ui, response)
            || self.power.respond(response)
        {
            return Next::Stay;
        }
        match response {
            Response::Close | Response::Command('q') => {
                self.mouse.save();
                self.display.go_back(&mut self.window);
                return Next::Quit;
            }
            Response::Command('f') => ui.focus(self.search),
            Response::Changed(id) if id == self.search => self.filter(),
            Response::Activated(id) if id == self.search => self.open_found(),
            Response::Clicked(id) if id == self.back => self.go_back(),
            Response::Clicked(id) => {
                let below = self.keyboard.leads_to(id).or_else(|| self.clock.leads_to(id));
                let nav = self.nav.iter().find(|&&(node, _)| node == id);
                if let Some(page) = below.map(index_of).or(nav.map(|&(_, page)| page)) {
                    self.show_page(page);
                }
            }
            Response::Selected(id) => self.choose(id),
            Response::Resized(..) => {
                self.reported = false;
                ui.mark_dirty();
            }
            _ => {}
        }
        Next::Stay
    }
}
