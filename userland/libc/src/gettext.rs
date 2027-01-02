use alloc::boxed::Box;
use alloc::ffi::CString;
use alloc::vec::Vec;
use core::cmp::Ordering as Order;
use core::ffi::{CStr, c_char, c_int, c_ulong};
use core::ptr;
use core::sync::atomic::AtomicPtr;

use hxrt::sync::Mutex;

use crate::errno::{self, EINVAL, Errno};
use crate::locale::{LC_MESSAGES, LocaleT, uselocale};

const DEFAULT_DOMAIN: &CStr = c"messages";
const DEFAULT_DIRECTORY: &CStr = c"/usr/local/share/locale";
const CODESET: &CStr = c"UTF-8";
const MAGIC: u32 = 0x9504_12de;
const HEADER_WORDS: usize = 5;
const ENTRY_BYTES: usize = 8;
const MAX_PLURALS: usize = 16;
const MAX_NESTING: usize = 64;

struct Binding {
    domain: CString,
    directory: &'static CStr,
}

struct Plural {
    forms: usize,
    expression: Vec<u8>,
}

struct Messages {
    data: &'static [u8],
    swapped: bool,
    count: usize,
    originals: usize,
    translations: usize,
    plural: Plural,
}

struct Catalog {
    path: Vec<u8>,
    messages: Option<Messages>,
}

struct State {
    domain: &'static CStr,
    bindings: Vec<Binding>,
    catalogs: Vec<Catalog>,
}

static STATE: AtomicPtr<Mutex<State>> = AtomicPtr::new(ptr::null_mut());

fn state() -> Option<&'static Mutex<State>> {
    crate::state::lazy(&STATE, || State {
        domain: DEFAULT_DOMAIN,
        bindings: Vec::new(),
        catalogs: Vec::new(),
    })
    .ok()
}

struct Expression<'a> {
    text: &'a [u8],
    at: usize,
    n: u64,
    nesting: usize,
}

const LEVELS: [&[&[u8]]; 6] = [
    &[b"||"],
    &[b"&&"],
    &[b"==", b"!="],
    &[b"<=", b">=", b"<", b">"],
    &[b"+", b"-"],
    &[b"*", b"/", b"%"],
];

fn apply(operator: &[u8], a: u64, b: u64) -> Option<u64> {
    Some(match operator {
        b"||" => u64::from(a != 0 || b != 0),
        b"&&" => u64::from(a != 0 && b != 0),
        b"==" => u64::from(a == b),
        b"!=" => u64::from(a != b),
        b"<=" => u64::from(a <= b),
        b">=" => u64::from(a >= b),
        b"<" => u64::from(a < b),
        b">" => u64::from(a > b),
        b"+" => a.wrapping_add(b),
        b"-" => a.wrapping_sub(b),
        b"*" => a.wrapping_mul(b),
        b"/" => a.checked_div(b)?,
        _ => a.checked_rem(b)?,
    })
}

impl Expression<'_> {
    fn evaluate(text: &[u8], n: u64) -> Option<u64> {
        let mut e = Expression {
            text,
            at: 0,
            n,
            nesting: 0,
        };
        let value = e.choice()?;
        e.skip_blanks();
        (e.at == text.len()).then_some(value)
    }

    fn skip_blanks(&mut self) {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn accept(&mut self, token: &[u8]) -> bool {
        self.skip_blanks();
        let found = self.text[self.at..].starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn choice(&mut self) -> Option<u64> {
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            return None;
        }
        let condition = self.binary(0)?;
        let value = match self.accept(b"?") {
            false => condition,
            true => {
                let yes = self.choice()?;
                if !self.accept(b":") {
                    return None;
                }
                let no = self.choice()?;
                if condition != 0 { yes } else { no }
            }
        };
        self.nesting -= 1;
        Some(value)
    }

    fn binary(&mut self, level: usize) -> Option<u64> {
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut value = self.binary(level + 1)?;
        while let Some(operator) = operators.iter().copied().find(|o| self.accept(o)) {
            let right = self.binary(level + 1)?;
            value = apply(operator, value, right)?;
        }
        Some(value)
    }

    fn unary(&mut self) -> Option<u64> {
        let mut inverted = false;
        let mut negations = 0;
        while self.accept(b"!") {
            inverted = !inverted;
            negations += 1;
        }
        let value = self.primary()?;
        Some(match (negations, inverted) {
            (0, _) => value,
            (_, true) => u64::from(value == 0),
            (_, false) => u64::from(value != 0),
        })
    }

    fn primary(&mut self) -> Option<u64> {
        if self.accept(b"(") {
            let value = self.choice()?;
            return self.accept(b")").then_some(value);
        }
        if self.accept(b"n") {
            return Some(self.n);
        }
        let digits = self.text[self.at..].iter().take_while(|b| b.is_ascii_digit()).count();
        let number = core::str::from_utf8(&self.text[self.at..self.at + digits]).ok()?;
        self.at += digits;
        number.parse().ok()
    }
}

