use std::cmp::Ordering;

use crate::draw::{bar, bytes, duration, spark};
use crate::screen::{Rect, Screen, Style};
use crate::stats::{Gpu, Process, Stats};
use crate::theme;

const MIN_WIDTH: usize = 40;
const MIN_HEIGHT: usize = 12;
const LABEL: usize = 5;
const CORE_LABEL: usize = 4;
const PERCENT: usize = 5;
const MIN_GPU_BAR: usize = 6;
const MIN_CPU_ROWS: usize = 3;
const DELAY_STEP_MS: u64 = 250;
const MIN_DELAY_MS: u64 = 250;
const MAX_DELAY_MS: u64 = 10_000;
const DIALOG_WIDTH: usize = 46;
const DIALOG_HEIGHT: usize = 6;
const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;
const SELECTED_MARK: char = '▌';
const SYSTEM_MARK: char = '·';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Pid,
    Program,
    User,
    Memory,
    Cpu,
}

const SORTS: [Sort; 5] = [Sort::Pid, Sort::Program, Sort::User, Sort::Memory, Sort::Cpu];

impl Sort {
    const fn name(self) -> &'static str {
        match self {
            Self::Pid => "pid",
            Self::Program => "program",
            Self::User => "user",
            Self::Memory => "memory",
            Self::Cpu => "cpu",
        }
    }

    fn next(self) -> Self {
        let at = SORTS.iter().position(|&s| s == self).unwrap_or(0);
        SORTS[(at + 1) % SORTS.len()]
    }

    fn order(self, a: &Process, b: &Process) -> Ordering {
        match self {
            Self::Pid => a.pid.cmp(&b.pid).then(a.command.cmp(&b.command)),
            Self::Program => a.command.cmp(&b.command),
            Self::User => a.user.cmp(&b.user).then(a.pid.cmp(&b.pid)),
            Self::Memory => b.memory.cmp(&a.memory),
            Self::Cpu => b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Quit,
    Faster,
    Slower,
    NextSort,
    Reverse,
    Filter,
    Terminate,
    Kill,
    ToggleSystem,
    Confirm,
    Cancel,
    SortBy(Sort),
}

#[derive(Clone)]
pub struct Confirm {
    pub pid: i32,
    pub name: String,
    pub signal: i32,
}

struct Zone {
    area: Rect,
    action: Action,
}

struct Shown {
    pid: i32,
    name: String,
    system: bool,
}

pub struct View {
    pub sort: Sort,
    pub reverse: bool,
    pub delay_ms: u64,
    pub filter: String,
    pub filtering: bool,
    pub show_system: bool,
    pub selecting: bool,
    pub confirm: Option<Confirm>,
    pub notice: Option<String>,
    selected: usize,
    scroll: usize,
    shown: Vec<Shown>,
    list: Rect,
    zones: Vec<Zone>,
}

struct Columns {
    pid: usize,
    program: usize,
    user: usize,
    state: usize,
    memory: usize,
    cpu: usize,
    bar: usize,
}

impl Columns {
    fn fit(width: usize) -> Self {
        let (pid, user, state, memory, cpu) = (7, 9, 2, 8, 7);
        let bar = if width >= 70 { 10 } else { 0 };
        let user = if width >= pid + user + state + memory + cpu + bar + 12 {
            user
        } else {
            0
        };
        let program = width.saturating_sub(1 + pid + user + state + memory + cpu + bar).max(4);
        Self {
            pid,
            program,
            user,
            state,
            memory,
            cpu,
            bar,
        }
    }
}

fn pad(text: &str, width: usize) -> String {
    let mut out: String = text.chars().take(width).collect();
    let length = out.chars().count();
    out.extend(std::iter::repeat_n(' ', width - length));
    out
}

fn pad_left(text: &str, width: usize) -> String {
    let length = text.chars().count().min(width);
    let mut out: String = std::iter::repeat_n(' ', width - length).collect();
    out.extend(text.chars().take(width));
    out
}

fn rate(bytes_per_second: f64) -> String {
    format!("{}/s", bytes(bytes_per_second as u64))
}

fn scaled(history: &std::collections::VecDeque<f32>, width: usize) -> Vec<f32> {
    let visible: Vec<f32> = history.iter().rev().take(width).rev().copied().collect();
    let peak = visible.iter().copied().fold(0.0, f32::max);
    match peak > 0.0 {
        true => visible.iter().map(|v| v / peak).collect(),
        false => visible,
    }
}

fn percent(fraction: f32) -> String {
    format!("{:>4.0}%", fraction * 100.0)
}

impl View {
    pub fn new(delay_ms: u64) -> Self {
        Self {
            sort: Sort::Cpu,
            reverse: false,
            delay_ms,
            filter: String::new(),
            filtering: false,
            show_system: true,
            selecting: true,
            confirm: None,
            notice: None,
            selected: 0,
            scroll: 0,
            shown: Vec::new(),
            list: Rect::default(),
            zones: Vec::new(),
        }
    }

    pub fn faster(&mut self) {
        self.delay_ms = self.delay_ms.saturating_sub(DELAY_STEP_MS).max(MIN_DELAY_MS);
    }

    pub fn slower(&mut self) {
        self.delay_ms = (self.delay_ms + DELAY_STEP_MS).min(MAX_DELAY_MS);
    }

    pub fn next_sort(&mut self) {
        self.sort = self.sort.next();
    }

    pub fn sort_by(&mut self, sort: Sort) {
        match self.sort == sort {
            true => self.reverse = !self.reverse,
            false => (self.sort, self.reverse) = (sort, false),
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let last = self.shown.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
    }

    pub fn select_first(&mut self) {
        self.selected = 0;
    }

    pub fn select_last(&mut self) {
        self.selected = self.shown.len().saturating_sub(1);
    }

    pub const fn page(&self) -> isize {
        self.list.height.saturating_sub(1) as isize
    }

    fn ask(&mut self, signal: i32) {
        let Some(row) = self.shown.get(self.selected) else {
            return;
        };
        match row.system {
            true => self.notice = Some(format!("{} is a system server, it takes no signals", row.name)),
            false => {
                self.confirm = Some(Confirm {
                    pid: row.pid,
                    name: row.name.clone(),
                    signal,
                });
            }
        }
    }

    pub fn ask_terminate(&mut self) {
        self.ask(SIGTERM);
    }

    pub fn ask_kill(&mut self) {
        self.ask(SIGKILL);
    }

    pub fn click(&mut self, x: usize, y: usize) -> Option<Action> {
        if let Some(zone) = self.zones.iter().rev().find(|z| z.area.contains(x, y)) {
            return Some(zone.action);
        }
        if self.confirm.is_none() && self.list.contains(x, y) {
            let row = self.scroll + (y - self.list.y);
            if row < self.shown.len() {
                self.selected = row;
            }
        }
        None
    }

    fn zone(&mut self, area: Rect, action: Action) {
        self.zones.push(Zone { area, action });
    }

    pub fn draw(&mut self, screen: &mut Screen, stats: &Stats) {
        screen.clear();
        self.zones.clear();
        let (width, height) = (screen.width, screen.height);
        if width < MIN_WIDTH || height < MIN_HEIGHT {
            let text = format!("hxtop needs {MIN_WIDTH}x{MIN_HEIGHT}, have {width}x{height}");
            screen.text(0, 0, &text, Style::PLAIN, width);
            return;
        }
        self.draw_header(screen, stats);
        let cores = stats.cores.len().max(1);
        let cpu_rows = cores.min(height / 4).max(MIN_CPU_ROWS);
        let split = (width * 9 / 20).max(30).min(width - 10);
        self.draw_cpu(screen, Rect::new(0, 2, width, cpu_rows), split, stats);
        let mut y = 2 + cpu_rows + 1;
        self.draw_memory(screen, y, split, stats);
        y += 1;
        for gpu in &stats.gpus {
            Self::draw_gpu(screen, y, split, gpu);
            y += 1;
        }
        self.draw_network(screen, y, split, stats);
        y += 2;
        let table = Rect::new(0, y, width, height.saturating_sub(y + 1));
        self.draw_processes(screen, table, stats);
        self.draw_footer(screen, stats);
        if let Some(confirm) = self.confirm.clone() {
            self.draw_dialog(screen, &confirm);
        }
    }

    fn draw_header(&mut self, screen: &mut Screen, stats: &Stats) {
        let width = screen.width;
        screen.paint(Rect::new(0, 0, width, 1), theme::ACCENT);
        let strong = Style::fg(theme::ON_ACCENT).bold().on(theme::ACCENT);
        let soft = Style::fg(theme::ON_ACCENT).on(theme::ACCENT);
        let mut x = screen.text(1, 0, "hxtop", strong, width) + 3;
        let about = format!("{}  up {}", stats.host, duration(stats.uptime_ms));
        x += screen.text(x, 0, &about, soft, width.saturating_sub(x)) + 2;
        let delay = format!(" {:.2}s ", self.delay_ms as f64 / 1000.0);
        let controls = 2 + delay.chars().count() + 2;
        let right = width.saturating_sub(controls + 1);
        if !stats.model.is_empty() && x + stats.model.chars().count() + 2 < right {
            let cores = format!("{} ×{}", stats.model, stats.cores.len().max(1));
            screen.text(x, 0, &cores, soft, right.saturating_sub(x + 1));
        }
        screen.text(right, 0, "‹", strong, 1);
        self.zone(Rect::new(right, 0, 2, 1), Action::Slower);
        let after = right + 1 + screen.text(right + 1, 0, &delay, soft, delay.chars().count());
        screen.text(after, 0, "›", strong, 1);
        self.zone(Rect::new(after - 1, 0, 2, 1), Action::Faster);
    }

    fn label(screen: &mut Screen, y: usize, text: &str) {
        screen.text(1, y, text, Style::fg(theme::DIM), LABEL - 1);
    }

    fn draw_cpu(&mut self, screen: &mut Screen, area: Rect, split: usize, stats: &Stats) {
        Self::label(screen, area.y, "cpu");
        let left = Rect::new(LABEL, area.y, split - LABEL, area.height);
        let columns = stats.cores.len().div_ceil(area.height).max(1);
        let column_width = left.width / columns;
        for (index, &load) in stats.cores.iter().enumerate() {
            let (column, row) = (index / area.height, index % area.height);
            let x = left.x + column * column_width;
            core_line(screen, x, left.y + row, column_width.saturating_sub(1), index, load);
        }
        let graph_x = split + 2;
        let graph_width = area.width.saturating_sub(graph_x + 1);
        let total = format!("{:.0}%", stats.cpu * 100.0);
        let total_style = Style::fg(theme::level(stats.cpu)).bold();
        let about = match stats.watts {
            Some(watts) => format!("all cores  {watts:.1} W"),
            None => String::from("all cores"),
        };
        let used = screen.text(graph_x, area.y, &total, total_style, graph_width);
        screen.text(
            graph_x + used + 1,
            area.y,
            &about,
            Style::fg(theme::DIM),
            graph_width.saturating_sub(used + 1),
        );
        let graph = Rect::new(graph_x, area.y + 1, graph_width, area.height - 1);
        let history: Vec<f32> = stats.cpu_history.iter().copied().collect();
        spark(screen, graph, &history, None);
    }

    fn draw_memory(&mut self, screen: &mut Screen, y: usize, split: usize, stats: &Stats) {
        Self::label(screen, y, "mem");
        let total = stats.memory_total.max(1);
        let fraction = stats.memory_used as f32 / total as f32;
        let numbers = format!("{} of {}", bytes(stats.memory_used), bytes(stats.memory_total));
        let room = split - LABEL;
        let bar_width = room.saturating_sub(numbers.chars().count() + PERCENT + 2);
        bar(screen, LABEL, y, bar_width, fraction);
        screen.text(LABEL + bar_width + 1, y, &numbers, Style::PLAIN, room);
        screen.text_right(split, y, &percent(fraction), Style::fg(theme::level(fraction)).bold());
        let graph_x = split + 2;
        let graph = Rect::new(graph_x, y, screen.width.saturating_sub(graph_x + 1), 1);
        let history: Vec<f32> = stats.memory_history.iter().copied().collect();
        spark(screen, graph, &history, None);
    }

    fn draw_gpu(screen: &mut Screen, y: usize, split: usize, gpu: &Gpu) {
        Self::label(screen, y, "gpu");
        let Some(load) = gpu.load else {
            let room = screen.width.saturating_sub(LABEL + 1);
            let used = screen.text(LABEL, y, &gpu.name, Style::PLAIN, room) + 2;
            let quiet = Style::fg(theme::DIM);
            screen.text(LABEL + used, y, "load unknown", quiet, room.saturating_sub(used));
            return;
        };
        let room = split - LABEL;
        let name_width = gpu
            .name
            .chars()
            .count()
            .min(room.saturating_sub(PERCENT + MIN_GPU_BAR + 2));
        let bar_width = room.saturating_sub(name_width + PERCENT + 2);
        bar(screen, LABEL, y, bar_width, load);
        screen.text(LABEL + bar_width + 1, y, &gpu.name, Style::PLAIN, name_width);
        screen.text_right(split, y, &percent(load), Style::fg(theme::level(load)).bold());
        let graph_x = split + 2;
        let graph = Rect::new(graph_x, y, screen.width.saturating_sub(graph_x + 1), 1);
        let history: Vec<f32> = gpu.history.iter().copied().collect();
        spark(screen, graph, &history, None);
    }

    fn draw_network(&mut self, screen: &mut Screen, y: usize, split: usize, stats: &Stats) {
        Self::label(screen, y, "net");
        let Some(net) = stats.network.as_ref() else {
            screen.text(LABEL, y, "no interface", Style::fg(theme::DIM), split - LABEL);
            return;
        };
        let mut x = LABEL;
        x += screen.text(x, y, &net.name, Style::PLAIN.bold(), split - x) + 2;
        let parts = [("↓", net.down, theme::DOWN), ("↑", net.up, theme::UP)];
        for (arrow, now, colour) in parts {
            x += screen.text(x, y, arrow, Style::fg(colour).bold(), 1) + 1;
            x += screen.text(x, y, &rate(now), Style::PLAIN, split.saturating_sub(x)) + 2;
        }
        let totals = format!("{} in  {} out", bytes(net.total_down), bytes(net.total_up));
        if x + totals.chars().count() <= split {
            screen.text_right(split, y, &totals, Style::fg(theme::DIM));
        }
        let graph_x = split + 2;
        let graph = Rect::new(graph_x, y, screen.width.saturating_sub(graph_x + 1), 1);
        spark(
            screen,
            graph,
            &scaled(&net.down_history, graph.width),
            Some(theme::DOWN),
        );
    }

    fn visible(&self, stats: &Stats) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        let mut order: Vec<usize> = (0..stats.processes.len())
            .filter(|&i| self.show_system || !stats.processes[i].system)
            .filter(|&i| filter.is_empty() || stats.processes[i].command.to_lowercase().contains(&filter))
            .collect();
        order.sort_by(|&a, &b| {
            let ordering = self.sort.order(&stats.processes[a], &stats.processes[b]);
            if self.reverse { ordering.reverse() } else { ordering }
        });
        order
    }

    fn draw_processes(&mut self, screen: &mut Screen, area: Rect, stats: &Stats) {
        if area.height < 2 {
            return;
        }
        let columns = Columns::fit(area.width);
        self.draw_headings(screen, area, &columns, stats);
        let order = self.visible(stats);
        self.shown = order
            .iter()
            .map(|&i| {
                let p = &stats.processes[i];
                Shown {
                    pid: p.pid,
                    name: p.command.clone(),
                    system: p.system,
                }
            })
            .collect();
        self.selected = self.selected.min(self.shown.len().saturating_sub(1));
        self.list = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
        let rows = self.list.height;
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + rows {
            self.scroll = self.selected + 1 - rows;
        }
        self.scroll = self.scroll.min(self.shown.len().saturating_sub(rows));
        for (row, &index) in order.iter().skip(self.scroll).take(rows).enumerate() {
            let selected = self.selecting && self.scroll + row == self.selected;
            draw_process(
                screen,
                self.list.y + row,
                area,
                &columns,
                &stats.processes[index],
                selected,
            );
        }
    }

    fn draw_headings(&mut self, screen: &mut Screen, area: Rect, columns: &Columns, stats: &Stats) {
        let y = area.y;
        let headings = [
            (Sort::Pid, "PID", columns.pid, true),
            (Sort::Program, "PROGRAM", columns.program, false),
            (Sort::User, "USER", columns.user, false),
        ];
        let mut x = area.x + 1;
        for column in headings {
            x += self.heading(screen, x, y, column);
        }
        x += columns.state;
        x += self.heading(screen, x, y, (Sort::Memory, "MEM", columns.memory, true));
        self.heading(screen, x, y, (Sort::Cpu, "CPU%", columns.cpu, true));
        let tasks = stats.processes.iter().filter(|p| !p.system).count();
        let servers = stats.processes.len() - tasks;
        let count = format!("{tasks} tasks · {servers} servers");
        if x + columns.cpu + count.chars().count() + 2 < area.right() {
            screen.text_right(area.right() - 1, y, &count, Style::fg(theme::DIM));
        }
    }

    fn heading(&mut self, screen: &mut Screen, x: usize, y: usize, column: (Sort, &str, usize, bool)) -> usize {
        let (sort, name, width, right) = column;
        if width == 0 {
            return 0;
        }
        let active = self.sort == sort;
        let marker = match (active, self.reverse) {
            (false, _) => "",
            (true, false) => "↓",
            (true, true) => "↑",
        };
        let text = format!("{name}{marker}");
        let text = match right {
            true => pad_left(&text, width - 1),
            false => pad(&text, width - 1),
        };
        let style = match active {
            true => Style::fg(theme::ACCENT).bold(),
            false => Style::fg(theme::DIM).bold(),
        };
        screen.text(x, y, &text, style, width - 1);
        self.zone(Rect::new(x, y, width, 1), Action::SortBy(sort));
        width
    }

    fn draw_footer(&mut self, screen: &mut Screen, stats: &Stats) {
        let y = screen.height - 1;
        let width = screen.width;
        if self.filtering {
            let prompt = format!("filter: {}_", self.filter);
            screen.text(1, y, &prompt, Style::fg(theme::ACCENT).bold(), width - 2);
            screen.text_right(width - 1, y, "enter keep  esc clear", Style::fg(theme::DIM));
            return;
        }
        let system = match self.show_system {
            true => "hide servers",
            false => "show servers",
        };
        let keys = [
            ("q", "quit", Action::Quit),
            ("s", "sort", Action::NextSort),
            ("r", "reverse", Action::Reverse),
            ("/", "filter", Action::Filter),
            ("t", "term", Action::Terminate),
            ("k", "kill", Action::Kill),
            ("a", system, Action::ToggleSystem),
        ];
        let state = match self.filter.is_empty() {
            true => format!("by {}", self.sort.name()),
            false => format!("by {} · \"{}\"", self.sort.name(), self.filter),
        };
        let right = width.saturating_sub(state.chars().count() + 1);
        let mut x = 1;
        for (key, text, action) in keys {
            let cap = format!(" {key} ");
            let needed = cap.chars().count() + 1 + text.chars().count() + 2;
            if x + needed >= right {
                break;
            }
            let start = x;
            x += screen.text(x, y, &cap, Style::fg(theme::ON_ACCENT).bold().on(theme::ACCENT), 3) + 1;
            x += screen.text(x, y, text, Style::PLAIN, text.chars().count()) + 2;
            self.zone(Rect::new(start, y, x - start - 1, 1), action);
        }
        screen.text(right, y, &state, Style::fg(theme::DIM), width - right);
        if stats.processes.is_empty() {
            screen.text(
                1,
                y.saturating_sub(1),
                "no processes visible",
                Style::fg(theme::DIM),
                width,
            );
        }
    }

    fn draw_dialog(&mut self, screen: &mut Screen, confirm: &Confirm) {
        let width = DIALOG_WIDTH.min(screen.width);
        let area = Rect::new(
            (screen.width - width) / 2,
            (screen.height.saturating_sub(DIALOG_HEIGHT)) / 2,
            width,
            DIALOG_HEIGHT,
        );
        screen.paint(area, theme::DIALOG);
        screen.paint(Rect::new(area.x, area.y, area.width, 1), theme::WARN);
        let title = match confirm.signal {
            SIGKILL => "kill",
            _ => "terminate",
        };
        let on_title = Style::fg(theme::ON_ACCENT).bold().on(theme::WARN);
        screen.text(area.x + 2, area.y, title, on_title, area.width - 4);
        let question = format!(
            "Send SIG{} to {} ({})?",
            signal_name(confirm.signal),
            confirm.name,
            confirm.pid
        );
        let text = Style::fg(theme::ON_ACCENT).on(theme::DIALOG);
        screen.text(area.x + 2, area.y + 2, &question, text, area.width - 4);
        let yes = " y  yes ";
        let no = " n  no ";
        let y = area.y + 4;
        let yes_x = area.x + area.width / 2 - yes.len() - 1;
        let no_x = area.x + area.width / 2 + 1;
        screen.text(
            yes_x,
            y,
            yes,
            Style::fg(theme::ON_ACCENT).bold().on(theme::WARN),
            yes.len(),
        );
        screen.text(
            no_x,
            y,
            no,
            Style::fg(theme::ON_ACCENT).bold().on(theme::ACCENT),
            no.len(),
        );
        self.zone(area, Action::Cancel);
        self.zone(Rect::new(yes_x, y, yes.len(), 1), Action::Confirm);
        self.zone(Rect::new(no_x, y, no.len(), 1), Action::Cancel);
    }
}

fn core_line(screen: &mut Screen, x: usize, y: usize, width: usize, index: usize, load: f32) {
    if width < CORE_LABEL + PERCENT + 3 {
        return;
    }
    let name = format!("c{index}");
    screen.text(x, y, &pad(&name, CORE_LABEL), Style::PLAIN.bold(), CORE_LABEL);
    let bar_width = width - CORE_LABEL - PERCENT - 1;
    bar(screen, x + CORE_LABEL, y, bar_width, load);
    screen.text_right(x + width, y, &percent(load), Style::fg(theme::level(load)));
}

fn draw_process(screen: &mut Screen, y: usize, area: Rect, columns: &Columns, p: &Process, selected: bool) {
    let load = (p.cpu / 100.0).clamp(0.0, 1.0);
    let base = match (selected, p.system) {
        (true, _) => {
            screen.paint(Rect::new(area.x, y, area.width, 1), theme::ACCENT);
            Style::fg(theme::ON_ACCENT).bold().on(theme::ACCENT)
        }
        (false, true) => Style::fg(theme::SYSTEM),
        (false, false) => Style::PLAIN,
    };
    let tint = |style: Style| if selected { base } else { style };
    if selected {
        screen.put(area.x, y, SELECTED_MARK, Style::fg(theme::ON_ACCENT).on(theme::ACCENT));
    }
    let pid = match p.system {
        true => SYSTEM_MARK.to_string(),
        false => p.pid.to_string(),
    };
    let cells = [
        (
            pad_left(&pid, columns.pid - 1),
            columns.pid,
            tint(Style::fg(theme::DIM)),
        ),
        (pad(&p.command, columns.program - 1), columns.program, base),
        (
            pad(&p.user, columns.user.saturating_sub(1)),
            columns.user,
            tint(Style::fg(theme::DIM)),
        ),
        (p.state.to_string(), columns.state, tint(Style::fg(theme::DIM))),
        (pad_left(&bytes(p.memory), columns.memory - 1), columns.memory, base),
        (
            pad_left(&format!("{:.1}", p.cpu), columns.cpu - 1),
            columns.cpu,
            tint(Style::fg(theme::level(load)).bold()),
        ),
    ];
    let mut x = area.x + 1;
    for (text, width, style) in cells {
        if width > 0 {
            screen.text(x, y, &text, style, width);
        }
        x += width;
    }
    if columns.bar > 1 && !selected {
        bar(screen, x, y, columns.bar - 1, load);
    }
}

const fn signal_name(signal: i32) -> &'static str {
    match signal {
        SIGKILL => "KILL",
        _ => "TERM",
    }
}

pub fn notice(screen: &mut Screen, text: &str) {
    let y = screen.height.saturating_sub(1);
    let width = text.chars().count() + 2;
    let x = screen.width.saturating_sub(width) / 2;
    screen.paint(Rect::new(x, y, width, 1), theme::DIALOG);
    screen.text(
        x + 1,
        y,
        text,
        Style::fg(theme::ON_ACCENT).bold().on(theme::DIALOG),
        width,
    );
}
