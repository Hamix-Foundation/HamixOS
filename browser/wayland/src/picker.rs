use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use hxdraw::Rect;
use hxkeymap::Key;
use hxweb_wire::{MAX_PICKED_BYTES, PickedFile};
use nook_browser_core::kind_of_name;

use crate::brush::{Brush, SMALL, TEXT_SIZE, text_width};
use crate::card::{close_button, draw_button, draw_panel};
use crate::field::{Field, Held};
use crate::icons::Icon;
use crate::theme::Theme;

const PANEL: (u32, u32) = (780, 540);
const TITLE_BAR: u32 = 50;
const TOOLS: u32 = 38;
const COLUMNS: u32 = 28;
const ROW: u32 = 28;
const FOOTER: u32 = 60;
const PLACES: u32 = 172;
const PLACE_ROW: u32 = 30;
const MARGIN: i32 = 14;
const TOOL: u32 = 30;
const BUTTON: (u32, u32) = (96, 32);
const SIZE_COLUMN: u32 = 84;
const TIME_COLUMN: u32 = 112;
const NARROW: u32 = 380;
const TITLE_SIZE: f32 = 15.0;
const THUMB: u32 = 7;
const SHORTEST_THUMB: u32 = 28;
const FORGETS_TYPED: Duration = Duration::from_millis(900);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const SETTLE: Duration = Duration::from_millis(500);
const MAX_ENTRIES: usize = 20_000;
const MAX_FILES: usize = 4096;
const MAX_DEPTH: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Open { multiple: bool },
    Folder,
    Save,
}

pub enum Choice {
    Stay,
    Cancel,
    Chosen(Vec<PathBuf>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Back,
    Forward,
    Up,
    Crumb(usize),
    Place(usize),
    Sort(Order),
    Entry(usize),
    Track(i32),
    Cancel,
    Accept,
    Close,
    Nothing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    Name,
    Size,
    Time,
}

struct Entry {
    name: String,
    is_folder: bool,
    size: u64,
    changed: Option<SystemTime>,
}

struct Place {
    label: &'static str,
    icon: Icon,
    folder: PathBuf,
}

struct Crumb {
    label: String,
    folder: PathBuf,
    area: Rect,
}

pub struct Picker {
    mode: Mode,
    folder: PathBuf,
    past: Vec<PathBuf>,
    future: Vec<PathBuf>,
    entries: Vec<Entry>,
    places: Vec<Place>,
    order: (Order, bool),
    selected: BTreeSet<usize>,
    cursor: Option<usize>,
    first: usize,
    name: Field,
    typed: (String, Instant),
    over: Part,
    grip: Option<i32>,
    shows_hidden: bool,
    is_confirming: bool,
    last_click: Option<(Instant, usize)>,
    opened: Instant,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn places() -> Vec<Place> {
    let home = home();
    let folders = [
        ("Desktop", Icon::Desktop),
        ("Documents", Icon::File),
        ("Downloads", Icon::Download),
        ("Music", Icon::Music),
        ("Pictures", Icon::Picture),
        ("Videos", Icon::Film),
    ];
    let known = folders.map(|(label, icon)| Place {
        label,
        icon,
        folder: home.join(label),
    });
    let first = Place {
        label: "Home",
        icon: Icon::Home,
        folder: home.clone(),
    };
    let last = Place {
        label: "Computer",
        icon: Icon::Disk,
        folder: PathBuf::from("/"),
    };
    let found = known.into_iter().filter(|p| p.folder.is_dir());
    std::iter::once(first).chain(found).chain([last]).collect()
}

fn listing(folder: &Path, shows_hidden: bool, only_folders: bool) -> Vec<Entry> {
    let Ok(found) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let entry = |found: fs::DirEntry| {
        let about = fs::metadata(found.path()).ok();
        Entry {
            name: found.file_name().to_string_lossy().into_owned(),
            is_folder: about.as_ref().is_some_and(fs::Metadata::is_dir),
            size: about.as_ref().map_or(0, fs::Metadata::len),
            changed: about.and_then(|a| a.modified().ok()),
        }
    };
    let entries = found.filter_map(Result::ok).take(MAX_ENTRIES).map(entry);
    entries
        .filter(|e| shows_hidden || !e.name.starts_with('.'))
        .filter(|e| e.is_folder || !only_folders)
        .collect()
}

fn size_text(bytes: u64) -> String {
    const STEP: f64 = 1024.0;
    let mut size = bytes as f64;
    let mut names = ["B", "KB", "MB", "GB", "TB"].into_iter();
    let mut name = names.next().unwrap_or_default();
    while size >= STEP
        && let Some(next) = names.next()
    {
        size /= STEP;
        name = next;
    }
    match size < 10.0 && name != "B" {
        true => format!("{size:.1} {name}"),
        false => format!("{size:.0} {name}"),
    }
}

fn day_of(time: SystemTime) -> String {
    const DAY: u64 = 86_400;
    const DAYS_BEFORE_EPOCH: i64 = 719_468;
    const DAYS_IN_ERA: i64 = 146_097;
    let seconds = time.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (seconds / DAY) as i64 + DAYS_BEFORE_EPOCH;
    let (era, day) = (days / DAYS_IN_ERA, days % DAYS_IN_ERA);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let shifted = (5 * day + 2) / 153;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year}-{month:02}-{:02}", day - (153 * shifted + 2) / 5 + 1)
}

fn age_text(time: SystemTime, now: SystemTime) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let past = now.duration_since(time).map_or(0, |d| d.as_secs());
    match (past / DAY, past / HOUR, past / MINUTE) {
        (0, 0, 0) => "just now".into(),
        (0, 0, minutes) => format!("{minutes} min ago"),
        (0, hours, _) => format!("{hours} h ago"),
        (1, ..) => "yesterday".into(),
        (days @ 2..7, ..) => format!("{days} days ago"),
        _ => day_of(time),
    }
}

