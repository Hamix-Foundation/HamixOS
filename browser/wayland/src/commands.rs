use nook_browser_core::START;

use crate::icons::Icon;
use crate::menu::Row;
use crate::shelf::{Page, Settings, Shelf};
use crate::theme::ACCENTS;

const MAX_LISTED: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Scripts,
    Styles,
    Images,
    Fonts,
    DarkPages,
    MarksBar,
    Dark,
    SystemTheme,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    NewTab,
    CloseTab(usize),
    CloseOthers(usize),
    Duplicate(usize),
    Reopen,
    Back,
    Forward,
    Reload,
    Home,
    Open(String),
    OpenNew(String),
    CopyText(String),
    Copy,
    Cut,
    Paste,
    SelectAll,
    Mark,
    Unmark(String),
    ForgetHistory,
    Find,
    Zoom(bool),
    PlainZoom,
    FullScreen,
    Toggle(Switch),
    Accent(usize),
    ShowFile(String),
    ShowKeys,
    ShowAbout,
    Quit,
}

pub fn switch(settings: &mut Settings, switch: Switch) -> &mut bool {
    match switch {
        Switch::Scripts => &mut settings.allowed.scripts,
        Switch::Styles => &mut settings.allowed.styles,
        Switch::Images => &mut settings.allowed.images,
        Switch::Fonts => &mut settings.allowed.fonts,
        Switch::DarkPages => &mut settings.has_dark_pages,
        Switch::MarksBar => &mut settings.shows_bookmarks,
        Switch::Dark => &mut settings.is_dark,
        Switch::SystemTheme => &mut settings.follows_system,
    }
}

fn pages<'a>(pages: impl Iterator<Item = &'a Page>) -> Vec<Row<Task>> {
    pages
        .take(MAX_LISTED)
        .map(|page| {
            let title = if page.title.trim().is_empty() {
                &page.url
            } else {
                &page.title
            };
            Row::new(title, Task::Open(page.url.clone())).icon(Icon::Page)
        })
        .collect()
}

fn settings(shelf: &Shelf, has_system_theme: bool) -> Vec<Row<Task>> {
    let mut settings = shelf.settings;
    let is_own = !has_system_theme || !settings.follows_system;
    let mut row = |label: &str, which: Switch| {
        let is_on = *switch(&mut settings, which);
        Row::new(label, Task::Toggle(which)).checked(is_on)
    };
    let mut rows = vec![
        row("Dark Interface", Switch::Dark).enabled(is_own),
        row("Dark Pages", Switch::DarkPages),
        row("Bookmarks Bar", Switch::MarksBar).hint("Ctrl+Shift+B"),
        Row::line(),
        row("JavaScript", Switch::Scripts),
        row("Style Sheets", Switch::Styles),
        row("Images", Switch::Images),
        row("Web Fonts", Switch::Fonts),
        Row::line(),
    ];
    let accents = ACCENTS.iter().enumerate();
    let accents =
        accents.map(|(index, (name, _))| Row::new(name, Task::Accent(index)).checked(index == shelf.settings.accent));
    rows.push(Row::list("Accent Colour", accents.collect()).enabled(is_own));
    if has_system_theme {
        let follow = Row::new("Same Look as the System", Task::Toggle(Switch::SystemTheme));
        rows.insert(0, follow.checked(!is_own));
    }
    rows
}

