use hxsign::{sha256, sha384, sha512};
use hxweb_wire::{Response, Url};

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Clone, Debug, Default)]
pub struct Policy {
    lists: Vec<Rules>,
}

#[derive(Clone, Debug, Default)]
struct Rules {
    script: Option<Vec<String>>,
    element: Option<Vec<String>>,
    handler: Option<Vec<String>>,
    connect: Option<Vec<String>>,
    frame: Option<Vec<String>>,
    media: Option<Vec<String>>,
    ancestors: Option<Vec<String>>,
    image: Option<Vec<String>>,
    font: Option<Vec<String>>,
    form: Option<Vec<String>>,
    base: Option<Vec<String>>,
}

pub fn to_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let word = part
            .iter()
            .chain([0u8; 2].iter())
            .take(3)
            .fold(0u32, |w, b| w << 8 | u32::from(*b));
        for i in 0..4 {
            let digit = BASE64[(word >> (18 - 6 * i) & 63) as usize];
            out.push(if i > part.len() { '=' } else { char::from(digit) });
        }
    }
    out
}

fn host_fits(source: &str, url: &Url, own: &Url) -> bool {
    let (scheme, rest) = source.split_once("://").map_or((None, source), |(s, r)| (Some(s), r));
    let (place, path) = rest.split_once('/').map_or((rest, ""), |(p, path)| (p, path));
    let (host, port) = place.rsplit_once(':').map_or((place, None), |(h, p)| (h, Some(p)));
    let upgrades = |wanted: &str| wanted == url.scheme || wanted == "http" && url.scheme == "https";
    let scheme_fits = scheme.map_or_else(|| upgrades(&own.scheme), upgrades);
    let host_fits = match host.strip_prefix("*.") {
        Some(suffix) => url.host.strip_suffix(suffix).is_some_and(|rest| rest.ends_with('.')),
        None => host == "*" || host.eq_ignore_ascii_case(&url.host),
    };
    let port_fits = match port {
        None => url.port.is_none(),
        Some(port) => port == "*" || port == url.effective_port().to_string(),
    };
    let here = url.path.trim_start_matches('/');
    let path_fits = path.is_empty()
        || if path.ends_with('/') {
            here.starts_with(path)
        } else {
            here == path
        };
    scheme_fits && host_fits && port_fits && path_fits
}

fn allows(list: &[String], url: &Url, own: &Url) -> bool {
    list.iter().any(|source| match source.as_str() {
        "'self'" => url.origin() == own.origin(),
        "*" => url.is_web(),
        source if source.starts_with('\'') => false,
        source => match source.strip_suffix(':') {
            Some(scheme) => scheme == url.scheme,
            None => host_fits(source, url, own),
        },
    })
}

fn has(list: &[String], word: &str) -> bool {
    list.iter().any(|s| s == word)
}

fn has_nonce(list: &[String], nonce: Option<&str>) -> bool {
    nonce.is_some_and(|n| !n.is_empty() && has(list, &format!("'nonce-{n}'")))
}

impl Policy {
    pub fn add(&mut self, text: &str) {
        for policy in text.split(',') {
            let mut rules = Rules::default();
            let mut default = None;
            let mut child = None;
            for directive in policy.split(';') {
                let mut words = directive.split_ascii_whitespace();
                let Some(name) = words.next().map(str::to_ascii_lowercase) else {
                    continue;
                };
                let list = words.map(|w| {
                    if w.starts_with('\'') {
                        w.into()
                    } else {
                        w.to_ascii_lowercase()
                    }
                });
                let slot = match name.as_str() {
                    "default-src" => &mut default,
                    "script-src" => &mut rules.script,
                    "script-src-elem" => &mut rules.element,
                    "script-src-attr" => &mut rules.handler,
                    "connect-src" => &mut rules.connect,
                    "frame-src" => &mut rules.frame,
                    "media-src" => &mut rules.media,
                    "child-src" => &mut child,
                    "frame-ancestors" => &mut rules.ancestors,
                    "img-src" => &mut rules.image,
                    "font-src" => &mut rules.font,
                    "form-action" => &mut rules.form,
                    "base-uri" => &mut rules.base,
                    _ => continue,
                };
                if slot.is_none() {
                    *slot = Some(list.collect());
                }
            }
            rules.script = rules.script.or(default.clone());
            rules.element = rules.element.or_else(|| rules.script.clone());
            rules.handler = rules.handler.or_else(|| rules.script.clone());
            rules.frame = rules.frame.or(child).or(default.clone());
            rules.media = rules.media.or(default.clone());
            rules.image = rules.image.or(default.clone());
            rules.font = rules.font.or(default.clone());
            rules.connect = rules.connect.or(default);
            self.lists.push(rules);
        }
    }

