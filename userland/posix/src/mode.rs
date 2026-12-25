const USER: u32 = 0o4700;
const GROUP: u32 = 0o2070;
const OTHER: u32 = 0o0007;
const ALL: u32 = 0o7777;
const READ: u32 = 0o444;
const WRITE: u32 = 0o222;
const EXECUTE: u32 = 0o111;
const SETID: u32 = 0o6000;
const STICKY: u32 = 0o1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadMode;

fn who_mask(who: &str) -> Option<u32> {
    if who.is_empty() {
        return None;
    }
    Some(who.chars().fold(0, |mask, c| {
        mask | match c {
            'u' => USER,
            'g' => GROUP,
            'o' => OTHER | STICKY,
            _ => USER | GROUP | OTHER | STICKY,
        }
    }))
}

fn copy_bits(mode: u32, from: char) -> u32 {
    let bits = match from {
        'u' => (mode >> 6) & 7,
        'g' => (mode >> 3) & 7,
        _ => mode & 7,
    };
    bits * 0o111
}

pub fn apply(spec: &str, mode: u32, directory: bool, umask: u32) -> Result<u32, BadMode> {
    if !spec.is_empty() && spec.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        let value = u32::from_str_radix(spec, 8).map_err(|_| BadMode)?;
        return (value <= ALL).then_some(value).ok_or(BadMode);
    }
    let mut mode = mode & ALL;
    for clause in spec.split(',') {
        let split = clause.find(['+', '-', '=']).ok_or(BadMode)?;
        let (who, mut rest) = clause.split_at(split);
        if !who.chars().all(|c| matches!(c, 'u' | 'g' | 'o' | 'a')) {
            return Err(BadMode);
        }
        let explicit = who_mask(who);
        let mask = explicit.unwrap_or(USER | GROUP | OTHER | STICKY);
        while let Some(op) = rest.chars().next() {
            if !matches!(op, '+' | '-' | '=') {
                return Err(BadMode);
            }
            rest = &rest[1..];
            let end = rest.find(['+', '-', '=']).unwrap_or(rest.len());
            let (perms, tail) = rest.split_at(end);
            rest = tail;
            let mut bits = 0;
            for p in perms.chars() {
                bits |= match p {
                    'r' => READ,
                    'w' => WRITE,
                    'x' => EXECUTE,
                    'X' if directory || mode & EXECUTE != 0 => EXECUTE,
                    'X' => 0,
                    's' => SETID,
                    't' => STICKY,
                    'u' | 'g' | 'o' => copy_bits(mode, p),
                    _ => return Err(BadMode),
                };
            }
            let mut effective = bits & mask;
            if explicit.is_none() {
                effective &= !umask;
            }
            mode = match op {
                '+' => mode | effective,
                '-' => mode & !effective,
                _ => (mode & !mask) | effective,
            };
        }
    }
    Ok(mode)
}

pub fn symbolic(mode: u32) -> String {
    let triple = |shift: u32| {
        let bits = (mode >> shift) & 7;
        let mut s = String::new();
        if bits & 4 != 0 {
            s.push('r');
        }
        if bits & 2 != 0 {
            s.push('w');
        }
        if bits & 1 != 0 {
            s.push('x');
        }
        s
    };
    format!("u={},g={},o={}", triple(6), triple(3), triple(0))
}

pub fn listing(mode: u32, kind: char) -> String {
    let mut s = String::with_capacity(10);
    s.push(kind);
    let special = [(0o4000, 's', 'S'), (0o2000, 's', 'S'), (0o1000, 't', 'T')];
    for (i, shift) in [6u32, 3, 0].into_iter().enumerate() {
        let bits = (mode >> shift) & 7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        let (flag, with_x, without_x) = special[i];
        s.push(match (mode & flag != 0, bits & 1 != 0) {
            (true, true) => with_x,
            (true, false) => without_x,
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    s
}
