use alloc::string::String;
use alloc::vec::Vec;

use crate::address::{SEARCH, resolve, shown};
use crate::icon::Icon;
use crate::shelf::Shelf;

const MAX_OFFERS: usize = 7;

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub icon: Icon,
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offers {
    pub rows: Vec<Offer>,
    pub chosen: Option<usize>,
    typed: String,
}

impl Offers {
    pub fn new(shelf: &Shelf, typed: &str) -> Self {
        let typed = typed.trim();
        let mut rows = Vec::new();
        if !typed.is_empty() {
            let is_address = !resolve(typed).starts_with(SEARCH);
            let (icon, meaning) = match is_address {
                true => (Icon::Page, "Open this address"),
                false => (Icon::Search, "Search with DuckDuckGo"),
            };
            rows.push(Offer {
                icon,
                title: typed.into(),
                url: meaning.into(),
            });
            rows.extend(shelf.suggest(typed, MAX_OFFERS).into_iter().map(|page| Offer {
                icon: match shelf.is_marked(&page.url) {
                    true => Icon::Star,
                    false => Icon::Clock,
                },
                title: match page.title.trim().is_empty() {
                    true => shown(&page.url),
                    false => page.title,
                },
                url: page.url,
            }));
        }
        Self {
            rows,
            chosen: None,
            typed: typed.into(),
        }
    }

    pub fn step(&mut self, is_down: bool) -> Option<String> {
        let count = self.rows.len();
        if count == 0 {
            return None;
        }
        let next = match (self.chosen, is_down) {
            (None, true) => usize::from(count > 1),
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        self.chosen = Some(next);
        Some(match next {
            0 => self.typed.clone(),
            next => shown(&self.rows[next].url),
        })
    }

    pub fn accept(&self, typed: &str) -> String {
        match self.chosen {
            Some(0) => resolve(&self.typed),
            Some(at) if at < self.rows.len() => self.rows[at].url.clone(),
            _ => resolve(typed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Offers;
    use crate::address::SEARCH;
    use crate::shelf::Shelf;

    #[test]
    fn arrows_choose_a_page_and_return_to_the_typed_text() {
        let mut shelf = Shelf::default();
        shelf.visit("https://www.rust-lang.org/", "Rust", 1);
        let mut offers = Offers::new(&shelf, " rust ");
        assert_eq!(offers.rows.len(), 2);
        assert!(offers.accept("rust").starts_with(SEARCH));
        assert_eq!(offers.step(true).as_deref(), Some("https://www.rust-lang.org/"));
        assert_eq!(offers.accept("ignored"), "https://www.rust-lang.org/");
        assert_eq!(offers.step(true).as_deref(), Some("rust"));
        assert_eq!(Offers::new(&shelf, "  ").step(true), None);
    }
}
