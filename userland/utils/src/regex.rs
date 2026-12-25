use hxregex::{Options, Syntax};

pub struct Regex(hxregex::Regex);

impl Regex {
    pub fn new(pattern: &str, extended: bool, fold: bool) -> Result<Self, String> {
        let syntax = Syntax {
            extended,
            ignore_case: fold,
            ..Syntax::default()
        };
        hxregex::Regex::new(pattern.as_bytes(), syntax)
            .map(Self)
            .map_err(|e| format!("bad regular expression: {e:?}"))
    }

    pub fn find(&self, text: &str, whole: bool) -> bool {
        match self.0.find(text.as_bytes(), Options::default()) {
            Ok(Some(groups)) => match groups.first().copied().flatten() {
                Some(m) => !whole || (m.start == 0 && m.end == text.len()),
                None => false,
            },
            _ => false,
        }
    }
}
