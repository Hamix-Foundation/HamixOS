use std::rc::Rc;

use super::pattern::Patterns;
use super::value::{Text, Value, characters, input};

#[derive(Default)]
pub struct Record {
    whole: Value,
    fields: Vec<Value>,
    separator: Option<Text>,
    paragraph: bool,
    is_split: bool,
    is_joined: bool,
}

fn blanks(text: &[u8], newline: bool, visit: &mut dyn FnMut(&[u8])) {
    text.split(|b| matches!(b, b' ' | b'\t') || (newline && *b == b'\n'))
        .filter(|part| !part.is_empty())
        .for_each(visit);
}

pub fn split(
    text: &[u8],
    separator: &Text,
    paragraph: bool,
    patterns: &mut Patterns,
    visit: &mut dyn FnMut(&[u8]),
) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    match &separator[..] {
        b" " => blanks(text, true, visit),
        b"" => characters(text).for_each(visit),
        [byte] => text.split(|b| b == byte || (paragraph && *b == b'\n')).for_each(visit),
        _ => {
            let pattern = patterns.get(separator)?;
            let (mut start, mut from) = (0, 0);
            while let Some(found) = pattern.find(&text[from..], from > 0) {
                let (first, end) = (from + found.start, from + found.end);
                if found.end == found.start {
                    from += 1;
                    if from > text.len() {
                        break;
                    }
                    continue;
                }
                lines(&text[start..first], paragraph, visit);
                start = end;
                from = end;
            }
            lines(&text[start..], paragraph, visit);
        }
    }
    Ok(())
}

fn lines(part: &[u8], paragraph: bool, visit: &mut dyn FnMut(&[u8])) {
    match paragraph {
        true => part.split(|&b| b == b'\n').for_each(visit),
        false => visit(part),
    }
}

impl Record {
    pub fn set(&mut self, whole: Value, separator: Text, paragraph: bool) {
        self.whole = whole;
        self.separator = Some(separator);
        self.paragraph = paragraph;
        self.is_split = false;
        self.is_joined = true;
    }

    fn settle(&mut self, patterns: &mut Patterns) -> Result<(), String> {
        if self.is_split {
            return Ok(());
        }
        self.fields.clear();
        self.is_split = true;
        let Some(separator) = self.separator.clone() else {
            return Ok(());
        };
        let whole = self.whole.text(b"");
        let fields = &mut self.fields;
        split(&whole, &separator, self.paragraph, patterns, &mut |part| {
            fields.push(input(part));
        })
    }

    pub fn whole(&mut self, separator: &[u8], conversion: &[u8]) -> Value {
        if !self.is_joined && self.is_split {
            let parts: Vec<Text> = self.fields.iter().map(|f| f.text(conversion)).collect();
            self.whole = Value::Input(Rc::from(parts.join(separator)));
        }
        self.is_joined = true;
        self.whole.clone()
    }

    pub fn field(&mut self, index: usize, patterns: &mut Patterns) -> Result<Value, String> {
        self.settle(patterns)?;
        Ok(self.fields.get(index - 1).cloned().unwrap_or_default())
    }

    pub fn count(&mut self, patterns: &mut Patterns) -> Result<usize, String> {
        self.settle(patterns)?;
        Ok(self.fields.len())
    }

    pub fn set_field(&mut self, index: usize, value: Value, patterns: &mut Patterns) -> Result<(), String> {
        self.settle(patterns)?;
        if self.fields.len() < index {
            self.fields.resize(index, Value::Unset);
        }
        self.fields[index - 1] = value;
        self.is_joined = false;
        Ok(())
    }

    pub fn set_count(&mut self, count: usize, patterns: &mut Patterns) -> Result<(), String> {
        self.settle(patterns)?;
        self.fields.resize(count, Value::Unset);
        self.is_joined = false;
        Ok(())
    }
}