fn icon_of(entry: &Entry) -> Icon {
    if entry.is_folder {
        return Icon::Folder;
    }
    match kind_of_name(&entry.name).split('/').next() {
        Some("image") => Icon::Picture,
        Some("audio") => Icon::Music,
        Some("video") => Icon::Film,
        _ => Icon::File,
    }
}

fn panel(size: (u32, u32)) -> Rect {
    let width = PANEL.0.min(size.0);
    let height = PANEL.1.min(size.1);
    let x = (size.0 - width) / 2;
    let y = (size.1 - height) / 2;
    Rect::new(x as i32, y as i32, width, height)
}

fn has_places(panel: Rect) -> bool {
    panel.width >= PLACES + NARROW
}

fn content(panel: Rect) -> Rect {
    let left = if has_places(panel) { PLACES } else { MARGIN as u32 };
    let top = TITLE_BAR + TOOLS;
    Rect::new(
        panel.x + left as i32,
        panel.y + top as i32,
        panel.width.saturating_sub(left + MARGIN as u32),
        panel.height.saturating_sub(top + FOOTER),
    )
}

fn list_area(panel: Rect) -> Rect {
    let content = content(panel);
    let height = content.height.saturating_sub(COLUMNS);
    Rect::new(content.x, content.y + COLUMNS as i32, content.width, height)
}

fn columns(area: Rect) -> [(Order, Rect); 3] {
    let is_narrow = area.width < NARROW;
    let time = if is_narrow { 0 } else { TIME_COLUMN };
    let size = if is_narrow { 0 } else { SIZE_COLUMN };
    let name = area.width.saturating_sub(time + size);
    let part = |x: u32, width: u32| Rect::new(area.x + x as i32, area.y, width, area.height);
    [
        (Order::Name, part(0, name)),
        (Order::Size, part(name, size)),
        (Order::Time, part(name + size, time)),
    ]
}

fn tool(panel: Rect, index: u32) -> Rect {
    let x = panel.x + MARGIN + (index * (TOOL + 2)) as i32;
    Rect::new(x, panel.y + TITLE_BAR as i32, TOOL, TOOL)
}