pub fn main_menu(
    shelf: &Shelf,
    url: &str,
    has_closed: bool,
    saved: &[String],
    has_system_theme: bool,
) -> Vec<Row<Task>> {
    let is_page = url != START;
    let mark = if shelf.is_marked(url) {
        "Remove This Bookmark"
    } else {
        "Bookmark This Page"
    };
    let mut marks = vec![
        Row::new(mark, Task::Mark)
            .hint("Ctrl+D")
            .icon(Icon::Star)
            .enabled(is_page),
    ];
    let mut history = pages(shelf.history.iter().rev());
    if !shelf.bookmarks.is_empty() {
        marks.push(Row::line());
        marks.extend(pages(shelf.bookmarks.iter()));
    }
    if !history.is_empty() {
        history.extend([Row::line(), Row::new("Clear History", Task::ForgetHistory)]);
    }
    let saved = saved.iter().rev().take(MAX_LISTED).map(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        Row::new(name, Task::ShowFile(path.clone())).icon(Icon::File)
    });
    vec![
        Row::new("New Tab", Task::NewTab).hint("Ctrl+T").icon(Icon::Plus),
        Row::new("Reopen Closed Tab", Task::Reopen)
            .hint("Ctrl+Shift+T")
            .enabled(has_closed),
        Row::line(),
        Row::list("Bookmarks", marks).icon(Icon::Star),
        Row::list("History", history).icon(Icon::Clock),
        Row::list("Downloads", saved.collect()).icon(Icon::Down),
        Row::line(),
        Row::new("Find in Page", Task::Find).hint("Ctrl+F").icon(Icon::Search),
        Row::new("Zoom In", Task::Zoom(true)).hint("Ctrl++"),
        Row::new("Zoom Out", Task::Zoom(false)).hint("Ctrl+-"),
        Row::new("Actual Size", Task::PlainZoom).hint("Ctrl+0"),
        Row::new("Full Screen", Task::FullScreen).hint("F11"),
        Row::line(),
        Row::list("Settings", settings(shelf, has_system_theme)),
        Row::list(
            "Help",
            vec![
                Row::new("Keyboard Shortcuts", Task::ShowKeys),
                Row::new("About Nook Browser", Task::ShowAbout),
            ],
        ),
        Row::line(),
        Row::new("Quit", Task::Quit).hint("Ctrl+Q").icon(Icon::Close),
    ]
}

pub fn tab_menu(index: usize, count: usize, has_closed: bool) -> Vec<Row<Task>> {
    vec![
        Row::new("New Tab", Task::NewTab).hint("Ctrl+T").icon(Icon::Plus),
        Row::new("Duplicate Tab", Task::Duplicate(index)),
        Row::line(),
        Row::new("Close Tab", Task::CloseTab(index))
            .hint("Ctrl+W")
            .icon(Icon::Close),
        Row::new("Close Other Tabs", Task::CloseOthers(index)).enabled(count > 1),
        Row::new("Reopen Closed Tab", Task::Reopen)
            .hint("Ctrl+Shift+T")
            .enabled(has_closed),
    ]
}

pub fn mark_menu(url: &str) -> Vec<Row<Task>> {
    vec![
        Row::new("Open", Task::Open(url.into())),
        Row::new("Open in New Tab", Task::OpenNew(url.into())).icon(Icon::Plus),
        Row::new("Copy Address", Task::CopyText(url.into())),
        Row::line(),
        Row::new("Remove Bookmark", Task::Unmark(url.into())).icon(Icon::Close),
    ]
}

pub fn page_menu(link: Option<&str>, can_travel: (bool, bool), is_editing: bool) -> Vec<Row<Task>> {
    let mut rows = Vec::new();
    if let Some(link) = link {
        rows.extend([
            Row::new("Open Link in New Tab", Task::OpenNew(link.into())).icon(Icon::Plus),
            Row::new("Copy Link", Task::CopyText(link.into())),
            Row::line(),
        ]);
    }
    rows.extend([
        Row::new("Back", Task::Back)
            .hint("Alt+Left")
            .icon(Icon::Back)
            .enabled(can_travel.0),
        Row::new("Forward", Task::Forward)
            .hint("Alt+Right")
            .icon(Icon::Forward)
            .enabled(can_travel.1),
        Row::new("Reload", Task::Reload).hint("Ctrl+R").icon(Icon::Reload),
        Row::line(),
        Row::new("Cut", Task::Cut).hint("Ctrl+X").enabled(is_editing),
        Row::new("Copy", Task::Copy).hint("Ctrl+C"),
        Row::new("Paste", Task::Paste).hint("Ctrl+V").enabled(is_editing),
        Row::new("Select All", Task::SelectAll).hint("Ctrl+A"),
        Row::line(),
        Row::new("Bookmark This Page", Task::Mark)
            .hint("Ctrl+D")
            .icon(Icon::Star),
        Row::new("Find in Page", Task::Find).hint("Ctrl+F").icon(Icon::Search),
    ]);
    rows
}

pub fn field_menu(has_selection: bool) -> Vec<Row<Task>> {
    vec![
        Row::new("Cut", Task::Cut).hint("Ctrl+X").enabled(has_selection),
        Row::new("Copy", Task::Copy).hint("Ctrl+C").enabled(has_selection),
        Row::new("Paste", Task::Paste).hint("Ctrl+V"),
        Row::new("Select All", Task::SelectAll).hint("Ctrl+A"),
    ]
}
