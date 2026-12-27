use alloc::format;
use alloc::string::String;

use crate::url::Url;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Referrer {
    #[default]
    StrictOriginWhenCrossOrigin,
    NoReferrer,
    NoReferrerWhenDowngrade,
    SameOrigin,
    Origin,
    StrictOrigin,
    OriginWhenCrossOrigin,
    UnsafeUrl,
}

const NAMED: [(Referrer, &str); 8] = [
    (Referrer::StrictOriginWhenCrossOrigin, "strict-origin-when-cross-origin"),
    (Referrer::NoReferrer, "no-referrer"),
    (Referrer::NoReferrerWhenDowngrade, "no-referrer-when-downgrade"),
    (Referrer::SameOrigin, "same-origin"),
    (Referrer::Origin, "origin"),
    (Referrer::StrictOrigin, "strict-origin"),
    (Referrer::OriginWhenCrossOrigin, "origin-when-cross-origin"),
    (Referrer::UnsafeUrl, "unsafe-url"),
];

impl Referrer {
    pub fn last_named(list: &str) -> Option<Self> {
        list.split(',').rev().find_map(|word| {
            let word = word.trim();
            NAMED
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(word))
                .map(|(policy, _)| *policy)
        })
    }

    pub fn value(self, page: &Url, target: &Url) -> Option<String> {
        let full = || format!("{}{}", page.origin(), page.target());
        let origin = || format!("{}/", page.origin());
        let is_same = page.origin() == target.origin();
        let is_downgrade = page.is_secure() && !target.is_secure();
        match self {
            Self::NoReferrer => None,
            Self::UnsafeUrl => Some(full()),
            Self::Origin => Some(origin()),
            Self::SameOrigin => is_same.then(full),
            Self::OriginWhenCrossOrigin => Some(if is_same { full() } else { origin() }),
            Self::NoReferrerWhenDowngrade => (!is_downgrade).then(full),
            Self::StrictOrigin => (!is_downgrade).then(origin),
            Self::StrictOriginWhenCrossOrigin => (!is_downgrade).then(|| if is_same { full() } else { origin() }),
        }
    }

    pub(crate) fn byte(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_byte(byte: u8) -> Option<Self> {
        NAMED.get(usize::from(byte)).map(|(policy, _)| *policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_policy_tells_as_much_as_it_says() {
        let url = |text| Url::parse(text).expect("a url");
        let page = url("https://a.test/path?secret=1#part");
        let (same, other, plain) = (url("https://a.test/x"), url("https://b.test/"), url("http://a.test/"));
        let told = |policy: Referrer, target: &Url| policy.value(&page, target);
        let full = Some(String::from("https://a.test/path?secret=1"));
        let origin = Some(String::from("https://a.test/"));
        let usual = Referrer::default();
        assert_eq!(told(usual, &same), full);
        assert_eq!(told(usual, &other), origin);
        assert_eq!(told(usual, &plain), None);
        assert_eq!(told(Referrer::NoReferrer, &same), None);
        assert_eq!(told(Referrer::SameOrigin, &other), None);
        assert_eq!(told(Referrer::Origin, &plain), origin);
        assert_eq!(told(Referrer::UnsafeUrl, &plain), full);
        for (policy, _) in NAMED {
            assert_eq!(Referrer::from_byte(policy.byte()), Some(policy));
        }
        assert_eq!(
            Referrer::last_named("no-referrer, origin, bogus"),
            Some(Referrer::Origin)
        );
        assert_eq!(Referrer::last_named("always"), None);
    }
}
