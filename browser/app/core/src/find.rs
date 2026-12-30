use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxweb_scene::{Item, Rect, TextRun, Typefaces};

use crate::tab::{Link, Tab};

const MAX_FOUND: usize = 1000;
const SPACE: f32 = 0.15;

struct Line<'a> {
    text: String,
    runs: Vec<(usize, &'a TextRun, (i32, i32))>,
}

fn lowered(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(only), None) if only.len_utf8() == c.len_utf8() => only,
                _ => c,
            }
        })
        .collect()
}

impl<'a> Line<'a> {
    const fn new() -> Self {
        Self {
            text: String::new(),
            runs: Vec::new(),
        }
    }

    fn continues(&self, run: &TextRun, shift: (i32, i32)) -> bool {
        self.runs.last().is_some_and(|(_, last, before)| {
            let gap = run.x - last.x - last.width;
            *before == shift && last.baseline == run.baseline && gap > -run.size && gap < run.size
        })
    }

    fn add(&mut self, run: &'a TextRun, shift: (i32, i32)) {
        if let Some((_, last, _)) = self.runs.last()
            && run.x - last.x - last.width > SPACE * run.size
            && !self.text.ends_with(' ')
        {
            self.text.push(' ');
        }
        self.runs.push((self.text.len(), run, shift));
        self.text.push_str(&lowered(&run.text));
    }

    fn place(&self, faces: &Typefaces, from: usize, to: usize) -> Rect {
        let mut found: Option<Rect> = None;
        for (start, run, shift) in &self.runs {
            let (first, last) = (from.max(*start), to.min(start + run.text.len()));
            if first >= last {
                continue;
            }
            let width = |end: usize| {
                let head = run.text.get(..end - start).unwrap_or(&run.text);
                faces.width(run.style, run.size, run.spacing, head)
            };
            let (left, right) = (run.x + width(first), run.x + width(last));
            let part = Rect::new(
                left as i32 - shift.0,
                (run.baseline - run.size) as i32 - shift.1,
                (right - left) as u32 + 1,
                (run.size * 1.3) as u32,
            );
            found = Some(match found {
                Some(all) => {
                    let end = part.right().max(all.right()) as i32;
                    Rect::new(all.x, all.y, (end - all.x).max(0) as u32, all.height)
                }
                None => part,
            });
        }
        found.unwrap_or(Rect::sized(0, 0))
    }

    fn search(&self, faces: &Typefaces, wanted: &str, found: &mut Vec<Rect>) {
        for (at, _) in self.text.match_indices(wanted) {
            if found.len() < MAX_FOUND {
                found.push(self.place(faces, at, at + wanted.len()));
            }
        }
    }
}

#[derive(Default)]
pub struct Found {
    pub places: Vec<Rect>,
    pub chosen: usize,
    drawn: u64,
}

impl Found {
    pub fn step(&mut self, forward: bool) {
        let count = self.places.len().max(1);
        self.chosen = (self.chosen + if forward { 1 } else { count - 1 }) % count;
    }

    pub fn search<L: Link>(&mut self, tab: &Tab<L>, faces: &Typefaces, wanted: &str, is_fresh: bool) {
        self.places = tab.find(faces, wanted);
        self.drawn = tab.drawn;
        if is_fresh {
            self.chosen = self.places.iter().position(|p| p.y >= tab.top).unwrap_or(0);
        }
        self.chosen = self.chosen.min(self.places.len().saturating_sub(1));
    }

    pub const fn is_outdated<L>(&self, tab: &Tab<L>) -> bool {
        self.drawn != tab.drawn
    }

    pub fn step_to_show<L>(&self, tab: &Tab<L>, height: u32) -> Option<i32> {
        const EDGE: i32 = 60;
        let place = self.places.get(self.chosen)?;
        let (top, tall) = (tab.goal, height as i32);
        let is_hidden = place.y < top + EDGE || place.bottom() as i32 > top + tall - EDGE;
        is_hidden.then_some(place.y - tall / 3 - top)
    }

    pub fn summary(&self, wanted: &str) -> String {
        match (wanted.is_empty(), self.places.len()) {
            (true, _) => String::new(),
            (false, 0) => String::from("nothing"),
            (false, count) => format!("{} of {count}", self.chosen + 1),
        }
    }
}

impl<L: Link> Tab<L> {
    fn find(&self, faces: &Typefaces, wanted: &str) -> Vec<Rect> {
        let wanted = lowered(wanted);
        let mut found = Vec::new();
        if wanted.trim().is_empty() {
            return found;
        }
        let mut line = Line::new();
        let mut runs = Vec::new();
        self.walk(|item, shift| {
            if let Item::Text(run) = item {
                runs.push((run.clone(), (shift.0, shift.1 - self.top)));
            }
        });
        for (run, shift) in &runs {
            if !line.continues(run, *shift) {
                line.search(faces, &wanted, &mut found);
                line = Line::new();
            }
            line.add(run, *shift);
        }
        line.search(faces, &wanted, &mut found);
        found.sort_by_key(|place| (place.y, place.x));
        found
    }
}
