use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use nook_browser_core::{PLAIN_ZOOM, Page, Trust, shown, trust};
use nook_ui::app::{AppWindow, Frame};
use nook_ui::{NodeId, Spec, Ui, icons};

use crate::menus;
use crate::tabs::Tab;

const WIDTH: u32 = 1040;
const HEIGHT: u32 = 700;
const SHADOW_MARGIN: u32 = 24;
const PROGRESS_STEPS: u32 = 1000;
const FIRST_STEP: u32 = 80;
const MOST_MARKS: usize = 24;
pub const NAME: &str = "Nook Browser";

pub struct Chrome {
    pub tabs: NodeId,
    pub new_tab: NodeId,
    pub toolbar: NodeId,
    pub back: NodeId,
    pub forward: NodeId,
    pub reload: NodeId,
    pub site: NodeId,
    pub address: NodeId,
    pub zoom: NodeId,
    pub star: NodeId,
    pub menu: NodeId,
    pub marks: NodeId,
    pub mark_nodes: Vec<NodeId>,
    pub finder: Finder,
    pub progress: NodeId,
    pub view: NodeId,
}

pub struct Finder {
    pub bar: NodeId,
    pub entry: NodeId,
    pub count: NodeId,
    pub previous: NodeId,
    pub next: NodeId,
    pub close: NodeId,
}

impl Finder {
    fn new(ui: &mut Ui, parent: NodeId) -> Self {
        let bar = ui.add(parent, Spec::new("box").class("find-bar").row());
        let entry = Spec::entry("").placeholder("Find in the page").class("find");
        let finder = Self {
            bar,
            entry: ui.add(bar, entry),
            count: ui.add(bar, Spec::label("").class("status").grow(1)),
            previous: ui.add_tool(bar, &menus::FIND_PREVIOUS, "Previous place  (Shift+F3)"),
            next: ui.add_tool(bar, &icons::EXPAND, "Next place  (F3)"),
            close: ui.add_tool(bar, &icons::CLOSE, "Close  (Esc)"),
        };
        ui.set_hidden(bar, true);
        finder
    }
}