fn accept_button(panel: Rect) -> Rect {
    let x = panel.right() as i32 - MARGIN - BUTTON.0 as i32;
    let y = panel.bottom() as i32 - MARGIN - BUTTON.1 as i32;
    Rect::new(x, y, BUTTON.0, BUTTON.1)
}

fn cancel_button(panel: Rect) -> Rect {
    accept_button(panel).offset(-(BUTTON.0 as i32) - 10, 0)
}

fn name_field(panel: Rect) -> Rect {
    let cancel = cancel_button(panel);
    let x = content(panel).x;
    Rect::new(x, cancel.y, (cancel.x - MARGIN - x).max(0) as u32, BUTTON.1)
}

fn place_row(panel: Rect, index: usize) -> Rect {
    let y = panel.y + (TITLE_BAR + TOOLS) as i32 + index as i32 * PLACE_ROW as i32;
    Rect::new(panel.x + MARGIN - 6, y, PLACES - MARGIN as u32, PLACE_ROW)
}

impl Picker {
    pub fn new(mode: Mode, suggested: &str) -> Self {
        let home = home();
        let downloads = home.join("Downloads");
        let start = match mode {
            Mode::Save if downloads.is_dir() => downloads,
            _ => home,
        };
        let mut name = Field::default();
        name.set(suggested);
        let mut picker = Self {
            mode,
            folder: PathBuf::new(),
            entries: Vec::new(),
            places: places(),
            selected: BTreeSet::new(),
            cursor: None,
            first: 0,
            name,
            past: Vec::new(),
            future: Vec::new(),
            order: (Order::Name, false),
            typed: (String::new(), Instant::now()),
            over: Part::Nothing,
            grip: None,
            shows_hidden: false,
            is_confirming: false,
            last_click: None,
            opened: Instant::now(),
        };
        picker.show(start);
        picker
    }

    fn show(&mut self, folder: PathBuf) {
        self.entries = listing(&folder, self.shows_hidden, self.mode == Mode::Folder);
        self.folder = folder;
        self.sort();
        self.first = 0;
        self.is_confirming = false;
    }

    fn enter(&mut self, folder: PathBuf) {
        if folder != self.folder {
            self.past.push(self.folder.clone());
            self.future.clear();
        }
        self.show(folder);
    }

    fn sort(&mut self) {
        let (order, is_reversed) = self.order;
        self.entries.sort_by_cached_key(|e| e.name.to_lowercase());
        match order {
            Order::Name => {}
            Order::Size => self.entries.sort_by_key(|e| e.size),
            Order::Time => self.entries.sort_by_key(|e| std::cmp::Reverse(e.changed)),
        }
        if is_reversed {
            self.entries.reverse();
        }
        self.entries.sort_by_key(|e| !e.is_folder);
        self.selected.clear();
        self.cursor = None;
    }

    fn travel(&mut self, is_back: bool) {
        let from = if is_back { &mut self.past } else { &mut self.future };
        let Some(folder) = from.pop() else {
            return;
        };
        let left = self.folder.clone();
        let to = if is_back { &mut self.future } else { &mut self.past };
        to.push(left);
        self.show(folder);
    }

    fn up(&mut self) {
        if let Some(parent) = self.folder.parent() {
            self.enter(parent.to_path_buf());
        }
    }

    fn visible(size: (u32, u32)) -> usize {
        (list_area(panel(size)).height / ROW) as usize
    }

    fn crumbs(&self, panel: Rect) -> Vec<Crumb> {
        const LETTER: f32 = 7.4;
        let start = tool(panel, 3).x + 6;
        let room = panel.right() as i32 - MARGIN - start;
        let home = home();
        let mut folders: Vec<&Path> = self.folder.ancestors().collect();
        if self.folder.starts_with(&home) {
            folders.retain(|f| f.starts_with(&home));
        }
        let mut crumbs = Vec::new();
        let mut used = 0;
        for folder in folders {
            let label = match folder.file_name() {
                _ if folder == home => "Home".into(),
                Some(name) => name.to_string_lossy().into_owned(),
                None => "Computer".into(),
            };
            let wide = ((label.chars().count() as f32 * LETTER) as i32 + 16).min(200);
            if used + wide > room && !crumbs.is_empty() {
                break;
            }
            used += wide + 14;
            crumbs.push((label, folder.to_path_buf(), wide));
        }
        let mut x = start;
        let placed = crumbs.into_iter().rev().map(|(label, folder, wide)| {
            let area = Rect::new(x, panel.y + TITLE_BAR as i32, wide as u32, TOOL);
            x += wide + 14;
            Crumb { label, folder, area }
        });
        placed.collect()
    }

