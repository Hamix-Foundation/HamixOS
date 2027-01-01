use hxregex::{Error, Match, Options, Regex, Syntax};

const ERE: Syntax = Syntax {
    extended: true,
    ignore_case: false,
    newline: false,
    literal: false,
};
const BRE: Syntax = Syntax { extended: false, ..ERE };

fn spans(pattern: &str, syntax: Syntax, text: &str) -> Option<Vec<Option<(usize, usize)>>> {
    let re = Regex::new(pattern.as_bytes(), syntax).unwrap_or_else(|e| panic!("{pattern}: {e:?}"));
    re.find(text.as_bytes(), Options::default()).unwrap().map(|groups| {
        groups
            .into_iter()
            .map(|m| m.map(|Match { start, end }| (start, end)))
            .collect()
    })
}

fn whole(pattern: &str, syntax: Syntax, text: &str) -> Option<(usize, usize)> {
    spans(pattern, syntax, text).and_then(|g| g[0])
}

#[test]
fn extended_basics() {
    assert_eq!(whole("abc", ERE, "xxabcxx"), Some((2, 5)));
    assert_eq!(whole("a|ab|abc", ERE, "abcd"), Some((0, 3)));
    assert_eq!(whole("(a|ab)(c|bcd)", ERE, "abcd"), Some((0, 4)));
    assert_eq!(whole("x*", ERE, "aaa"), Some((0, 0)));
    assert_eq!(whole("a+", ERE, "baaac"), Some((1, 4)));
    assert_eq!(whole("colou?r", ERE, "my color"), Some((3, 8)));
    assert_eq!(whole("a{2,3}", ERE, "aaaa"), Some((0, 3)));
    assert_eq!(whole("a{2}", ERE, "a"), None);
    assert_eq!(whole("^b", ERE, "ab"), None);
    assert_eq!(whole("b$", ERE, "ab"), Some((1, 2)));
    assert_eq!(whole("[[:digit:]]+", ERE, "ab123c"), Some((2, 5)));
    assert_eq!(whole("[^a-c]", ERE, "abcd"), Some((3, 4)));
    assert_eq!(whole("[]a]+", ERE, "x]a]"), Some((1, 4)));
    assert_eq!(whole("[a-]+", ERE, "x-a-"), Some((1, 4)));
    assert_eq!(whole("a.c", ERE, "a\nc"), Some((0, 3)));
    assert_eq!(whole("\\.", ERE, "a.b"), Some((1, 2)));
}

#[test]
fn groups_report_positions() {
    let g = spans("([a-z]+)@([a-z]+)\\.(com|ua)", ERE, "mail: ivan@hamix.ua!").unwrap();
    assert_eq!(g[0], Some((6, 19)));
    assert_eq!(g[1], Some((6, 10)));
    assert_eq!(g[2], Some((11, 16)));
    assert_eq!(g[3], Some((17, 19)));
    let g = spans("(a)|(b)", ERE, "b").unwrap();
    assert_eq!(g[1], None);
    assert_eq!(g[2], Some((0, 1)));
}

#[test]
fn basic_syntax() {
    assert_eq!(whole("a\\{2\\}", BRE, "aaa"), Some((0, 2)));
    assert_eq!(whole("\\(ab\\)*c", BRE, "ababc"), Some((0, 5)));
    assert_eq!(whole("a+", BRE, "a+"), Some((0, 2)));
    assert_eq!(whole("*a", BRE, "x*a"), Some((1, 3)));
    assert_eq!(whole("^*", BRE, "*"), Some((0, 1)));
    assert_eq!(whole("a|b", BRE, "a|b"), Some((0, 3)));
    assert_eq!(whole("a$b", BRE, "a$b"), Some((0, 3)));
    assert_eq!(whole("\\(a*\\)b\\1", BRE, "xaabaa"), Some((1, 6)));
    assert_eq!(whole("\\(.\\)\\1", BRE, "abccd"), Some((2, 4)));
}

