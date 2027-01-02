use hxparts::{Kind, Range, Scheme};

pub const KINDS: [(&str, Kind); 7] = [
    ("boot", Kind::Boot),
    ("system", Kind::Volume),
    ("swap", Kind::Swap),
    ("windows", Kind::Windows),
    ("linux", Kind::Linux),
    ("extended", Kind::Extended),
    ("other", Kind::Other),
];

pub fn kind_name(kind: Kind) -> &'static str {
    KINDS
        .iter()
        .find(|(_, known)| *known == kind)
        .map_or("other", |(name, _)| name)
}

pub fn kind(name: &str) -> Option<Kind> {
    KINDS.iter().find(|(known, _)| *known == name).map(|&(_, kind)| kind)
}

pub const fn scheme_name(scheme: Scheme) -> &'static str {
    match scheme {
        Scheme::Classic => "mbr",
        Scheme::Guid => "gpt",
    }
}

pub fn scheme(name: &str) -> Option<Scheme> {
    match name {
        "mbr" => Some(Scheme::Classic),
        "gpt" => Some(Scheme::Guid),
        _ => None,
    }
}

pub fn range<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<Range> {
    let range = Range {
        start: words.next()?.parse().ok()?,
        sectors: words.next()?.parse().ok()?,
    };
    range.start.checked_add(range.sectors).map(|_| range)
}
