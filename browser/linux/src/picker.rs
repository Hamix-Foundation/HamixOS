use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hxdraw::{Color, Rect};
use hxkeymap::Key;
use hxweb_wire::{MAX_PICKED_BYTES, PickedFile};
use nook_browser_core::kind_of_name;

use crate::brush::{Brush, SMALL, TEXT_SIZE, middle, text_width};
use crate::field::{Field, Held};
use crate::icons::Icon;
use crate::theme::Theme;

const PANEL: (u32, u32) = (680, 480);
const MARGIN: i32 = 12;
const ROW: u32 = 26;
const HEADER: u32 = 44;
const FOOTER: u32 = 50;
const PLACES: u32 = 150;
const BUTTON: (u32, u32) = (96, 30);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const SETTLE: Duration = Duration::from_millis(500);
const DIM: Color = Color(0x9900_0000);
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
    Up,
    Place(usize),
    Entry(usize),
    Cancel,
    Accept,
    Nothing,
}

struct Entry {
    name: String,
    is_folder: bool,
}

pub struct Picker {
    mode: Mode,
    folder: PathBuf,
    entries: Vec<Entry>,
    places: Vec<(&'static str, PathBuf)>,
    selected: BTreeSet<usize>,
    cursor: Option<usize>,
    first: usize,
    name: Field,
    shows_hidden: bool,
    is_confirming: bool,
    last_click: Option<(Instant, usize)>,
    opened: Instant,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn places() -> Vec<(&'static str, PathBuf)> {
    let home = home();
    let mut found = vec![("Home", home.clone())];
    for name in ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"] {
        let folder = home.join(name);
        if folder.is_dir() {
            found.push((name, folder));
        }
    }
    found.push(("Computer", PathBuf::from("/")));
    found
}

fn listing(folder: &Path, shows_hidden: bool, only_folders: bool) -> Vec<Entry> {
    let Ok(found) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = found
        .filter_map(Result::ok)
        .take(MAX_ENTRIES)
        .map(|e| Entry {
            name: e.file_name().to_string_lossy().into_owned(),
            is_folder: e.path().is_dir(),
        })
        .filter(|e| shows_hidden || !e.name.starts_with('.'))
        .filter(|e| e.is_folder || !only_folders)
        .collect();
    entries.sort_by_cached_key(|e| (!e.is_folder, e.name.to_lowercase()));
    entries
}

fn panel(size: (u32, u32)) -> Rect {
    let width = PANEL.0.min(size.0);
    let height = PANEL.1.min(size.1);
    let x = (size.0 - width) / 2;
    let y = (size.1 - height) / 2;
    Rect::new(x as i32, y as i32, width, height)
}

fn list_area(panel: Rect) -> Rect {
    Rect::new(
        panel.x + PLACES as i32,
        panel.y + HEADER as i32,
        panel.width.saturating_sub(PLACES + MARGIN as u32),
        panel.height.saturating_sub(HEADER + FOOTER),
    )
}

fn up_button(panel: Rect) -> Rect {
    Rect::new(panel.x + MARGIN, panel.y + 7, 60, BUTTON.1)
}

fn accept_button(panel: Rect) -> Rect {
    let x = panel.right() as i32 - MARGIN - BUTTON.0 as i32;
    let y = panel.bottom() as i32 - MARGIN + 2 - BUTTON.1 as i32;
    Rect::new(x, y, BUTTON.0, BUTTON.1)
}

fn cancel_button(panel: Rect) -> Rect {
    let accept = accept_button(panel);
    accept.offset(-(BUTTON.0 as i32) - MARGIN, 0)
}

fn name_field(panel: Rect) -> Rect {
    let cancel = cancel_button(panel);
    let x = panel.x + MARGIN;
    Rect::new(x, cancel.y, (cancel.x - MARGIN - x).max(0) as u32, BUTTON.1)
}

fn place_row(panel: Rect, index: usize) -> Rect {
    let y = panel.y + HEADER as i32 + index as i32 * ROW as i32;
    Rect::new(panel.x + 6, y, PLACES - MARGIN as u32, ROW)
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
            shows_hidden: false,
            is_confirming: false,
            last_click: None,
            opened: Instant::now(),
        };
        picker.enter(start);
        picker
    }

    fn enter(&mut self, folder: PathBuf) {
        self.entries = listing(&folder, self.shows_hidden, self.mode == Mode::Folder);
        self.folder = folder;
        self.selected.clear();
        self.cursor = None;
        self.first = 0;
        self.is_confirming = false;
    }

    fn up(&mut self) {
        if let Some(parent) = self.folder.parent() {
            self.enter(parent.to_path_buf());
        }
    }

    fn visible(size: (u32, u32)) -> usize {
        (list_area(panel(size)).height / ROW) as usize
    }

    fn part_at(&self, x: i32, y: i32, size: (u32, u32)) -> Part {
        let panel = panel(size);
        if up_button(panel).contains(x, y) {
            return Part::Up;
        }
        if accept_button(panel).contains(x, y) {
            return Part::Accept;
        }
        if cancel_button(panel).contains(x, y) {
            return Part::Cancel;
        }
        if let Some(index) = (0..self.places.len()).find(|i| place_row(panel, *i).contains(x, y)) {
            return Part::Place(index);
        }
        let list = list_area(panel);
        if list.contains(x, y) {
            let index = self.first + ((y - list.y) as u32 / ROW) as usize;
            if index < self.entries.len() && index < self.first + Self::visible(size) {
                return Part::Entry(index);
            }
        }
        Part::Nothing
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
            Part::Up => self.up(),
            Part::Place(index) => {
                if let Some((_, folder)) = self.places.get(index) {
                    self.enter(folder.clone());
                }
            }
            Part::Cancel => return Choice::Cancel,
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
        let visible = Self::visible(size).max(1);
        self.first = self.first.clamp(next.saturating_sub(visible - 1), next);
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
                self.enter(self.folder.clone());
            }
            Key::Ctrl('a') if self.mode == (Mode::Open { multiple: true }) => {
                let files = self.entries.iter().enumerate().filter(|(_, e)| !e.is_folder);
                self.selected = files.map(|(index, _)| index).collect();
            }
            key if self.mode == Mode::Save => {
                self.is_confirming &= !self.name.key(key, held);
            }
            Key::Backspace => self.up(),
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

    pub fn draw(&self, brush: &mut Brush, theme: &Theme, size: (u32, u32)) {
        let panel = panel(size);
        brush.fill(Rect::sized(size.0, size.1), DIM);
        brush.shadow(panel, 6, 24);
        brush.round(panel, 6, theme.bar);
        brush.ring(panel, 6, theme.edge);
        let button = |brush: &mut Brush, area: Rect, label: &str, is_main: bool| {
            brush.round(area, 4, if is_main { theme.accent } else { theme.popover });
            brush.ring(area, 4, theme.edge);
            let width = text_width(brush.faces(), label, TEXT_SIZE);
            let left = area.x as f32 + (area.width as f32 - width) / 2.0;
            let color = if is_main { theme.accent_text } else { theme.text };
            brush.text(label, (left, middle(area, TEXT_SIZE)), TEXT_SIZE, color);
        };
        button(brush, up_button(panel), "Up", false);
        let header = Rect::new(panel.x + 84, panel.y, panel.width.saturating_sub(230), HEADER);
        brush.label(&self.folder.to_string_lossy(), header, TEXT_SIZE, theme.text);
        let title = Rect::new(panel.right() as i32 - 130, panel.y, 120, HEADER);
        brush.label(self.title(), title, SMALL, theme.muted);
        for (index, (label, place)) in self.places.iter().enumerate() {
            let row = place_row(panel, index);
            if *place == self.folder {
                brush.round(row, 3, theme.pressed);
            }
            brush.icon(Icon::Folder, Rect::new(row.x + 6, row.y, 16, ROW), 14.0, theme.muted);
            let text = Rect::new(row.x + 28, row.y, row.width - 32, ROW);
            brush.label(label, text, TEXT_SIZE, theme.text);
        }
        let list = list_area(panel);
        brush.fill(list, theme.view);
        brush.ring(list, 0, theme.edge);
        let rows = self.entries.iter().enumerate().skip(self.first);
        for (position, (index, entry)) in rows.take(Self::visible(size)).enumerate() {
            let y = list.y + position as i32 * ROW as i32;
            let is_selected = self.selected.contains(&index);
            if is_selected {
                brush.fill(Rect::new(list.x + 1, y, list.width - 2, ROW), theme.accent);
            }
            let color = if is_selected { theme.accent_text } else { theme.text };
            let icon = if entry.is_folder { Icon::Folder } else { Icon::File };
            brush.icon(icon, Rect::new(list.x + 8, y, 16, ROW), 14.0, color);
            let text = Rect::new(list.x + 32, y, list.width.saturating_sub(40), ROW);
            brush.label(&entry.name, text, TEXT_SIZE, color);
        }
        if self.mode == Mode::Save {
            let field = name_field(panel);
            brush.round(field, 4, theme.view);
            brush.ring(field, 4, theme.accent);
            let inside = Rect::new(field.x + 8, field.y, field.width.saturating_sub(16), field.height);
            self.name.draw(brush, theme, inside, TEXT_SIZE, true);
        }
        button(brush, cancel_button(panel), "Cancel", false);
        button(brush, accept_button(panel), self.verb(), true);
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