pub struct Facts<'a> {
    pub tabs: &'a [Tab],
    pub current: usize,
    pub is_marked: bool,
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
        window.set_brand("", &icons::BROWSER);
        let (content, header) = (window.content(), window.header());
        let ui = window.ui();
        let tabs = ui.add(header, Spec::new("box").class("page-tabs").row().shrink());
        let new_tab = ui.add_tool(header, &icons::NEW, "New tab  (Ctrl+T)");
        ui.set_class(new_tab, "new-tab", true);
        let toolbar = ui.add_toolbar(content);
        let back = ui.add_tool(toolbar, &icons::BACK, "Back  (Alt+Left)");
        let forward = ui.add_tool(toolbar, &icons::FORWARD, "Forward  (Alt+Right)");
        let reload = ui.add_tool(toolbar, &icons::REFRESH, "Reload  (Ctrl+R)");
        let site = ui.add(toolbar, Spec::image(&icons::SEARCH).class("site"));
        let entry = Spec::entry("")
            .placeholder("Search or enter an address")
            .grow(1)
            .shrink();
        let address = ui.add(toolbar, entry);
        let zoom = Spec::button("").class("zoom").tooltip("Reset the zoom  (Ctrl+0)");
        let zoom = ui.add(toolbar, zoom);
        let star = ui.add_tool(toolbar, &menus::STAR, "");
        let menu = ui.add_tool(toolbar, &icons::MENU, "Menu  (F10)");
        let marks = ui.add(content, Spec::new("box").class("marks").row());
        let finder = Finder::new(ui, content);
        let progress = ui.add_progress(content, 0, PROGRESS_STEPS);
        ui.set_class(progress, "loading", true);
        let view = ui.add(content, Spec::new("webview").grow(1));
        let chrome = Self {
            tabs,
            new_tab,
            toolbar,
            back,
            forward,
            reload,
            site,
            address,
            zoom,
            star,
            menu,
            marks,
            mark_nodes: Vec::new(),
            finder,
            progress,
            view,
        };
        window.redraw()?;
        Ok((window, chrome))
    }

    pub fn add_tab(&self, ui: &mut Ui, before: Option<NodeId>) -> (NodeId, NodeId, NodeId) {
        let item = Spec::item("").class("page-tab").row().shrink();
        let children = ui.children(self.tabs);
        let index = children
            .iter()
            .position(|&n| Some(n) == before)
            .unwrap_or(children.len());
        let node = ui.insert(self.tabs, index, item);
        let label = ui.add(node, Spec::label("New tab").grow(1).shrink());
        let close = Spec::button("")
            .class("tool")
            .class("close-tab")
            .icon(&icons::CLOSE)
            .tooltip("Close the tab  (Ctrl+W)");
        let close = ui.add(node, close);
        (node, label, close)
    }

    pub fn show_marks(&mut self, ui: &mut Ui, pages: &[Page], is_fullscreen: bool) {
        ui.remove_children(self.marks);
        self.mark_nodes = pages
            .iter()
            .take(MOST_MARKS)
            .map(|page| {
                let title = match page.title.trim().is_empty() {
                    true => &page.url,
                    false => &page.title,
                };
                let mark = Spec::button(title)
                    .icon(&icons::DOCUMENT)
                    .class("mark")
                    .shrink()
                    .tooltip(&page.url);
                ui.add(self.marks, mark)
            })
            .collect();
        ui.set_hidden(self.marks, pages.is_empty() || is_fullscreen);
    }

    pub fn refresh(&self, ui: &mut Ui, facts: &Facts) {
        for (index, tab) in facts.tabs.iter().enumerate() {
            ui.set_text(tab.label, &tab.title);
            ui.set_checked(tab.node, index == facts.current);
        }
        let Some(tab) = facts.tabs.get(facts.current) else {
            return;
        };
        ui.set_disabled(self.back, !tab.can_travel(false));
        ui.set_disabled(self.forward, !tab.can_travel(true));
        ui.set_icon(self.reload, if tab.loading { &icons::CLOSE } else { &icons::REFRESH });
        let tip = if tab.loading { "Stop  (Esc)" } else { "Reload  (Ctrl+R)" };
        ui.set_tooltip(self.reload, Some(tip));
        ui.set_class(self.progress, "loading", tab.loading);
        let (done, total) = tab.progress;
        let part = ((PROGRESS_STEPS - FIRST_STEP) * done).checked_div(total).unwrap_or(0);
        ui.set_level(self.progress, if tab.loading { FIRST_STEP + part } else { 0 });
        let trust = if tab.has_failed { Trust::Failed } else { trust(&tab.url) };
        let site = match trust {
            Trust::Own => &icons::SEARCH,
            Trust::Secure => &menus::LOCK,
            Trust::Open | Trust::Failed => &menus::WARNING,
        };
        ui.set_icon(self.site, site);
        ui.set_class(self.site, "unsafe", matches!(trust, Trust::Open | Trust::Failed));
        ui.set_hidden(self.zoom, tab.zoom == PLAIN_ZOOM);
        ui.set_text(self.zoom, &format!("{}%", tab.zoom));
        ui.set_hidden(self.star, trust == Trust::Own);
        let star = match facts.is_marked {
            true => &menus::STAR_FILLED,
            false => &menus::STAR,
        };
        ui.set_icon(self.star, star);
        ui.set_class(self.star, "marked", facts.is_marked);
        let tip = match facts.is_marked {
            true => "Remove the bookmark  (Ctrl+D)",
            false => "Add a bookmark  (Ctrl+D)",
        };
        ui.set_tooltip(self.star, Some(tip));
        if ui.focused() != Some(self.address) {
            let address: String = shown(&tab.url);
            if ui.text(self.address) != address {
                ui.set_text(self.address, &address);
            }
        }
    }
}
