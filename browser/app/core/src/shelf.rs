use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxweb_wire::Allowed;

const MAX_HISTORY: usize = 5000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub seen: u64,
    pub visits: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub allowed: Allowed,
    pub follows_system: bool,
    pub is_dark: bool,
    pub has_dark_pages: bool,
    pub shows_bookmarks: bool,
    pub accent: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            allowed: Allowed::default(),
            follows_system: true,
            is_dark: true,
            has_dark_pages: false,
            shows_bookmarks: true,
            accent: 0,
        }
    }
}

#[derive(Default)]
pub struct Shelf {
    pub bookmarks: Vec<Page>,
    pub history: Vec<Page>,
    pub settings: Settings,
}

fn flat(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn page(line: &str) -> Option<Page> {
    let mut parts = line.splitn(4, '\t');
    let (seen, visits) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let url = parts.next().filter(|u| !u.is_empty())?.into();
    Some(Page {
        url,
        title: parts.next()?.into(),
        seen,
        visits,
    })
}

fn pages(text: &str) -> Vec<Page> {
    text.lines().filter_map(page).collect()
}

fn lines(pages: &[Page]) -> String {
    pages
        .iter()
        .map(|p| format!("{}\t{}\t{}\t{}\n", p.seen, p.visits, flat(&p.url), flat(&p.title)))
        .collect()
}

impl Settings {
    fn parts(&mut self) -> [(&'static str, &mut bool); 8] {
        [
            ("javascript", &mut self.allowed.scripts),
            ("styles", &mut self.allowed.styles),
            ("images", &mut self.allowed.images),
            ("fonts", &mut self.allowed.fonts),
            ("system-theme", &mut self.follows_system),
            ("dark", &mut self.is_dark),
            ("dark-pages", &mut self.has_dark_pages),
            ("bookmarks-bar", &mut self.shows_bookmarks),
        ]
    }

    pub fn read(text: &str) -> Self {
        let mut settings = Self::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let (key, value) = (key.trim(), value.trim());
            if key == "accent" {
                settings.accent = value.parse().unwrap_or(0);
            }
            if let Some((_, part)) = settings.parts().into_iter().find(|(known, _)| *known == key) {
                *part = value == "on";
            }
        }
        settings
    }

    pub fn text(mut self) -> String {
        let accent = self.accent;
        let mut text: String = self
            .parts()
            .into_iter()
            .map(|(key, on)| format!("{key} = {}\n", if *on { "on" } else { "off" }))
            .collect();
        text.push_str(&format!("accent = {accent}\n"));
        text
    }
}

impl Shelf {
    pub fn read(bookmarks: &str, history: &str, settings: &str) -> Self {
        Self {
            bookmarks: pages(bookmarks),
            history: pages(history),
            settings: Settings::read(settings),
        }
    }

    pub fn bookmarks_text(&self) -> String {
        lines(&self.bookmarks)
    }

    pub fn history_text(&self) -> String {
        lines(&self.history)
    }

    pub fn is_marked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|p| p.url == url)
    }

    pub fn toggle_mark(&mut self, url: &str, title: &str, now: u64) {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|p| p.url != url);
        if self.bookmarks.len() == before {
            self.bookmarks.push(Page {
                url: url.into(),
                title: flat(if title.is_empty() { url } else { title }),
                seen: now,
                visits: 0,
            });
        }
    }

    pub fn visit(&mut self, url: &str, title: &str, now: u64) {
        let at = self.history.iter().position(|p| p.url == url);
        let mut page = at.map_or_else(
            || Page {
                url: url.into(),
                title: String::new(),
                seen: 0,
                visits: 0,
            },
            |at| self.history.remove(at),
        );
        page.seen = now;
        page.visits = page.visits.saturating_add(1);
        page.title = flat(title);
        self.history.push(page);
        if self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
    }

    pub fn rename(&mut self, url: &str, title: &str) {
        if let Some(page) = self.history.iter_mut().rfind(|p| p.url == url) {
            page.title = flat(title);
        }
    }

    pub fn suggest(&self, typed: &str, most: usize) -> Vec<Page> {
        let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let marked = self.bookmarks.iter().map(|p| (p, 40));
        let seen = self.history.iter().rev().map(|p| (p, p.visits.min(30)));
        let mut found: Vec<(u32, &Page)> = Vec::new();
        for (page, weight) in marked.chain(seen) {
            let bare = page.url.split_once("://").map_or(page.url.as_str(), |(_, rest)| rest);
            let bare = bare.strip_prefix("www.").unwrap_or(bare).to_lowercase();
            let title = page.title.to_lowercase();
            let is_known = found.iter().any(|(_, known)| known.url == page.url);
            if !is_known && words.iter().all(|w| bare.contains(w) || title.contains(w)) {
                let starts = if bare.starts_with(&words[0]) { 100 } else { 0 };
                found.push((weight + starts, page));
            }
        }
        found.sort_by_key(|(weight, _)| core::cmp::Reverse(*weight));
        found.into_iter().take(most).map(|(_, page)| page.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use alloc::vec::Vec;

    use super::{Settings, Shelf, lines, pages};

    fn shelf() -> Shelf {
        let mut shelf = Shelf::default();
        shelf.visit("https://uk.wikipedia.org/wiki/Їжак", "Їжак — Вікіпедія", 1);
        shelf.visit("https://www.rust-lang.org/", "Rust", 2);
        shelf.visit("https://news.example/about-rust", "News", 3);
        shelf.visit("https://www.rust-lang.org/", "Rust\tLanguage\n", 4);
        shelf
    }

    #[test]
    fn pages_survive_a_round_trip() {
        let shelf = shelf();
        assert_eq!(shelf.history.len(), 3);
        assert_eq!(shelf.history[2].title, "Rust Language ");
        assert_eq!(pages(&lines(&shelf.history)), shelf.history);
        assert_eq!(pages("broken\n1\t2\n\t\t\t\n"), Vec::new());
    }

    #[test]
    fn suggestions_prefer_the_start_of_an_address() {
        let shelf = shelf();
        let found: Vec<String> = shelf.suggest("rust", 5).into_iter().map(|p| p.url).collect();
        assert_eq!(found, ["https://www.rust-lang.org/", "https://news.example/about-rust"]);
        assert_eq!(shelf.suggest("ЇЖАК вікі", 5).len(), 1);
        assert_eq!(shelf.suggest(" ", 5), Vec::new());
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let mut settings = Settings::default();
        settings.allowed.images = false;
        settings.is_dark = false;
        settings.accent = 3;
        assert_eq!(Settings::read(&settings.text()), settings);
        assert_eq!(Settings::read("nothing\naccent = many"), Settings::default());
    }
}