    fn thumb(&self, list: Rect) -> Option<Rect> {
        let (shown, all) = ((list.height / ROW) as usize, self.entries.len());
        if all <= shown || shown == 0 {
            return None;
        }
        let tall = (list.height * shown as u32 / all as u32).max(SHORTEST_THUMB);
        let free = (list.height - tall) as usize;
        let y = list.y + (free * self.first / (all - shown)) as i32;
        Some(Rect::new(list.right() as i32 - THUMB as i32 - 2, y, THUMB, tall))
    }

    fn part_at(&self, x: i32, y: i32, size: (u32, u32)) -> Part {
        let panel = panel(size);
        for (index, part) in [Part::Back, Part::Forward, Part::Up].into_iter().enumerate() {
            if tool(panel, index as u32).contains(x, y) {
                return part;
            }
        }
        if close_button(panel).contains(x, y) {
            return Part::Close;
        }
        if accept_button(panel).contains(x, y) {
            return Part::Accept;
        }
        if cancel_button(panel).contains(x, y) {
            return Part::Cancel;
        }
        if let Some(index) = self.crumbs(panel).iter().position(|c| c.area.contains(x, y)) {
            return Part::Crumb(index);
        }
        let places = if has_places(panel) { self.places.len() } else { 0 };
        if let Some(index) = (0..places).find(|i| place_row(panel, *i).contains(x, y)) {
            return Part::Place(index);
        }
        let list = list_area(panel);
        let header = Rect::new(list.x, list.y - COLUMNS as i32, list.width, COLUMNS);
        if let Some((order, _)) = columns(header).into_iter().find(|(_, area)| area.contains(x, y)) {
            return Part::Sort(order);
        }
        if !list.contains(x, y) {
            return Part::Nothing;
        }
        if self.thumb(list).is_some_and(|t| x >= t.x - 3) {
            return Part::Track(y);
        }
        let index = self.first + ((y - list.y) as u32 / ROW) as usize;
        match index < self.entries.len() && index < self.first + Self::visible(size) {
            true => Part::Entry(index),
            false => Part::Nothing,
        }
    }

    pub fn moved(&mut self, (x, y): (i32, i32), size: (u32, u32)) -> bool {
        if let Some(grip) = self.grip {
            return self.drag_to(y - grip, size);
        }
        let over = match self.part_at(x, y, size) {
            Part::Track(_) => Part::Nothing,
            part => part,
        };
        std::mem::replace(&mut self.over, over) != over
    }

    pub const fn released(&mut self) {
        self.grip = None;
    }

    fn drag_to(&mut self, top: i32, size: (u32, u32)) -> bool {
        let list = list_area(panel(size));
        let Some(thumb) = self.thumb(list) else {
            return false;
        };
        let free = (list.height - thumb.height).max(1) as usize;
        let most = self.entries.len().saturating_sub(Self::visible(size));
        let at = (top - list.y).clamp(0, free as i32) as usize;
        let first = (at * most + free / 2) / free;
        std::mem::replace(&mut self.first, first) != first
    }

    fn grab(&mut self, y: i32, size: (u32, u32)) {
        let Some(thumb) = self.thumb(list_area(panel(size))) else {
            return;
        };
        let is_on_thumb = (thumb.y..thumb.bottom() as i32).contains(&y);
        let grip = if is_on_thumb {
            y - thumb.y
        } else {
            thumb.height as i32 / 2
        };
        self.grip = Some(grip);
        self.drag_to(y - grip, size);
    }