#[test]
fn flags() {
    let fold = Syntax {
        ignore_case: true,
        ..ERE
    };
    assert_eq!(whole("привіт", fold, "ПРИВІТ"), Some((0, 12)));
    assert_eq!(whole("[а-я]+", fold, "ЇЖАК"), Some((2, 8)));
    let lines = Syntax { newline: true, ..ERE };
    assert_eq!(whole("^b.*$", lines, "a\nbcd\ne"), Some((2, 5)));
    assert_eq!(whole("a.c", lines, "a\nc"), None);
    let re = Regex::new(b"^a", ERE).unwrap();
    assert!(
        re.find(
            b"a",
            Options {
                not_bol: true,
                not_eol: false
            }
        )
        .unwrap()
        .is_none()
    );
    let literal = Syntax { literal: true, ..ERE };
    assert_eq!(whole("a.*", literal, "xa.*"), Some((1, 4)));
}

#[test]
fn errors() {
    for (pattern, syntax, error) in [
        ("(a", ERE, Error::UnbalancedParen),
        ("a)", ERE, Error::UnbalancedParen),
        ("[a", ERE, Error::UnbalancedBracket),
        ("[[:nope:]]", ERE, Error::BadClass),
        ("[z-a]", ERE, Error::BadBracket),
        ("a{3,2}", ERE, Error::BadBrace),
        ("a{2", ERE, Error::UnbalancedBrace),
        ("*a", ERE, Error::BadRepeat),
        ("a\\", ERE, Error::BadEscape),
        ("\\(a", BRE, Error::UnbalancedParen),
        ("\\1", BRE, Error::BadBackref),
    ] {
        assert_eq!(Regex::new(pattern.as_bytes(), syntax).err(), Some(error), "{pattern}");
    }
}

#[test]
fn pathological_patterns_stay_linear() {
    let text = "a".repeat(5000);
    assert_eq!(whole("(a*)*b", ERE, &text), None);
    assert_eq!(whole("(a|aa)*$", ERE, &text), Some((0, 5000)));
    let re = Regex::new(b"\\(a*\\)*\\1b", BRE).unwrap();
    assert!(matches!(
        re.find(text.as_bytes(), Options::default()),
        Err(Error::TooManySteps) | Ok(None)
    ));
}

#[test]
fn skipping_to_a_first_byte_keeps_every_match() {
    let extended = Syntax {
        extended: true,
        ..Syntax::default()
    };
    assert_eq!(whole("needle", extended, "hay hay needle hay"), Some((8, 14)));
    assert_eq!(whole("[0-9]+", extended, "abc 4567 x"), Some((4, 8)));
    assert_eq!(whole("ї+", extended, "abcїї!"), Some((3, 7)));
    assert_eq!(whole("(cat|dog)s?", extended, "two dogs and a cat"), Some((4, 8)));
    assert_eq!(whole("x*", extended, "abc"), Some((0, 0)));
    assert_eq!(whole("$", extended, "abc"), Some((3, 3)));
    assert_eq!(whole("^b", extended, "ab"), None);
    let folded = Syntax {
        ignore_case: true,
        ..extended
    };
    assert_eq!(whole("Ї", folded, "aaї"), Some((2, 4)));
    assert_eq!(whole("abc", folded, "xxABC"), Some((2, 5)));
}

#[test]
fn asking_for_fewer_groups_reports_the_same_positions() {
    let syntax = Syntax {
        extended: true,
        ..Syntax::default()
    };
    let regex = Regex::new(b"([a-z]+)@([a-z]+)\\.org", syntax).unwrap();
    let text = b"write to someone@example.org today";
    let all = regex.find(text, Options::default()).unwrap().unwrap();
    for wanted in 0..=4 {
        let some = regex.find_groups(text, wanted, Options::default()).unwrap().unwrap();
        assert_eq!(some, all[..some.len()]);
        assert!(!some.is_empty());
    }
}

#[test]
fn backreferences_exist_only_in_basic_syntax_and_take_the_longest_match() {
    let extended = Syntax {
        extended: true,
        ..Syntax::default()
    };
    assert_eq!(whole("(a)\\1", extended, "aa"), None);
    assert_eq!(whole("(a)\\1", extended, "a1"), Some((0, 2)));
    assert_eq!(
        whole("\\(a\\|ab\\)\\(c*\\)\\2", Syntax::default(), "abcc"),
        Some((0, 4))
    );
    assert_eq!(
        Regex::new(b"\\\xfc", Syntax::default()).map(|_| ()),
        Err(Error::BadPattern)
    );
}
