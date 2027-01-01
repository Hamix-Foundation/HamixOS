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

fn matches(pattern: &[u8], name: &[u8], mut n: usize, rules: &Rules) -> bool {
    let mut p = 0;
    while p < pattern.len() {
        match pattern[p] {
            b'*' => {
                while pattern.get(p) == Some(&b'*') {
                    p += 1;
                }
                if rules.hidden(name, n) {
                    return false;
                }
                if p == pattern.len() {
                    return !rules.pathname || rules.leading_dir || !name[n..].contains(&b'/');
                }
                let mut start = n;
                loop {
                    if matches(&pattern[p..], name, start, rules) {
                        return true;
                    }
                    match name.get(start) {
                        None => return false,
                        Some(b'/') if rules.pathname => return false,
                        Some(_) => start += 1,
                    }
                }
            }
            b'?' => {
                match name.get(n) {
                    None => return false,
                    Some(b'/') if rules.pathname => return false,
                    Some(_) if rules.hidden(name, n) => return false,
                    Some(_) => {}
                }
                n += 1;
                p += 1;
            }
            b'[' => {
                let Some(&c) = name.get(n) else {
                    return false;
                };
                if (c == b'/' && rules.pathname) || rules.hidden(name, n) {
                    return false;
                }
                match bracket(&pattern[p + 1..], c, rules) {
                    Some((true, used)) => {
                        p += 1 + used;
                        n += 1;
                    }
                    Some((false, _)) => return false,
                    None if c == b'[' => {
                        p += 1;
                        n += 1;
                    }
                    None => return false,
                }
            }
            b'\\' if rules.escape && p + 1 < pattern.len() => {
                if !name.get(n).is_some_and(|&c| rules.same(c, pattern[p + 1])) {
                    return false;
                }
                p += 2;
                n += 1;
            }
            literal => {
                if !name.get(n).is_some_and(|&c| rules.same(c, literal)) {
                    return false;
                }
                p += 1;
                n += 1;
            }
        }
    }
    n == name.len() || (rules.leading_dir && name[n] == b'/')
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fnmatch(pattern: *const c_char, name: *const c_char, flags: c_int) -> c_int {
    let pattern = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    match matches(pattern, name, 0, &Rules::of(flags)) {
        true => 0,
        false => FNM_NOMATCH,
    }
}
