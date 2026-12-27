use hxweb_wire::{Url, encode_form};

use crate::controls;
use crate::dom::{Document, NodeId};

const BOUNDARY: &str = "----NookBrowserForm7d1f03c2";

pub struct Submission {
    pub url: Url,
    pub method: &'static str,
    pub kind: Option<String>,
    pub body: Vec<u8>,
}

fn encoded(entries: &[(String, String)]) -> String {
    let pairs = entries
        .iter()
        .map(|(n, v)| format!("{}={}", encode_form(n), encode_form(v)));
    pairs.collect::<Vec<_>>().join("&")
}

fn multipart(entries: &[(String, String)]) -> Vec<u8> {
    let quoted = |name: &str| name.replace('"', "%22").replace(['\r', '\n'], " ");
    let mut out = String::new();
    for (name, value) in entries {
        out.push_str(&format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n",
            quoted(name)
        ));
    }
    out.push_str(&format!("--{BOUNDARY}--\r\n"));
    out.into_bytes()
}

pub fn submission(document: &Document, base: &Url, form: NodeId, submitter: Option<NodeId>) -> Option<Submission> {
    let given = |own: &str, common: &str| {
        let own = submitter.and_then(|s| document.attribute(s, own));
        own.or(document.attribute(form, common)).unwrap_or("").trim()
    };
    let action = given("formaction", "action");
    let mut url = if action.is_empty() {
        base.clone()
    } else {
        base.join(action)?
    };
    let entries = controls::entries(document, form, submitter);
    if !given("formmethod", "method").eq_ignore_ascii_case("post") {
        url.query = Some(encoded(&entries));
        url.fragment = None;
        return Some(Submission {
            url,
            method: "GET",
            kind: None,
            body: Vec::new(),
        });
    }
    let is_multipart = given("formenctype", "enctype").eq_ignore_ascii_case("multipart/form-data");
    let (kind, body) = match is_multipart {
        true => (format!("multipart/form-data; boundary={BOUNDARY}"), multipart(&entries)),
        false => (
            "application/x-www-form-urlencoded".into(),
            encoded(&entries).into_bytes(),
        ),
    };
    Some(Submission {
        url,
        method: "POST",
        kind: Some(kind),
        body,
    })
}
