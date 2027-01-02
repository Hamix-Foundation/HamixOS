use core::ffi::{CStr, c_char, c_int};

pub const FNM_NOMATCH: c_int = 1;
pub const FNM_NOESCAPE: c_int = 0x01;
pub const FNM_PATHNAME: c_int = 0x02;
pub const FNM_PERIOD: c_int = 0x04;
pub const FNM_LEADING_DIR: c_int = 0x08;
pub const FNM_CASEFOLD: c_int = 0x10;

#[derive(Clone, Copy)]
struct Rules {
    escape: bool,
    pathname: bool,
    period: bool,
    leading_dir: bool,
    casefold: bool,
}

impl Rules {
    fn of(flags: c_int) -> Self {
        Self {
            escape: flags & FNM_NOESCAPE == 0,
            pathname: flags & FNM_PATHNAME != 0,
            period: flags & FNM_PERIOD != 0,
            leading_dir: flags & FNM_LEADING_DIR != 0,
            casefold: flags & FNM_CASEFOLD != 0,
        }
    }

    fn same(&self, a: u8, b: u8) -> bool {
        match self.casefold {
            true => a.eq_ignore_ascii_case(&b),
            false => a == b,
        }
    }

    fn hidden(&self, name: &[u8], at: usize) -> bool {
        self.period && name.get(at) == Some(&b'.') && (at == 0 || (self.pathname && name[at - 1] == b'/'))
    }
}

fn other_case(c: u8) -> u8 {
    match c.is_ascii_lowercase() {
        true => c.to_ascii_uppercase(),
        false => c.to_ascii_lowercase(),
    }
}

fn class_holds(name: &[u8], c: u8) -> bool {
    match name {
        b"alnum" => c.is_ascii_alphanumeric(),
        b"alpha" => c.is_ascii_alphabetic(),
        b"blank" => c == b' ' || c == b'\t',
        b"cntrl" => c.is_ascii_control(),
        b"digit" => c.is_ascii_digit(),
        b"graph" => c.is_ascii_graphic(),
        b"lower" => c.is_ascii_lowercase(),
        b"print" => c.is_ascii_graphic() || c == b' ',
        b"punct" => c.is_ascii_punctuation(),
        b"space" => c.is_ascii_whitespace() || c == 0x0b,
        b"upper" => c.is_ascii_uppercase(),
        b"xdigit" => c.is_ascii_hexdigit(),
        _ => false,
    }
}

fn bracket(pattern: &[u8], c: u8, rules: &Rules) -> Option<(bool, usize)> {
    let mut at = 0;
    let negate = matches!(pattern.first(), Some(b'!' | b'^'));
    if negate {
        at += 1;
    }
    let mut matched = false;
    let mut first = true;
    loop {
        let mut low = *pattern.get(at)?;
        if low == b']' && !first {
            return Some((matched != negate, at + 1));
        }
        first = false;
        if low == b'['
            && let Some(&kind @ (b':' | b'=' | b'.')) = pattern.get(at + 1)
        {
            let inner = pattern.get(at + 2..)?;
            let length = inner.windows(2).position(|w| w == [kind, b']'])?;
            let name = &inner[..length];
            matched |= match kind {
                b':' => class_holds(name, c) || (rules.casefold && class_holds(name, other_case(c))),
                _ => name.len() == 1 && rules.same(name[0], c),
            };
            at += length + 4;
            continue;
        }
        if low == b'\\' && rules.escape {
            at += 1;
            low = *pattern.get(at)?;
        }
        at += 1;
        let mut high = low;
        if pattern.get(at) == Some(&b'-') && pattern.get(at + 1).is_some_and(|&b| b != b']') {
            high = pattern[at + 1];
            at += 2;
            if high == b'\\' && rules.escape {
                high = *pattern.get(at)?;
                at += 1;
            }
        }
        let folded = |x: u8| match rules.casefold {
            true => x.to_ascii_lowercase(),
            false => x,
        };
        if (folded(low)..=folded(high)).contains(&folded(c)) || (low..=high).contains(&c) {
            matched = true;
        }
    }
}

fn element(pattern: &[u8], p: usize, name: &[u8], n: usize, rules: &Rules) -> Option<usize> {
    let c = *name.get(n)?;
    match pattern[p] {
        b'?' => {
            let refused = (c == b'/' && rules.pathname) || rules.hidden(name, n);
            (!refused).then_some(p + 1)
        }
        b'[' => {
            if (c == b'/' && rules.pathname) || rules.hidden(name, n) {
                return None;
            }
            match bracket(&pattern[p + 1..], c, rules) {
                Some((matched, used)) => matched.then_some(p + 1 + used),
                None => (c == b'[').then_some(p + 1),
            }
        }
        b'\\' if rules.escape && p + 1 < pattern.len() => rules.same(c, pattern[p + 1]).then_some(p + 2),
        literal => rules.same(c, literal).then_some(p + 1),
    }
}

struct Star {
    after: usize,
    start: usize,
}

fn matches(pattern: &[u8], name: &[u8], rules: &Rules) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star: Option<Star> = None;
    loop {
        if pattern.get(p) == Some(&b'*') {
            while pattern.get(p) == Some(&b'*') {
                p += 1;
            }
            if !rules.hidden(name, n) {
                if p < pattern.len() {
                    star = Some(Star { after: p, start: n });
                    continue;
                }
                if !rules.pathname || rules.leading_dir || !name[n..].contains(&b'/') {
                    return true;
                }
            }
        } else if p == pattern.len() {
            if n == name.len() || (rules.leading_dir && name[n] == b'/') {
                return true;
            }
        } else if let Some(next) = element(pattern, p, name, n, rules) {
            p = next;
            n += 1;
            continue;
        }
        let Some(last) = &mut star else {
            return false;
        };
        match name.get(last.start) {
            None => return false,
            Some(b'/') if rules.pathname => return false,
            Some(_) => last.start += 1,
        }
        (p, n) = (last.after, last.start);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnmatch(pattern: *const c_char, name: *const c_char, flags: c_int) -> c_int {
    let pattern = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    match matches(pattern, name, &Rules::of(flags)) {
        true => 0,
        false => FNM_NOMATCH,
    }
}
