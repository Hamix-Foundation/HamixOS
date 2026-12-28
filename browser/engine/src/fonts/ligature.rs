use super::bytes::Bytes;
use crate::atom::QuickMap;

const LIGATURE_LOOKUP: u16 = 4;
const EXTENSION_LOOKUP: u16 = 7;
const MOST_LIGATURES: usize = 1 << 14;

struct Rule {
    rest: Box<[u16]>,
    glyph: u16,
}

#[derive(Default)]
pub struct Ligatures {
    by_first: QuickMap<u16, Vec<Rule>>,
    count: usize,
}

impl Ligatures {
    pub fn parse(gsub: &[u8]) -> Self {
        let mut found = Self::default();
        let _ = found.read(gsub);
        found
    }

    pub fn join(&self, glyphs: &[u16]) -> Option<u16> {
        let (first, rest) = glyphs.split_first()?;
        let rules = self.by_first.get(first)?;
        rules.iter().find(|r| *r.rest == *rest).map(|r| r.glyph)
    }

    fn read(&mut self, gsub: &[u8]) -> Option<()> {
        let features = usize::from(Bytes::from(gsub, 6).word()?);
        let lookups = usize::from(Bytes::from(gsub, 8).word()?);
        let mut wanted = Vec::new();
        let mut records = Bytes::from(gsub, features);
        for _ in 0..records.word()? {
            let (tag, at) = (records.tag()?, usize::from(records.word()?));
            if matches!(&tag, b"liga" | b"rlig") {
                let mut feature = Bytes::from(gsub, features + at + 2);
                for _ in 0..feature.word()? {
                    wanted.push(feature.word()?);
                }
            }
        }
        wanted.sort_unstable();
        wanted.dedup();
        for index in wanted {
            let at = Bytes::from(gsub, lookups + 2 + 2 * usize::from(index)).word()?;
            self.lookup(gsub, lookups + usize::from(at))?;
        }
        Some(())
    }

    fn lookup(&mut self, gsub: &[u8], at: usize) -> Option<()> {
        let mut r = Bytes::from(gsub, at);
        let kind = r.word()?;
        r.word()?;
        for _ in 0..r.word()? {
            let mut table = at + usize::from(r.word()?);
            let mut kind = kind;
            if kind == EXTENSION_LOOKUP {
                let mut extension = Bytes::from(gsub, table + 2);
                kind = extension.word()?;
                table += extension.long()? as usize;
            }
            if kind == LIGATURE_LOOKUP {
                self.table(gsub, table)?;
            }
        }
        Some(())
    }

    fn table(&mut self, gsub: &[u8], at: usize) -> Option<()> {
        let mut r = Bytes::from(gsub, at);
        if r.word()? != 1 {
            return Some(());
        }
        let covered = coverage(gsub, at + usize::from(r.word()?))?;
        for first in covered.into_iter().take(usize::from(r.word()?)) {
            let set = at + usize::from(r.word()?);
            let mut ligatures = Bytes::from(gsub, set);
            for _ in 0..ligatures.word()? {
                let mut ligature = Bytes::from(gsub, set + usize::from(ligatures.word()?));
                let glyph = ligature.word()?;
                let rest = (1..ligature.word()?).map(|_| ligature.word());
                let rest = rest.collect::<Option<Box<[u16]>>>()?;
                self.count += 1;
                if self.count > MOST_LIGATURES {
                    return None;
                }
                self.by_first.entry(first).or_default().push(Rule { rest, glyph });
            }
        }
        Some(())
    }
}

fn coverage(gsub: &[u8], at: usize) -> Option<Vec<u16>> {
    let mut r = Bytes::from(gsub, at);
    let format = r.word()?;
    let count = r.word()?;
    let mut glyphs = Vec::new();
    for _ in 0..count {
        match format {
            1 => glyphs.push(r.word()?),
            2 => {
                let (first, last) = (r.word()?, r.word()?);
                r.word()?;
                glyphs.extend(first..=last);
            }
            _ => return None,
        }
        if glyphs.len() > usize::from(u16::MAX) {
            return None;
        }
    }
    Some(glyphs)
}

#[cfg(test)]
mod tests {
    use super::Ligatures;

    fn words(list: &[u16]) -> Vec<u8> {
        list.iter().flat_map(|w| w.to_be_bytes()).collect()
    }

    fn table() -> Vec<u8> {
        let header = words(&[1, 0, 0, 10, 24]);
        let features = [words(&[1]), b"liga".to_vec(), words(&[8, 0, 1, 0])].concat();
        let lookups = words(&[1, 4, 4, 0, 1, 8]);
        let ligatures = words(&[1, 8, 1, 14, 1, 1, 7, 1, 4, 90, 3, 8, 9]);
        [header, features, lookups, ligatures].concat()
    }

    #[test]
    fn a_sequence_of_glyphs_becomes_one() {
        let found = Ligatures::parse(&table());
        assert_eq!(found.join(&[7, 8, 9]), Some(90));
        assert_eq!(found.join(&[7, 8]), None);
        assert_eq!(found.join(&[8, 9]), None);
    }

    #[test]
    fn a_damaged_table_is_not_followed_outside() {
        let whole = table();
        for length in 0..whole.len() {
            Ligatures::parse(&whole[..length]);
        }
        for at in 0..whole.len() {
            let mut broken = whole.clone();
            broken[at] ^= 0xff;
            Ligatures::parse(&broken);
        }
    }
}
