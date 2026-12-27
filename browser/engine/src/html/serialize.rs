use super::VOID;
use crate::dom::{Content, Document, NodeId};

fn escape(out: &mut String, text: &str, attribute: bool) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '<' if !attribute => out.push_str("&lt;"),
            '>' if !attribute => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

fn write(document: &Document, id: NodeId, out: &mut String) {
    match &document.node(id).content {
        Content::Text(text) => {
            let parent = document.parent(id).map_or("", |p| document.tag(p));
            match matches!(parent, "script" | "style" | "xmp" | "iframe" | "noscript") {
                true => out.push_str(text),
                false => escape(out, text, false),
            }
        }
        Content::Comment(text) => {
            out.push_str("<!--");
            out.push_str(text);
            out.push_str("-->");
        }
        Content::Doctype(name) => {
            out.push_str("<!DOCTYPE ");
            out.push_str(name);
            out.push('>');
        }
        Content::Document | Content::Fragment => write_children(document, id, out),
        Content::Element(element) => {
            out.push('<');
            out.push_str(&element.tag);
            for (name, value) in &element.attributes {
                out.push(' ');
                out.push_str(name);
                out.push_str("=\"");
                escape(out, value, true);
                out.push('"');
            }
            out.push('>');
            if VOID.contains(&element.tag.as_str()) {
                return;
            }
            write_children(document, id, out);
            out.push_str("</");
            out.push_str(&element.tag);
            out.push('>');
        }
    }
}

fn write_children(document: &Document, id: NodeId, out: &mut String) {
    document.children(id).for_each(|child| write(document, child, out));
}

pub fn inner_html(document: &Document, id: NodeId) -> String {
    let mut out = String::new();
    write_children(document, id, &mut out);
    out
}

pub fn outer_html(document: &Document, id: NodeId) -> String {
    let mut out = String::new();
    write(document, id, &mut out);
    out
}