impl Plural {
    fn germanic() -> Self {
        Self {
            forms: 2,
            expression: b"n!=1".to_vec(),
        }
    }

    fn parse(header: &[u8]) -> Option<Self> {
        let after = |text: &'_ [u8], key: &[u8]| -> Option<usize> {
            let at = text.windows(key.len()).position(|w| w == key)?;
            Some(at + key.len())
        };
        let line = &header[after(header, b"Plural-Forms:")?..];
        let line = line.split(|&b| b == b'\n').next()?;
        let count = &line[after(line, b"nplurals=")?..];
        let count = count.split(|&b| b == b';').next()?.trim_ascii();
        let expression = &line[after(line, b"plural=")?..];
        let expression = expression.split(|&b| b == b';').next()?;
        let forms = core::str::from_utf8(count).ok()?.parse().ok()?;
        let usable = (1..=MAX_PLURALS).contains(&forms) && Expression::evaluate(expression, 1).is_some();
        usable.then(|| Self {
            forms,
            expression: expression.to_vec(),
        })
    }

    fn form(&self, n: u64) -> usize {
        Expression::evaluate(&self.expression, n)
            .and_then(|form| usize::try_from(form).ok())
            .filter(|&form| form < self.forms)
            .unwrap_or(0)
    }
}

fn in_utf8(header: &[u8]) -> bool {
    let lower = header.to_ascii_lowercase();
    match lower.windows(8).position(|w| w == b"charset=") {
        Some(at) => {
            let name = &lower[at + 8..];
            [&b"utf-8"[..], b"utf8", b"us-ascii", b"ascii", b"charset"]
                .iter()
                .any(|known| name.starts_with(known))
        }
        None => true,
    }
}

fn until_nul(text: &[u8]) -> &[u8] {
    text.split(|&b| b == 0).next().unwrap_or_default()
}

impl Messages {
    fn parse(data: &'static [u8]) -> Option<Self> {
        let magic = u32::from_le_bytes(data.get(..4)?.try_into().ok()?);
        let swapped = magic == MAGIC.swap_bytes();
        if !swapped && magic != MAGIC {
            return None;
        }
        let mut messages = Self {
            data,
            swapped,
            count: 0,
            originals: 0,
            translations: 0,
            plural: Plural::germanic(),
        };
        let header: Vec<usize> = (0..HEADER_WORDS).map_while(|i| messages.word(4 * i)).collect();
        let &[_, revision, count, originals, translations] = &header[..] else {
            return None;
        };
        let table_fits = |at: usize| {
            count
                .checked_mul(ENTRY_BYTES)
                .and_then(|bytes| at.checked_add(bytes))
                .is_some_and(|end| end <= data.len())
        };
        if revision >> 16 > 1 || !table_fits(originals) || !table_fits(translations) {
            return None;
        }
        (messages.count, messages.originals, messages.translations) = (count, originals, translations);
        if let Some(header) = messages.find(b"") {
            if !in_utf8(header) {
                return None;
            }
            if let Some(plural) = Plural::parse(header) {
                messages.plural = plural;
            }
        }
        Some(messages)
    }

    fn word(&self, at: usize) -> Option<usize> {
        let word = u32::from_le_bytes(self.data.get(at..at + 4)?.try_into().ok()?);
        Some(if self.swapped { word.swap_bytes() } else { word } as usize)
    }

