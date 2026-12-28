use crate::dom::{Document, Element, NodeId};

pub struct Shown {
    pub text: String,
    pub placeholder: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Text,
    Area,
    Check,
    Radio,
    Submit,
    Button,
    Select,
    File,
    Other,
}

pub fn kind_of(element: &Element) -> Option<ControlKind> {
    let kind = element.get("type").unwrap_or("").to_ascii_lowercase();
    Some(match (element.tag.as_str(), kind.as_str()) {
        ("textarea", _) => ControlKind::Area,
        ("select", _) => ControlKind::Select,
        ("button", "button") => ControlKind::Button,
        ("button", "reset") => ControlKind::Other,
        ("button", _) => ControlKind::Submit,
        ("input", "submit" | "image") => ControlKind::Submit,
        ("input", "button") => ControlKind::Button,
        ("input", "checkbox") => ControlKind::Check,
        ("input", "radio") => ControlKind::Radio,
        ("input", "file") => ControlKind::File,
        ("input", "hidden" | "reset" | "range" | "color") => ControlKind::Other,
        ("input", _) => ControlKind::Text,
        _ => return None,
    })
}

pub fn is_editable(element: &Element) -> bool {
    matches!(kind_of(element), Some(ControlKind::Text | ControlKind::Area))
        && !element.has("disabled")
        && !element.has("readonly")
}

pub fn options(document: &Document, select: NodeId) -> Vec<NodeId> {
    document
        .descendants(select)
        .filter(|n| document.is(*n, "option"))
        .collect()
}

pub fn selected_option(document: &Document, select: NodeId) -> Option<NodeId> {
    let all = options(document, select);
    let chosen = all
        .iter()
        .rev()
        .find(|o| document.element(**o).is_some_and(|e| e.has("selected")));
    chosen.or(all.first()).copied()
}

pub fn label(document: &Document, option: NodeId) -> String {
    let text = document.text_content(option);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn value(document: &Document, node: NodeId) -> String {
    let Some(element) = document.element(node) else {
        return String::new();
    };
    match element.tag.as_str() {
        "textarea" => match &element.control.value {
            Some(value) => value.clone(),
            None => document.text_content(node),
        },
        "select" => selected_option(document, node).map_or_else(String::new, |o| value(document, o)),
        "option" => match element.get("value") {
            Some(value) => value.into(),
            None => label(document, node),
        },
        _ => {
            let default = match kind_of(element) {
                Some(ControlKind::Check | ControlKind::Radio) => "on",
                _ => "",
            };
            let given = element.control.value.as_deref();
            given.or(element.get("value")).unwrap_or(default).into()
        }
    }
}

pub fn slider_share(element: &Element, value: &str) -> f32 {
    let number = |text: Option<&str>| {
        text.and_then(|t| t.trim().parse::<f32>().ok())
            .filter(|n| n.is_finite())
    };
    let least = number(element.get("min")).unwrap_or(0.0);
    let most = number(element.get("max")).unwrap_or(100.0).max(least);
    let held = number(Some(value)).unwrap_or(least / 2.0 + most / 2.0);
    ((held - least) / (most - least).max(f32::MIN_POSITIVE)).clamp(0.0, 1.0)
}

pub fn is_checked(element: &Element) -> bool {
    element.control.checked.unwrap_or_else(|| element.has("checked"))
}

fn format_hint(element: &Element) -> &'static str {
    let kind = element.get("type").unwrap_or("").to_ascii_lowercase();
    match kind.as_str() {
        "date" => "yyyy-mm-dd",
        "time" => "--:--",
        "datetime-local" => "yyyy-mm-dd --:--",
        "month" => "yyyy-mm",
        "week" => "yyyy-Www",
        _ => "",
    }
}

pub fn shown_text(document: &Document, node: NodeId, element: &Element) -> Option<Shown> {
    let plain = |text: String| {
        Some(Shown {
            text,
            placeholder: false,
        })
    };
    match kind_of(element)? {
        ControlKind::Text | ControlKind::Area => {
            let text = value(document, node);
            if text.is_empty() {
                return Some(Shown {
                    text: element
                        .get("placeholder")
                        .unwrap_or_else(|| format_hint(element))
                        .into(),
                    placeholder: true,
                });
            }
            let hidden = element.get("type").is_some_and(|t| t.eq_ignore_ascii_case("password"));
            plain(if hidden {
                "•".repeat(text.chars().count())
            } else {
                text
            })
        }
        ControlKind::File => {
            let prompt = if element.has("multiple") {
                "Choose files"
            } else {
                "Choose a file"
            };
            let chosen = element.control.value.as_deref().and_then(|v| v.rsplit('\\').next());
            plain(chosen.map_or_else(|| prompt.into(), |name| format!("{prompt}: {name}")))
        }
        ControlKind::Select => plain(selected_option(document, node).map_or_else(String::new, |o| label(document, o))),
        _ if element.tag == "button" => None,
        ControlKind::Submit if element.get("type").is_some_and(|t| t.eq_ignore_ascii_case("image")) => None,
        ControlKind::Submit => plain(element.get("value").unwrap_or("Submit").into()),
        ControlKind::Button => plain(element.get("value").unwrap_or("").into()),
        _ if element.get("type") == Some("reset") => plain(element.get("value").unwrap_or("Reset").into()),
        _ => plain(String::new()),
    }
}

pub fn form_of(document: &Document, node: NodeId) -> Option<NodeId> {
    match document.attribute(node, "form") {
        Some(id) => document.by_id(id).filter(|f| document.is(*f, "form")),
        None => document.ancestors(node).skip(1).find(|a| document.is(*a, "form")),
    }
}

pub fn entries(document: &Document, form: NodeId, submitter: Option<NodeId>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for node in document.descendants(crate::dom::ROOT) {
        let Some(element) = document.element(node) else {
            continue;
        };
        let (Some(kind), Some(name)) = (kind_of(element), element.get("name").filter(|n| !n.is_empty())) else {
            continue;
        };
        if element.has("disabled") || form_of(document, node) != Some(form) {
            continue;
        }
        let hidden = element.get("type").is_some_and(|t| t.eq_ignore_ascii_case("hidden"));
        let included = match kind {
            ControlKind::Text | ControlKind::Area | ControlKind::Select => true,
            ControlKind::Check | ControlKind::Radio => is_checked(element),
            ControlKind::Submit => submitter == Some(node),
            ControlKind::Button | ControlKind::File => false,
            ControlKind::Other => hidden,
        };
        if included {
            out.push((name.into(), value(document, node)));
        }
    }
    out
}

pub fn default_button(document: &Document, form: NodeId) -> Option<NodeId> {
    let is_submit = |n: &NodeId| {
        let kind = document.element(*n).and_then(kind_of);
        kind == Some(ControlKind::Submit) && form_of(document, *n) == Some(form)
    };
    document.descendants(crate::dom::ROOT).find(is_submit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_stands_where_its_value_is_between_its_ends() {
        let document = crate::html::parse("<input type=range min=10 max=20 id=a><input type=range id=b>", false);
        let element = |id: &str| document.by_id(id).and_then(|n| document.element(n)).expect("an input");
        assert_eq!(slider_share(element("a"), "12.5"), 0.25);
        assert_eq!(slider_share(element("a"), "90"), 1.0);
        assert_eq!(slider_share(element("a"), ""), 0.5);
        assert_eq!(slider_share(element("b"), "nan"), 0.5);
    }
}