    fn sort_by(&mut self, order: Order) {
        let (before, is_reversed) = self.order;
        self.order = (order, before == order && !is_reversed);
        self.sort();
    }

    fn jump(&mut self, letter: char, size: (u32, u32)) {
        let now = Instant::now();
        if now - self.typed.1 > FORGETS_TYPED {
            self.typed.0.clear();
        }
        self.typed.0.extend(letter.to_lowercase());
        self.typed.1 = now;
        let wanted = &self.typed.0;
        if let Some(index) = self
            .entries
            .iter()
            .position(|e| e.name.to_lowercase().starts_with(wanted))
        {
            self.select(index, false);
            self.reveal(index, size);
        }
    }

    fn reveal(&mut self, index: usize, size: (u32, u32)) {
        let visible = Self::visible(size).max(1);
        self.first = self.first.clamp(index.saturating_sub(visible - 1), index);
    }

    fn select(&mut self, index: usize, adds: bool) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        if adds && self.mode == (Mode::Open { multiple: true }) {
            if !self.selected.remove(&index) {
                self.selected.insert(index);
            }
        } else {
            self.selected = BTreeSet::from([index]);
        }
        if self.mode == Mode::Save && !entry.is_folder {
            self.name.set(&entry.name);
        }
        self.cursor = Some(index);
        self.is_confirming = false;
    }

    fn accept(&mut self) -> Choice {
        let chosen: Vec<&Entry> = self.selected.iter().filter_map(|i| self.entries.get(*i)).collect();
        let folder = match chosen.as_slice() {
            [only] if only.is_folder => Some(self.folder.join(&only.name)),
            _ => None,
        };
        match self.mode {
            Mode::Folder => Choice::Chosen(vec![folder.unwrap_or_else(|| self.folder.clone())]),
            Mode::Open { .. } => {
                if let Some(folder) = folder {
                    self.enter(folder);
                    return Choice::Stay;
                }
                let files = chosen.iter().filter(|e| !e.is_folder);
                let paths: Vec<PathBuf> = files.map(|e| self.folder.join(&e.name)).collect();
                match paths.is_empty() {
                    true => Choice::Stay,
                    false => Choice::Chosen(paths),
                }
            }
            Mode::Save => self.save(),
        }
    }

    fn save(&mut self) -> Choice {
        let name = self.name.text().trim();
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return Choice::Stay;
        }
        let path = self.folder.join(name);
        if path.is_dir() {
            self.enter(path);
            return Choice::Stay;
        }
        if path.exists() && !std::mem::replace(&mut self.is_confirming, true) {
            return Choice::Stay;
        }
        Choice::Chosen(vec![path])
    }

    pub fn click(&mut self, (x, y): (i32, i32), size: (u32, u32), adds: bool) -> Choice {
        if self.opened.elapsed() < SETTLE {
            return Choice::Stay;
        }
        match self.part_at(x, y, size) {
            Part::Back => self.travel(true),
            Part::Forward => self.travel(false),
            Part::Up => self.up(),
            Part::Crumb(index) => {
                if let Some(crumb) = self.crumbs(panel(size)).into_iter().nth(index) {
                    self.enter(crumb.folder);
                }
            }
            Part::Place(index) => {
                if let Some(place) = self.places.get(index) {
                    self.enter(place.folder.clone());
                }
            }
            Part::Sort(order) => self.sort_by(order),
            Part::Track(y) => self.grab(y, size),
            Part::Cancel | Part::Close => return Choice::Cancel,
            Part::Accept => return self.accept(),
            Part::Entry(index) => {
                let now = Instant::now();
                let before = self.last_click.replace((now, index));
                let is_double = before.is_some_and(|(at, last)| last == index && now - at < DOUBLE_CLICK);
                if !is_double {
                    self.select(index, adds);
                    return Choice::Stay;
                }
                self.last_click = None;
                self.selected = BTreeSet::from([index]);
                return self.open_selected();
            }
            Part::Nothing => {}
        }
        Choice::Stay
    }

    fn open_selected(&mut self) -> Choice {
        let folder = self.cursor.and_then(|i| self.entries.get(i)).filter(|e| e.is_folder);
        match folder {
            Some(entry) => {
                let folder = self.folder.join(&entry.name);
                self.enter(folder);
                Choice::Stay
            }
            None => self.accept(),
        }
    }

    fn step(&mut self, down: bool, size: (u32, u32)) {
        let last = self.entries.len().saturating_sub(1);
        let next = match self.cursor {
            Some(at) if down => (at + 1).min(last),
            Some(at) => at.saturating_sub(1),
            None => 0,
        };
        self.select(next, false);
        self.reveal(next, size);
    }

    pub fn wheel(&mut self, steps: i32, size: (u32, u32)) {
        let most = self.entries.len().saturating_sub(Self::visible(size));
        self.first = self.first.saturating_add_signed(steps as isize).min(most);
    }

    pub fn key(&mut self, key: Key, held: Held, size: (u32, u32)) -> Choice {
        match key {
            Key::Escape => return Choice::Cancel,
            _ if self.opened.elapsed() < SETTLE => {}
            Key::Enter if self.mode == Mode::Save => return self.save(),
            Key::Enter => return self.open_selected(),
            Key::Up => self.step(false, size),
            Key::Down => self.step(true, size),
            Key::Ctrl('h') => {
                self.shows_hidden = !self.shows_hidden;
                self.show(self.folder.clone());
            }
            Key::Ctrl('a') if self.mode == (Mode::Open { multiple: true }) => {
                let files = self.entries.iter().enumerate().filter(|(_, e)| !e.is_folder);
                self.selected = files.map(|(index, _)| index).collect();
            }
            key if self.mode == Mode::Save => {
                self.is_confirming &= !self.name.key(key, held);
            }
            Key::Backspace => self.up(),
            Key::Char(letter) => self.jump(letter, size),
            _ => {}
        }
        Choice::Stay
    }

    fn title(&self) -> &'static str {
        match self.mode {
            Mode::Open { multiple: false } => "Open a file",
            Mode::Open { multiple: true } => "Open files",
            Mode::Folder => "Choose a folder",
            Mode::Save => "Save the file",
        }
    }

    fn verb(&self) -> &'static str {
        match self.mode {
            Mode::Open { .. } => "Open",
            Mode::Folder => "Choose",
            Mode::Save if self.is_confirming => "Replace",
            Mode::Save => "Save",
        }
    }

    fn draw_tools(&self, brush: &mut Brush, theme: &Theme, panel: Rect) {
        let tools = [
            (Part::Back, Icon::Back, !self.past.is_empty()),
            (Part::Forward, Icon::Forward, !self.future.is_empty()),
            (Part::Up, Icon::Up, self.folder.parent().is_some()),
        ];
        for (index, (part, icon, is_usable)) in tools.into_iter().enumerate() {
            let area = tool(panel, index as u32);
            if is_usable && self.over == part {
                brush.round(area, 5, theme.hover);
            }
            let color = if is_usable { theme.text } else { theme.disabled };
            brush.icon(icon, area, 15.0, color);
        }
        let crumbs = self.crumbs(panel);
        let last = crumbs.len().saturating_sub(1);
        for (index, crumb) in crumbs.iter().enumerate() {
            if self.over == Part::Crumb(index) {
                brush.round(crumb.area, 5, theme.hover);
            }
            let color = if index == last { theme.text } else { theme.muted };
            let wide = text_width(brush.faces(), &crumb.label, TEXT_SIZE).min(crumb.area.width as f32 - 8.0);
            let inset = ((crumb.area.width as f32 - wide) / 2.0) as i32;
            let room = crumb.area.width.saturating_sub(inset as u32);
            let text = Rect::new(crumb.area.x + inset, crumb.area.y, room, crumb.area.height);
            brush.label(&crumb.label, text, TEXT_SIZE, color);
            if index < last {
                let arrow = Rect::new(crumb.area.right() as i32 + 1, crumb.area.y, 12, crumb.area.height);
                brush.icon(Icon::More, arrow, 10.0, theme.muted);
            }
        }
    }

    fn draw_places(&self, brush: &mut Brush, theme: &Theme, panel: Rect) {
        for (index, place) in self.places.iter().enumerate() {
            let row = place_row(panel, index);
            let is_here = place.folder == self.folder;
            if is_here || self.over == Part::Place(index) {
                brush.round(row, 5, if is_here { theme.pressed } else { theme.hover });
            }
            let color = if is_here { theme.accent } else { theme.muted };
            brush.icon(place.icon, Rect::new(row.x + 8, row.y, 16, row.height), 15.0, color);
            let text = Rect::new(row.x + 32, row.y, row.width - 36, row.height);
            brush.label(place.label, text, TEXT_SIZE, theme.text);
        }
    }

    fn draw_header(&self, brush: &mut Brush, theme: &Theme, list: Rect) {
        let header = Rect::new(list.x, list.y - COLUMNS as i32, list.width, COLUMNS);
        for (order, area) in columns(header) {
            if area.is_empty() {
                continue;
            }
            let is_chosen = self.order.0 == order;
            let color = match is_chosen || self.over == Part::Sort(order) {
                true => theme.text,
                false => theme.muted,
            };
            let label = match order {
                Order::Name => "Name",
                Order::Size => "Size",
                Order::Time => "Modified",
            };
            let text = Rect::new(area.x + 10, area.y, area.width - 10, area.height);
            brush.label(label, text, SMALL, color);
            if is_chosen {
                let wide = text_width(brush.faces(), label, SMALL) as i32;
                let icon = if self.order.1 { Icon::Up } else { Icon::Down };
                brush.icon(
                    icon,
                    Rect::new(text.x + wide + 5, area.y, 10, area.height),
                    9.0,
                    theme.muted,
                );
            }
        }
        brush.fill(Rect::new(list.x, list.y - 1, list.width, 1), theme.edge);
    }

    fn draw_entries(&self, brush: &mut Brush, theme: &Theme, list: Rect, visible: usize) {
        let now = SystemTime::now();
        let rows = self.entries.iter().enumerate().skip(self.first).take(visible);
        for (position, (index, entry)) in rows.enumerate() {
            let y = list.y + position as i32 * ROW as i32;
            let row = Rect::new(list.x + 3, y + 1, list.width - THUMB - 8, ROW - 2);
            let is_selected = self.selected.contains(&index);
            if is_selected {
                brush.round(row, 5, theme.accent);
            } else if self.over == Part::Entry(index) {
                brush.round(row, 5, theme.hover);
            }
            let (color, faint) = match is_selected {
                true => (theme.accent_text, theme.accent_text),
                false => (theme.text, theme.muted),
            };
            let tint = if entry.is_folder && !is_selected {
                theme.accent
            } else {
                faint
            };
            brush.icon(icon_of(entry), Rect::new(row.x + 7, row.y, 16, row.height), 15.0, tint);
            let [(_, name), (_, size), (_, time)] = columns(Rect::new(list.x, row.y, list.width, row.height));
            let text = Rect::new(name.x + 34, name.y, name.width.saturating_sub(40), name.height);
            brush.label(&entry.name, text, TEXT_SIZE, color);
            if !entry.is_folder && !size.is_empty() {
                let text = Rect::new(size.x + 10, size.y, size.width - 10, size.height);
                brush.label(&size_text(entry.size), text, SMALL, faint);
            }
            if let Some(changed) = entry.changed.filter(|_| !time.is_empty()) {
                let text = Rect::new(time.x + 10, time.y, time.width - 10, time.height);
                brush.label(&age_text(changed, now), text, SMALL, faint);
            }
        }
        if self.entries.is_empty() {
            let middle = Rect::new(list.x + 20, list.y + 24, list.width.saturating_sub(40), ROW);
            brush.label("This folder is empty", middle, TEXT_SIZE, theme.muted);
        }
        if let Some(thumb) = self.thumb(list) {
            let color = if self.grip.is_some() { theme.muted } else { theme.edge };
            brush.round(thumb, THUMB / 2, color);
        }
    }

    fn summary(&self) -> String {
        let chosen: Vec<&Entry> = self.selected.iter().filter_map(|i| self.entries.get(*i)).collect();
        match chosen.as_slice() {
            [] => String::new(),
            [only] => only.name.clone(),
            many => {
                let size = many.iter().filter(|e| !e.is_folder).map(|e| e.size).sum();
                format!("{} selected, {}", many.len(), size_text(size))
            }
        }
    }

    pub fn draw(&self, brush: &mut Brush, theme: &Theme, size: (u32, u32)) {
        let panel = panel(size);
        brush.fill(Rect::sized(size.0, size.1), theme.veil);
        draw_panel(brush, theme, panel, self.over == Part::Close);
        let title = Rect::new(panel.x + MARGIN + 6, panel.y, panel.width.saturating_sub(80), TITLE_BAR);
        brush.label(self.title(), title, TITLE_SIZE, theme.text);
        self.draw_tools(brush, theme, panel);
        if has_places(panel) {
            self.draw_places(brush, theme, panel);
        }
        let content = content(panel);
        brush.round(content, 6, theme.view);
        brush.ring(content, 6, theme.edge);
        let list = list_area(panel);
        self.draw_header(brush, theme, list);
        self.draw_entries(brush, theme, list, Self::visible(size));
        let field = name_field(panel);
        if self.mode == Mode::Save {
            brush.round(field, 5, theme.view);
            brush.ring(field, 5, theme.accent);
            let inside = Rect::new(field.x + 10, field.y, field.width.saturating_sub(20), field.height);
            self.name.draw(brush, theme, inside, TEXT_SIZE, true);
        } else {
            brush.label(&self.summary(), field, TEXT_SIZE, theme.muted);
        }
        let over = |part: Part| self.over == part;
        draw_button(
            brush,
            theme,
            cancel_button(panel),
            "Cancel",
            (false, over(Part::Cancel)),
        );
        draw_button(
            brush,
            theme,
            accept_button(panel),
            self.verb(),
            (true, over(Part::Accept)),
        );
    }
}

