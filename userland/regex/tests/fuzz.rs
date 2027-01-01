use hxregex::{Options, Regex, Syntax};

const LONGEST_PATTERN: usize = 48;

fn syntax(bits: u8) -> Syntax {
    Syntax {
        extended: bits & 1 != 0,
        ignore_case: bits & 2 != 0,
        newline: bits & 4 != 0,
        literal: bits & 8 != 0,
    }
}

fn search(input: &[u8]) {
    let Some((&bits, rest)) = input.split_first() else {
        return;
    };
    let mut parts = rest.splitn(2, |&b| b == 0);
    let pattern = parts.next().unwrap_or_default();
    let text = parts.next().unwrap_or_default();
    let Ok(regex) = Regex::new(&pattern[..pattern.len().min(LONGEST_PATTERN)], syntax(bits)) else {
        return;
    };
    let text = &text[..text.len().min(128)];
    let options = Options {
        not_bol: bits & 16 != 0,
        not_eol: bits & 32 != 0,
    };
    if let Ok(Some(groups)) = regex.find(text, options) {
        for found in groups.into_iter().flatten() {
            assert!(found.start <= found.end && found.end <= text.len());
        }
    }
}

#[test]
fn any_pattern_and_text_end_without_panic() {
    let seeds: [&[u8]; 6] = [
        b"\x01(a|ab)(c|bcd)*d?\0abcdbcdd",
        b"\x01^[[:alpha:]_][[:alnum:]_]*$\0name_1",
        b"\x00\\(a*\\)b\\1\\{2,3\\}\0aabaaaa",
        b"\x03a{2,}[^x-z]+|\\bq\0AAAbc q",
        b"\x05^.*(foo)+.?$\0one\nfoofoo\ntwo",
        b"\x01((a*)*(b|)+)*c\0aaaaaaaaaaaaaaaaaaaaab",
    ];
    hxfuzz::run("regex", &seeds, search);
}

#[test]
fn deeply_nested_patterns_are_refused_or_matched() {
    for (open, close) in [("(", ")"), ("(a|", ")"), ("\\(", "\\)")] {
        let pattern = [open.repeat(100_000), close.repeat(100_000)].concat();
        for extended in [false, true] {
            let _ = Regex::new(pattern.as_bytes(), syntax(u8::from(extended)));
        }
    }
    let stars = format!("a{}", "*".repeat(100_000));
    if let Ok(regex) = Regex::new(stars.as_bytes(), syntax(1)) {
        let _ = regex.is_match(b"aaaa");
    }
}