    pub fn allows_script(&self, url: &Url, own: &Url, nonce: Option<&str>, by_script: bool) -> bool {
        self.lists.iter().filter_map(|r| r.element.as_ref()).all(|list| {
            let is_strict = has(list, "'strict-dynamic'");
            has_nonce(list, nonce) || is_strict && by_script || !is_strict && allows(list, url, own)
        })
    }

    pub fn allows_inline(&self, text: &str, nonce: Option<&str>) -> bool {
        self.allows_written(|r| r.element.as_ref(), text, nonce)
    }

    pub fn allows_handlers(&self) -> bool {
        self.allows_written(|r| r.handler.as_ref(), "", None)
    }

    fn allows_written(&self, pick: fn(&Rules) -> Option<&Vec<String>>, text: &str, nonce: Option<&str>) -> bool {
        self.lists.iter().filter_map(pick).all(|list| {
            let is_keyed = |s: &String| s.starts_with("'nonce-") || s.starts_with("'sha");
            let is_open = has(list, "'unsafe-inline'") && !list.iter().any(is_keyed);
            is_open || has_nonce(list, nonce) || list.iter().any(|s| is_hash_of(s, text.as_bytes()))
        })
    }

    pub fn allows_eval(&self) -> bool {
        let lists = self.lists.iter().filter_map(|r| r.script.as_ref());
        lists.into_iter().all(|list| has(list, "'unsafe-eval'"))
    }

    fn allows_by(&self, pick: fn(&Rules) -> Option<&Vec<String>>, url: &Url, own: &Url) -> bool {
        self.lists.iter().filter_map(pick).all(|list| allows(list, url, own))
    }

    pub fn allows_frame(&self, url: &Url, own: &Url) -> bool {
        self.allows_by(|r| r.frame.as_ref(), url, own)
    }

    pub fn allows_media(&self, url: &Url, own: &Url) -> bool {
        self.allows_by(|r| r.media.as_ref(), url, own)
    }

    pub fn allows_image(&self, url: &Url, own: &Url) -> bool {
        self.allows_by(|r| r.image.as_ref(), url, own)
    }

    pub fn allows_font(&self, url: &Url, own: &Url) -> bool {
        self.allows_by(|r| r.font.as_ref(), url, own)
    }

    pub fn allows_form(&self, url: &Url, own: &Url) -> bool {
        self.allows_by(|r| r.form.as_ref(), url, own)
    }

    pub fn allows_base(&self, url: &Url, own: &Url) -> bool {
        self.allows_by(|r| r.base.as_ref(), url, own)
    }

    pub fn allows_connection(&self, url: &Url, own: &Url) -> bool {
        self.allows_by(|r| r.connect.as_ref(), url, own)
    }

    pub fn allows_ancestors(&self, ancestors: &[Url], own: &Url) -> bool {
        let lists = self.lists.iter().filter_map(|r| r.ancestors.as_ref());
        lists
            .into_iter()
            .all(|list| ancestors.iter().all(|a| allows(list, a, own)))
    }

    pub fn has_ancestor_rule(&self) -> bool {
        self.lists.iter().any(|r| r.ancestors.is_some())
    }
}

const DIGESTS: [&str; 3] = ["sha256", "sha384", "sha512"];

fn is_hash_of(source: &str, bytes: &[u8]) -> bool {
    let Some((kind, wanted)) = source.trim_matches('\'').split_once('-') else {
        return false;
    };
    let digest = match kind {
        "sha256" => sha256(bytes).to_vec(),
        "sha384" => sha384(bytes).to_vec(),
        "sha512" => sha512(bytes).to_vec(),
        _ => return false,
    };
    to_base64(&digest) == wanted.replace('-', "+").replace('_', "/")
}