struct Gathered {
    files: Vec<PickedFile>,
    room: usize,
}

impl Gathered {
    fn take(&mut self, path: &Path, shown: String, depth: usize) -> Option<()> {
        let about = fs::metadata(path).ok()?;
        if about.is_dir() {
            if depth < MAX_DEPTH {
                for entry in fs::read_dir(path).ok()?.filter_map(Result::ok) {
                    let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
                    let inside = format!("{shown}/{}", entry.file_name().to_string_lossy());
                    if !is_link {
                        self.take(&entry.path(), inside, depth + 1)?;
                    }
                }
            }
            return Some(());
        }
        if !about.is_file() || self.files.len() >= MAX_FILES {
            return None;
        }
        let mut bytes = Vec::new();
        let limit = self.room as u64 + 1;
        fs::File::open(path).ok()?.take(limit).read_to_end(&mut bytes).ok()?;
        self.room = self.room.checked_sub(bytes.len())?;
        let kind = kind_of_name(&shown).into();
        self.files.push(PickedFile {
            path: shown,
            kind,
            bytes,
        });
        Some(())
    }
}

pub fn gather(paths: &[PathBuf]) -> Option<Vec<PickedFile>> {
    let mut gathered = Gathered {
        files: Vec::new(),
        room: MAX_PICKED_BYTES,
    };
    for path in paths {
        let name = path.file_name()?.to_string_lossy().into_owned();
        gathered.take(path, name, 0)?;
    }
    Some(gathered.files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_days_are_readable() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(52 << 20), "52 MB");
        let at = |seconds: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        assert_eq!(day_of(at(0)), "1970-01-01");
        assert_eq!(day_of(at(951_782_400)), "2000-02-29");
        assert_eq!(day_of(at(1_798_588_800)), "2026-12-30");
        assert_eq!(age_text(at(1_000_000), at(1_000_030)), "just now");
        assert_eq!(age_text(at(1_000_000), at(1_007_300)), "2 h ago");
        assert_eq!(age_text(at(1_000_000), at(1_100_000)), "yesterday");
    }
}
