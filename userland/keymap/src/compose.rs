const SEQUENCES: [(char, char, char); 26] = [
    ('o', 'c', '©'),
    ('o', 'r', '®'),
    ('t', 'm', '™'),
    ('o', 'o', '°'),
    ('<', '<', '«'),
    ('>', '>', '»'),
    ('-', '-', '—'),
    ('-', '.', '–'),
    ('.', '.', '…'),
    ('=', 'e', '€'),
    ('-', 'l', '£'),
    ('=', 'h', '₴'),
    ('+', '-', '±'),
    ('x', 'x', '×'),
    (':', '-', '÷'),
    ('!', '=', '≠'),
    ('<', '=', '≤'),
    ('>', '=', '≥'),
    ('-', '>', '→'),
    ('<', '-', '←'),
    ('m', 'u', 'µ'),
    ('1', '2', '½'),
    ('1', '4', '¼'),
    ('3', '4', '¾'),
    ('s', 's', 'ß'),
    ('n', 'o', '№'),
];

const ACCENT_KEYS: [(char, char); 5] = [
    ('\'', '\u{301}'),
    ('`', '\u{300}'),
    ('^', '\u{302}'),
    ('"', '\u{308}'),
    ('~', '\u{303}'),
];

pub(crate) fn composed(first: char, second: char) -> Option<char> {
    let listed = SEQUENCES
        .iter()
        .find(|&&(a, b, _)| (a, b) == (first, second))
        .map(|&(_, _, result)| result);
    listed.or_else(|| {
        let mark = ACCENT_KEYS.iter().find(|&&(key, _)| key == first)?.1;
        crate::accent(mark)?.over(second)
    })
}
