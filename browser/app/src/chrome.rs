use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use nook_browser_core::shown;
use nook_ui::app::{AppWindow, Frame, Menu, MenuItem};
use nook_ui::{NodeId, Spec, Ui, icons};

use crate::tabs::Tab;

const WIDTH: u32 = 1040;
const HEIGHT: u32 = 700;
const SHADOW_MARGIN: u32 = 24;
const PROGRESS_STEPS: u32 = 1000;
const FIRST_STEP: u32 = 80;
pub const NAME: &str = "Nook Browser";

pub const NEW_TAB: u32 = 1;
pub const CLOSE_TAB: u32 = 2;
pub const QUIT: u32 = 3;
pub const COPY_ADDRESS: u32 = 4;
pub const PASTE: u32 = 5;
pub const BACK: u32 = 6;
pub const FORWARD: u32 = 7;
pub const RELOAD: u32 = 8;
pub const ADDRESS: u32 = 9;
pub const ABOUT: u32 = 10;
pub const OPEN_LINK: u32 = 11;
pub const COPY_LINK: u32 = 12;
pub const COPY: u32 = 13;
pub const CUT: u32 = 14;
pub const SELECT_ALL: u32 = 15;
pub const SCRIPTS: u32 = 16;
pub const STYLES: u32 = 17;
pub const IMAGES: u32 = 18;
pub const FONTS: u32 = 19;

pub struct Chrome {
    pub tabs: NodeId,
    pub new_tab: NodeId,
    pub back: NodeId,
    pub forward: NodeId,
    pub reload: NodeId,
    pub address: NodeId,
    pub progress: NodeId,
    pub view: NodeId,
}

fn menus() -> Vec<Menu> {
    alloc::vec![
        Menu::new("File")
            .item(MenuItem::action("New Tab", NEW_TAB).shortcut('t').icon(&icons::NEW))
            .item(MenuItem::action("Close Tab", CLOSE_TAB).shortcut('w'))
            .separator()
            .item(MenuItem::action("Quit", QUIT).shortcut('q').icon(&icons::CLOSE)),
        Menu::new("Edit")
            .item(MenuItem::action("Cut", CUT).shortcut('x'))
            .item(MenuItem::action("Copy", COPY).shortcut('c').icon(&icons::COPY))
            .item(MenuItem::action("Paste", PASTE).shortcut('v').icon(&icons::PASTE))
            .item(MenuItem::action("Select All", SELECT_ALL).shortcut('a'))
            .separator()
            .item(MenuItem::action("Copy Address", COPY_ADDRESS)),
        Menu::new("Go")
            .item(MenuItem::action("Back", BACK).icon(&icons::BACK))
            .item(MenuItem::action("Forward", FORWARD).icon(&icons::FORWARD))
            .item(MenuItem::action("Reload", RELOAD).shortcut('r').icon(&icons::REFRESH))
            .separator()
            .item(
                MenuItem::action("Go to Address", ADDRESS)
                    .shortcut('l')
                    .icon(&icons::SEARCH)
            ),
        Menu::new("Settings")
            .item(MenuItem::action("JavaScript", SCRIPTS).checked(true))
            .item(MenuItem::action("Style Sheets", STYLES).checked(true))
            .item(MenuItem::action("Images", IMAGES).checked(true))
            .item(MenuItem::action("Web Fonts", FONTS).checked(true)),
        Menu::new("Help").item(MenuItem::action("About Nook Browser", ABOUT).icon(&icons::ABOUT)),
    ]
}

pub fn link_menu() -> [MenuItem; 2] {
    [
        MenuItem::action("Open Link in New Tab", OPEN_LINK).icon(&icons::NEW),
        MenuItem::action("Copy Link", COPY_LINK).icon(&icons::COPY),
    ]
}

pub fn page_menu(back: bool, forward: bool) -> [MenuItem; 7] {
    [
        MenuItem::action("Back", BACK).icon(&icons::BACK).enabled(back),
        MenuItem::action("Forward", FORWARD)
            .icon(&icons::FORWARD)
            .enabled(forward),
        MenuItem::action("Reload", RELOAD).icon(&icons::REFRESH),
        MenuItem::action("Copy", COPY).icon(&icons::COPY),
        MenuItem::action("Cut", CUT),
        MenuItem::action("Paste", PASTE).icon(&icons::PASTE),
        MenuItem::action("Select All", SELECT_ALL),
    ]
}

impl Chrome {
    pub fn open(connection: &Connection) -> Result<(AppWindow<'_>, Self), WindowError> {
        let frame = Frame {
            class: "browser",
            title: Some(NAME),
            width: WIDTH,
            height: HEIGHT,
            margin: SHADOW_MARGIN,
            resizable: true,
        };
        let mut window = AppWindow::open(connection, frame)?;
        window.set_brand(NAME, &icons::BROWSER);
        window.set_menu(menus());
        let (content, header) = (window.content(), window.header());
        let ui = window.ui();
        let tabs = ui.add(header, Spec::new("box").class("page-tabs").row().shrink());
        let new_tab = ui.add_tool(header, &icons::NEW, "New tab");
        ui.set_class(new_tab, "new-tab", true);
        let toolbar = ui.add_toolbar(content);
        let back = ui.add_tool(toolbar, &icons::BACK, "Back");
        let forward = ui.add_tool(toolbar, &icons::FORWARD, "Forward");
        let reload = ui.add_tool(toolbar, &icons::REFRESH, "Reload");
        let entry = Spec::entry("")
            .placeholder("Search or enter an address")
            .grow(1)
            .shrink();
        let address = ui.add(toolbar, entry);
        let progress = ui.add_progress(content, 0, PROGRESS_STEPS);
        ui.set_class(progress, "loading", true);
        let view = ui.add(content, Spec::new("webview").grow(1));
        let chrome = Self {
            tabs,
            new_tab,
            back,
            forward,
            reload,
            address,
            progress,
            view,
        };
        window.redraw()?;
        Ok((window, chrome))
    }

    pub fn add_tab(&self, ui: &mut Ui) -> (NodeId, NodeId, NodeId) {
        let item = Spec::item("").class("page-tab").row().shrink();
        let node = ui.add(self.tabs, item);
        let label = ui.add(node, Spec::label("New tab").grow(1).shrink());
        let close = Spec::button("")
            .class("tool")
            .class("close-tab")
            .icon(&icons::CLOSE)
            .tooltip("Close tab");
        let close = ui.add(node, close);
        (node, label, close)
    }

    pub fn refresh(&self, ui: &mut Ui, tabs: &[Tab], current: usize) {
        for (index, tab) in tabs.iter().enumerate() {
            ui.set_text(tab.label, &tab.title);
            ui.set_checked(tab.node, index == current);
        }
        let Some(tab) = tabs.get(current) else {
            return;
        };
        ui.set_disabled(self.back, !tab.can_travel(false));
        ui.set_disabled(self.forward, !tab.can_travel(true));
        ui.set_icon(self.reload, if tab.loading { &icons::CLOSE } else { &icons::REFRESH });
        ui.set_tooltip(self.reload, Some(if tab.loading { "Stop" } else { "Reload" }));
        ui.set_class(self.progress, "loading", tab.loading);
        let (done, total) = tab.progress;
        let part = ((PROGRESS_STEPS - FIRST_STEP) * done).checked_div(total).unwrap_or(0);
        ui.set_level(self.progress, if tab.loading { FIRST_STEP + part } else { 0 });
        if ui.focused() != Some(self.address) {
            let address = shown(&tab.url);
            if ui.text(self.address) != address {
                ui.set_text(self.address, &address);
            }
        }
    }
}