    fn text(&self, table: usize, index: usize) -> Option<&'static [u8]> {
        let at = table + index * ENTRY_BYTES;
        let (length, offset) = (self.word(at)?, self.word(at + 4)?);
        let end = offset.checked_add(length)?;
        (self.data.get(end) == Some(&0)).then(|| &self.data[offset..end])
    }

    fn find(&self, original: &[u8]) -> Option<&'static [u8]> {
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let middle = low + (high - low) / 2;
            match until_nul(self.text(self.originals, middle)?).cmp(original) {
                Order::Less => low = middle + 1,
                Order::Greater => high = middle,
                Order::Equal => return self.text(self.translations, middle),
            }
        }
        None
    }

    fn translate(&self, original: &[u8], n: Option<u64>) -> Option<&'static CStr> {
        let all = self.find(original)?;
        let start = match n.map(|n| self.plural.form(n)) {
            None | Some(0) => 0,
            Some(form) => all.iter().enumerate().filter(|(_, b)| **b == 0).nth(form - 1)?.0 + 1,
        };
        let offset = unsafe { all.as_ptr().add(start).offset_from(self.data.as_ptr()) } as usize;
        CStr::from_bytes_until_nul(&self.data[offset..])
            .ok()
            .filter(|text| !text.is_empty())
    }
}

fn load(path: &[u8]) -> Option<Messages> {
    let name = CString::new(path).ok()?;
    let data = crate::accounts::read_file(&name).ok()?;
    let data: &'static [u8] = data.leak();
    Messages::parse(data)
}

impl State {
    fn directory(&self, domain: &CStr) -> &'static CStr {
        self.bindings
            .iter()
            .find(|b| b.domain.as_c_str() == domain)
            .map_or(DEFAULT_DIRECTORY, |b| b.directory)
    }

    fn messages(&mut self, path: Vec<u8>) -> Option<&Messages> {
        let known = self.catalogs.iter().position(|c| c.path == path);
        let index = known.unwrap_or_else(|| {
            let messages = load(&path);
            self.catalogs.push(Catalog { path, messages });
            self.catalogs.len() - 1
        });
        self.catalogs[index].messages.as_ref()
    }
}

fn languages(category: c_int) -> Vec<Vec<u8>> {
    let locale = crate::locale::category_locale(category).unwrap_or_default();
    let territory = |name: &[u8]| {
        name.split(|b| matches!(b, b'.' | b'@'))
            .next()
            .unwrap_or_default()
            .to_vec()
    };
    if matches!(&territory(&locale)[..], b"" | b"C" | b"POSIX") {
        return Vec::new();
    }
    let preferred = crate::env::value(b"LANGUAGE")
        .filter(|l| !l.is_empty())
        .unwrap_or(&locale);
    let mut found: Vec<Vec<u8>> = Vec::new();
    for name in preferred
        .split(|&b| b == b':')
        .filter(|n| !n.is_empty() && !n.contains(&b'/'))
    {
        let with_territory = territory(name);
        let language = with_territory.split(|&b| b == b'_').next().unwrap_or_default().to_vec();
        for variant in [name.to_vec(), with_territory, language] {
            if !found.contains(&variant) {
                found.push(variant);
            }
        }
    }
    found
}

fn translation(
    domain: *const c_char,
    original: *const c_char,
    n: Option<u64>,
    category: c_int,
) -> Option<&'static CStr> {
    let original = unsafe { CStr::from_ptr(original) }.to_bytes();
    let category_name = crate::locale::category_name(category)?;
    let languages = languages(category);
    if languages.is_empty() {
        return None;
    }
    let mut state = state()?.lock();
    let domain = match domain.is_null() {
        true => state.domain,
        false => unsafe { CStr::from_ptr(domain) },
    };
    let directory = state.directory(domain);
    for language in languages {
        let path = [
            directory.to_bytes(),
            b"/",
            &language,
            b"/",
            category_name.to_bytes(),
            b"/",
            domain.to_bytes(),
            b".mo",
        ]
        .concat();
        if let Some(messages) = state.messages(path)
            && let Some(found) = messages.translate(original, n)
        {
            return Some(found);
        }
    }
    None
}