pub fn matches_integrity(metadata: &str, bytes: &[u8]) -> bool {
    let entries = || {
        metadata.split_ascii_whitespace().filter_map(|entry| {
            let hash = entry.split('?').next().unwrap_or(entry);
            let (kind, _) = hash.split_once('-')?;
            DIGESTS.iter().position(|d| *d == kind).map(|strength| (strength, hash))
        })
    };
    let Some(strongest) = entries().map(|(strength, _)| strength).max() else {
        return true;
    };
    entries().any(|(strength, hash)| strength == strongest && is_hash_of(hash, bytes))
}

pub fn has_acceptable_type(response: &Response, wanted: fn(&str) -> bool) -> bool {
    let sniffs = response
        .header("x-content-type-options")
        .is_none_or(|v| !v.trim().eq_ignore_ascii_case("nosniff"));
    let kind = response.header("content-type").unwrap_or("");
    let essence = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    sniffs || wanted(&essence)
}

pub fn is_script_type(essence: &str) -> bool {
    matches!(essence.split_once('/'), Some(("text" | "application", sub))
        if matches!(sub.trim_start_matches("x-"), "javascript" | "ecmascript" | "jscript" | "livescript"))
}

pub fn is_style_type(essence: &str) -> bool {
    essence == "text/css"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(text: &str) -> Policy {
        let mut policy = Policy::default();
        policy.add(text);
        policy
    }

    fn url(text: &str) -> Url {
        Url::parse(text).expect("a url")
    }

    #[test]
    fn integrity_takes_the_strongest_digest_it_knows() {
        let body = b"let x = 1;";
        let good = format!("sha256-{}", to_base64(&sha256(body)));
        let strong = format!("sha512-{}", to_base64(&sha512(body)));
        let bad = format!("sha384-{}", to_base64(&sha384(b"other")));
        assert!(matches_integrity(&good, body));
        assert!(matches_integrity("", body));
        assert!(matches_integrity("md5-abc", body));
        assert!(matches_integrity(
            &format!("{bad} sha384-nonsense {good} {strong}"),
            body
        ));
        assert!(!matches_integrity(&format!("{good} {bad}"), body));
        assert!(!matches_integrity(&good, b"let x = 2;"));
    }

    #[test]
    fn elements_handlers_and_eval_follow_their_own_lists() {
        let split = policy("script-src 'unsafe-eval'; script-src-elem 'nonce-n'; script-src-attr 'unsafe-inline'");
        assert!(split.allows_eval());
        assert!(split.allows_handlers());
        assert!(split.allows_inline("x", Some("n")));
        assert!(!split.allows_inline("x", None));
        let plain = policy("script-src 'unsafe-inline'");
        assert!(plain.allows_inline("x", None) && plain.allows_handlers() && !plain.allows_eval());
    }

    #[test]
    fn scripts_need_permission() {
        let own = url("https://a.example/page");
        let strict = policy("default-src 'none'; script-src 'self' https://*.cdn.example/js/ 'nonce-abc'");
        assert!(strict.allows_script(&url("https://a.example/x.js"), &own, None, false));
        assert!(strict.allows_script(&url("https://b.cdn.example/js/x.js"), &own, None, false));
        assert!(!strict.allows_script(&url("https://b.cdn.example/other.js"), &own, None, false));
        assert!(!strict.allows_script(&url("https://evil.example/x.js"), &own, None, false));
        assert!(strict.allows_script(&url("https://evil.example/x.js"), &own, Some("abc"), false));
        assert!(!strict.allows_inline("alert(1)", None) && strict.allows_inline("alert(1)", Some("abc")));
        assert!(!strict.allows_eval() && !strict.allows_connection(&url("https://a.example/"), &own));
        let hashed = policy("script-src 'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='");
        assert!(hashed.allows_inline("alert(1)", None) && !hashed.allows_inline("alert(2)", None));
        let shut = policy("default-src 'self'; form-action 'none'; base-uri 'self'; img-src data:");
        let (near, far) = (url("https://a.example/x"), url("https://evil.example/x"));
        assert!(!shut.allows_form(&near, &own) && shut.allows_base(&near, &own) && !shut.allows_base(&far, &own));
        assert!(!shut.allows_image(&near, &own) && shut.allows_font(&near, &own) && !shut.allows_font(&far, &own));
        assert!(policy("default-src 'none'").allows_form(&far, &own));
        let open = Policy::default();
        assert!(open.allows_inline("x", None) && open.allows_eval() && open.allows_handlers());
    }
}