fn translated(
    domain: *const c_char,
    one: *const c_char,
    many: *const c_char,
    n: Option<c_ulong>,
    category: c_int,
) -> *mut c_char {
    let saved = errno::get();
    let found = match one.is_null() {
        true => None,
        false => translation(domain, one, n, category),
    };
    errno::set(Errno(saved));
    match (found, n) {
        (Some(text), _) => text.as_ptr().cast_mut(),
        (None, None | Some(1)) => one.cast_mut(),
        (None, Some(_)) => many.cast_mut(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gettext(text: *const c_char) -> *mut c_char {
    translated(ptr::null(), text, text, None, LC_MESSAGES)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dgettext(domain: *const c_char, text: *const c_char) -> *mut c_char {
    translated(domain, text, text, None, LC_MESSAGES)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcgettext(domain: *const c_char, text: *const c_char, category: c_int) -> *mut c_char {
    translated(domain, text, text, None, category)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ngettext(one: *const c_char, many: *const c_char, n: c_ulong) -> *mut c_char {
    translated(ptr::null(), one, many, Some(n), LC_MESSAGES)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dngettext(
    domain: *const c_char,
    one: *const c_char,
    many: *const c_char,
    n: c_ulong,
) -> *mut c_char {
    translated(domain, one, many, Some(n), LC_MESSAGES)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcngettext(
    domain: *const c_char,
    one: *const c_char,
    many: *const c_char,
    n: c_ulong,
    category: c_int,
) -> *mut c_char {
    translated(domain, one, many, Some(n), category)
}

fn within<T>(locale: LocaleT, call: impl FnOnce() -> T) -> T {
    let previous = uselocale(locale);
    let result = call();
    uselocale(previous);
    result
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gettext_l(text: *const c_char, locale: LocaleT) -> *mut c_char {
    within(locale, || translated(ptr::null(), text, text, None, LC_MESSAGES))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dgettext_l(domain: *const c_char, text: *const c_char, locale: LocaleT) -> *mut c_char {
    within(locale, || translated(domain, text, text, None, LC_MESSAGES))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcgettext_l(
    domain: *const c_char,
    text: *const c_char,
    category: c_int,
    locale: LocaleT,
) -> *mut c_char {
    within(locale, || translated(domain, text, text, None, category))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ngettext_l(
    one: *const c_char,
    many: *const c_char,
    n: c_ulong,
    locale: LocaleT,
) -> *mut c_char {
    within(locale, || translated(ptr::null(), one, many, Some(n), LC_MESSAGES))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dngettext_l(
    domain: *const c_char,
    one: *const c_char,
    many: *const c_char,
    n: c_ulong,
    locale: LocaleT,
) -> *mut c_char {
    within(locale, || translated(domain, one, many, Some(n), LC_MESSAGES))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dcngettext_l(
    domain: *const c_char,
    one: *const c_char,
    many: *const c_char,
    n: c_ulong,
    category: c_int,
    locale: LocaleT,
) -> *mut c_char {
    within(locale, || translated(domain, one, many, Some(n), category))
}

fn kept(text: *const c_char) -> &'static CStr {
    Box::leak(CString::from(unsafe { CStr::from_ptr(text) }).into_boxed_c_str())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn textdomain(domain: *const c_char) -> *mut c_char {
    let Some(state) = state() else {
        return ptr::null_mut();
    };
    let mut state = state.lock();
    if !domain.is_null() {
        let wanted = unsafe { CStr::from_ptr(domain) };
        if wanted.is_empty() {
            state.domain = DEFAULT_DOMAIN;
        } else if state.domain != wanted {
            state.domain = kept(domain);
        }
    }
    state.domain.as_ptr().cast_mut()
}

fn valid_domain<'a>(domain: *const c_char) -> Option<&'a CStr> {
    (!domain.is_null())
        .then(|| unsafe { CStr::from_ptr(domain) })
        .filter(|d| !d.is_empty())
}

fn refuse() -> *mut c_char {
    errno::set(Errno(EINVAL));
    ptr::null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bindtextdomain(domain: *const c_char, directory: *const c_char) -> *mut c_char {
    let (Some(domain), Some(state)) = (valid_domain(domain), state()) else {
        return refuse();
    };
    let mut state = state.lock();
    if !directory.is_null() && state.directory(domain) != unsafe { CStr::from_ptr(directory) } {
        let directory = kept(directory);
        match state.bindings.iter_mut().find(|b| b.domain.as_c_str() == domain) {
            Some(binding) => binding.directory = directory,
            None => state.bindings.push(Binding {
                domain: domain.into(),
                directory,
            }),
        }
    }
    state.directory(domain).as_ptr().cast_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn bind_textdomain_codeset(domain: *const c_char, codeset: *const c_char) -> *mut c_char {
    if valid_domain(domain).is_none() {
        return refuse();
    }
    if codeset.is_null() {
        return CODESET.as_ptr().cast_mut();
    }
    let wanted = unsafe { CStr::from_ptr(codeset) }.to_bytes();
    match wanted.eq_ignore_ascii_case(b"UTF-8") || wanted.eq_ignore_ascii_case(b"UTF8") {
        true => CODESET.as_ptr().cast_mut(),
        false => refuse(),
    }
}

pub(crate) fn is_quiet() -> bool {
    crate::state::created(&STATE).is_none_or(Mutex::is_free)
}
