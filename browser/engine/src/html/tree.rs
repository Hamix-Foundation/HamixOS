use std::rc::Rc;

use super::VOID;
use super::entities::unescape_into;
use super::tokenizer::{Token, Tokenizer};
use crate::atom::Atom;
use crate::dom::{Content, Document, Element, NodeId, ROOT};

const MAX_DEPTH: usize = 400;
const RAW: [&str; 8] = [
    "script", "style", "title", "textarea", "xmp", "iframe", "noembed", "noframes",
];
const HEAD_ONLY: [&str; 9] = [
    "base", "basefont", "bgsound", "link", "meta", "title", "style", "script", "template",
];
const FORMATTING: [&str; 14] = [
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];
const CLOSES_PARAGRAPH: [&str; 39] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "listing",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "plaintext",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "ul",
    "xmp",
];
const FORMATTING_WALLS: [&str; 7] = ["td", "th", "caption", "template", "object", "marquee", "applet"];

#[derive(Clone, Copy)]
struct Format {
    node: NodeId,
    wall: Option<NodeId>,
}

const SCOPE_LIMITS: [&str; 10] = [
    "html", "table", "td", "th", "caption", "template", "button", "object", "marquee", "applet",
];
const TABLE_PARTS: [&str; 5] = ["table", "tbody", "thead", "tfoot", "tr"];
const SECTIONS: [&str; 3] = ["tbody", "thead", "tfoot"];

struct Builder<'d> {
    document: &'d mut Document,
    open: Vec<NodeId>,
    formatting: Vec<Format>,
    head: Option<NodeId>,
    body: Option<NodeId>,
    fragment: bool,
    scripting: bool,
}

pub fn parse(text: &str, scripting: bool) -> Document {
    let mut document = Document::new();
    document.quirks = true;
    let mut builder = Builder {
        document: &mut document,
        open: Vec::new(),
        formatting: Vec::new(),
        head: None,
        body: None,
        fragment: false,
        scripting,
    };
    builder.run(text);
    builder.need_body();
    adopt_shadows(&mut document, ROOT);
    document
}

pub fn adopt_shadows(document: &mut Document, within: NodeId) {
    let is_shadow = |n: &NodeId| document.is(*n, "template") && document.attribute(*n, "shadowrootmode").is_some();
    let templates: Vec<NodeId> = document.descendants(within).filter(is_shadow).collect();
    for template in templates {
        let Some(host) = document.parent(template) else {
            continue;
        };
        if document.shadow(host).is_some() || document.element(host).is_none() {
            continue;
        }
        let is_open = document.attribute(template, "shadowrootmode") == Some("open");
        let root = document.attach_shadow(host, is_open, true);
        let children: Vec<NodeId> = document.children(template).collect();
        for child in children {
            document.append(root, child);
        }
        document.detach(template);
    }
}

pub fn parse_fragment(document: &mut Document, context: &str, text: &str) -> NodeId {
    let fragment = document.create(Content::Fragment);
    let root = document.create_element(context);
    let mut builder = Builder {
        document,
        open: vec![root],
        formatting: Vec::new(),
        head: None,
        body: Some(root),
        fragment: true,
        scripting: true,
    };
    if !RAW.contains(&context) && context != "noscript" {
        builder.run(text);
    } else if matches!(context, "title" | "textarea") {
        let mut plain = String::with_capacity(text.len());
        unescape_into(&mut plain, text, false);
        builder.text(&plain);
    } else {
        builder.text(text);
    }
    let children: Vec<NodeId> = document.children(root).collect();
    children.into_iter().for_each(|c| {
        document.append(fragment, c);
    });
    fragment
}

impl Builder<'_> {
    fn run(&mut self, text: &str) {
        let mut tokens = Tokenizer::new(text);
        while let Some(token) = tokens.next() {
            match token {
                Token::Start {
                    name,
                    attributes,
                    closed,
                } => {
                    let foreign = self.is_foreign();
                    self.start(name, attributes, closed);
                    let raw = RAW.contains(&name.as_str()) || (name == "noscript" && self.scripting);
                    if raw && !foreign && !closed {
                        tokens.expect_raw_text(name);
                    }
                }
                Token::End(name) => self.end(name),
                Token::Text(text) => {
                    let mut plain = String::with_capacity(text.len());
                    unescape_into(&mut plain, text, false);
                    self.text(&plain);
                }
                Token::RawText(text) => self.text(text),
                Token::Comment(text) => {
                    let parent = self.open.last().copied().unwrap_or(ROOT);
                    let comment = self.document.create(Content::Comment(text.into()));
                    self.document.append(parent, comment);
                }
                Token::Doctype(text) => {
                    self.document.quirks = !text.get(..4).is_some_and(|n| n.eq_ignore_ascii_case("html"));
                    let doctype = self.document.create(Content::Doctype(text.into()));
                    self.document.append(ROOT, doctype);
                }
            }
        }
    }

    fn current(&self) -> Option<NodeId> {
        self.open.last().copied()
    }

    fn tag_at(&self, index: usize) -> &'static str {
        self.document.tag(self.open[index])
    }

    fn current_tag(&self) -> &'static str {
        self.current().map_or("", |id| self.document.tag(id))
    }

    fn is_foreign(&self) -> bool {
        self.current()
            .and_then(|id| self.document.element(id))
            .is_some_and(|e| e.foreign && !matches!(e.tag.as_str(), "foreignobject" | "annotation-xml"))
    }

    fn push(&mut self, name: Atom, attributes: Vec<(Atom, Rc<str>)>, foreign: bool) -> NodeId {
        let element = Element::new(name, foreign, attributes);
        let id = self.document.create(Content::Element(Box::new(element)));
        let parent = self.current().unwrap_or(ROOT);
        let part = matches!(
            name.as_str(),
            "caption"
                | "colgroup"
                | "col"
                | "tbody"
                | "thead"
                | "tfoot"
                | "tr"
                | "td"
                | "th"
                | "script"
                | "style"
                | "template"
        );
        match TABLE_PARTS.contains(&self.document.tag(parent)) && !part && !foreign {
            true => self.foster(id),
            false => {
                self.document.append(parent, id);
            }
        }
        if self.open.len() < MAX_DEPTH {
            self.open.push(id);
        }
        id
    }

    fn foster(&mut self, id: NodeId) {
        let table = self.open.iter().rev().copied().find(|n| self.document.is(*n, "table"));
        let place = table.and_then(|t| self.document.parent(t).map(|p| (p, t)));
        match place {
            Some((parent, table)) => {
                self.document.insert_before(parent, id, Some(table));
            }
            None => {
                let parent = self.current().unwrap_or(ROOT);
                self.document.append(parent, id);
            }
        }
    }

    fn need_html(&mut self) {
        if self.open.is_empty() && !self.fragment {
            match self.document.root_element() {
                Some(root) => self.open.push(root),
                None => {
                    self.push(Atom::new("html"), Vec::new(), false);
                }
            }
        }
    }

    fn need_head(&mut self) {
        self.need_html();
        if self.head.is_none() && !self.fragment {
            self.head = Some(self.push(Atom::new("head"), Vec::new(), false));
        }
    }

    fn need_body(&mut self) {
        if self.body.is_some() {
            return;
        }
        self.need_head();
        self.open.truncate(1);
        self.body = Some(self.push(Atom::new("body"), Vec::new(), false));
    }

    fn in_head(&self) -> bool {
        self.body.is_none() && self.head.is_some()
    }

    fn in_scope(&self, wanted: &[&str], limits: &[&str]) -> Option<usize> {
        for index in (0..self.open.len()).rev() {
            let tag = self.tag_at(index);
            if wanted.contains(&tag) {
                return Some(index);
            }
            if limits.contains(&tag) {
                return None;
            }
        }
        None
    }

    fn close_to(&mut self, index: usize) {
        for id in self.open.drain(index..) {
            self.formatting.retain(|f| f.node != id);
        }
    }

    fn close_paragraph(&mut self) {
        if let Some(index) = self.in_scope(&["p"], &SCOPE_LIMITS) {
            self.open.truncate(index);
        }
    }

    fn close_like(&mut self, wanted: &[&str], limits: &[&str]) {
        if let Some(index) = self.in_scope(wanted, limits) {
            self.open.truncate(index);
        }
    }

    fn reopen_formatting(&mut self) {
        let wall = self.wall();
        let missing: Vec<NodeId> = self
            .formatting
            .iter()
            .filter(|f| f.wall == wall && !self.open.contains(&f.node))
            .map(|f| f.node)
            .collect();
        for old in missing {
            let Some(element) = self.document.element(old) else {
                continue;
            };
            let (tag, attributes) = (element.tag, element.attributes.clone());
            let new = self.push(tag, attributes, false);
            if let Some(slot) = self.formatting.iter_mut().find(|f| f.node == old) {
                slot.node = new;
            }
        }
    }

    fn prepare_table(&mut self, name: &str) {
        match name {
            "caption" | "colgroup" | "tbody" | "thead" | "tfoot" => self.close_like(
                &["tbody", "thead", "tfoot", "caption", "colgroup"],
                &["table", "html", "template"],
            ),
            "tr" => {
                self.close_like(&["tr", "caption", "colgroup"], &["table", "html", "template"]);
                if self.current_tag() == "table" {
                    self.push(Atom::new("tbody"), Vec::new(), false);
                }
            }
            "td" | "th" => {
                self.close_like(&["td", "th", "caption"], &["table", "html", "template"]);
                if self.current_tag() == "table" {
                    self.push(Atom::new("tbody"), Vec::new(), false);
                }
                if SECTIONS.contains(&self.current_tag()) {
                    self.push(Atom::new("tr"), Vec::new(), false);
                }
            }
            _ => {}
        }
    }

    fn merge_attributes(&mut self, id: Option<NodeId>, attributes: Vec<(Atom, Rc<str>)>) {
        if let Some(id) = id {
            self.document.merge_attributes(id, attributes);
        }
    }

    fn start(&mut self, name: Atom, attributes: Vec<(Atom, Rc<str>)>, closed: bool) {
        if self.is_foreign() {
            let leaves = matches!(
                name.as_str(),
                "div" | "p" | "span" | "table" | "ul" | "ol" | "li" | "img" | "br" | "body" | "h1" | "h2" | "h3"
            );
            if !leaves {
                self.push(name, attributes, true);
                if closed {
                    self.open.pop();
                }
                return;
            }
            while self.is_foreign() {
                self.open.pop();
            }
        }
        match name.as_str() {
            "html" => {
                self.need_html();
                let root = self.document.root_element();
                return self.merge_attributes(root, attributes);
            }
            "head" => {
                if self.head.is_none() && self.body.is_none() && !self.fragment {
                    self.need_html();
                    self.head = Some(self.push(name, attributes, false));
                }
                return;
            }
            "body" => {
                if self.body.is_some() {
                    let body = self.body;
                    return self.merge_attributes(body, attributes);
                }
                self.need_head();
                self.open.truncate(1);
                self.body = Some(self.push(name, attributes, false));
                return;
            }
            "frameset" | "frame" => return,
            _ => {}
        }
        let for_head = HEAD_ONLY.contains(&name.as_str()) || name == "noscript";
        match self.body.is_none() && for_head {
            true => self.need_head(),
            false if self.body.is_none() => {
                let within_head_child = self.in_head() && self.open.len() > 2 && self.current_tag() != "noscript";
                if !within_head_child {
                    self.need_body();
                }
            }
            false => {}
        }
        if CLOSES_PARAGRAPH.contains(&name.as_str()) {
            self.close_paragraph();
        }
        match name.as_str() {
            "li" => self.close_like(
                &["li"],
                &[
                    "ul", "ol", "menu", "table", "td", "th", "div", "html", "template", "button",
                ],
            ),
            "dt" | "dd" => {
                self.close_paragraph();
                self.close_like(&["dt", "dd"], &["dl", "table", "td", "th", "html", "template"]);
            }
            "option" | "optgroup" => self.close_like(&["option"], &["select", "html", "datalist"]),
            "button" => self.close_like(&["button"], &["html", "table", "td", "template"]),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if matches!(self.current_tag(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                    self.open.pop();
                }
            }
            "rt" | "rp" => self.close_like(&["rt", "rp"], &["ruby", "html"]),
            "a" => {
                if let Some(old) = self.active_format("a") {
                    self.close_format(old);
                }
            }
            _ => self.prepare_table(&name),
        }
        let is_block = CLOSES_PARAGRAPH.contains(&name.as_str());
        let table_part = TABLE_PARTS.contains(&self.current_tag());
        if !is_block && !for_head && !table_part && !matches!(name.as_str(), "td" | "th" | "tr" | "col") {
            self.reopen_formatting();
        }
        let foreign = matches!(name.as_str(), "svg" | "math");
        let id = self.push(name, attributes, foreign);
        if VOID.contains(&name.as_str()) || (foreign && closed) {
            if self.open.last() == Some(&id) {
                self.open.pop();
            }
            return;
        }
        if FORMATTING.contains(&name.as_str()) {
            let wall = self.wall();
            self.formatting.push(Format { node: id, wall });
        }
    }

    fn wall(&self) -> Option<NodeId> {
        let is_wall = |o: &NodeId| FORMATTING_WALLS.contains(&self.document.tag(*o));
        self.open.iter().copied().rfind(is_wall)
    }

    fn active_format(&self, name: &str) -> Option<NodeId> {
        let wall = self.wall();
        let known = self
            .formatting
            .iter()
            .rfind(|f| f.wall == wall && self.document.is(f.node, name));
        known.map(|f| f.node)
    }

    fn close_format(&mut self, format: NodeId) {
        self.formatting.retain(|f| f.node != format);
        let Some(index) = self.open.iter().position(|o| *o == format) else {
            return;
        };
        let has_blocks = self.open[index..]
            .iter()
            .any(|o| CLOSES_PARAGRAPH.contains(&self.document.tag(*o)) || self.document.is(*o, "td"));
        if has_blocks {
            self.open.remove(index);
        } else {
            self.open.truncate(index);
        }
    }

    fn end(&mut self, name: Atom) {
        match name.as_str() {
            "html" | "body" => return,
            "head" => {
                if self.body.is_none() {
                    self.open.truncate(1);
                }
                return;
            }
            "br" => return self.start(name, Vec::new(), false),
            "p" if self.in_scope(&["p"], &SCOPE_LIMITS).is_none() && !self.is_foreign() => {
                self.start(name, Vec::new(), false);
            }
            _ => {}
        }
        let wanted = [name.as_str()];
        if FORMATTING.contains(&name.as_str()) {
            let Some(format) = self.active_format(&name) else {
                return self.close_like(&wanted, &SCOPE_LIMITS);
            };
            self.close_format(format);
            return;
        }
        let limits: &[&str] = match name.as_str() {
            "table" | "template" => &["html"],
            "tr" | "td" | "th" | "tbody" | "thead" | "tfoot" | "caption" => &["table", "html", "template"],
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let headings = ["h1", "h2", "h3", "h4", "h5", "h6"];
                if let Some(index) = self.in_scope(&headings, &SCOPE_LIMITS) {
                    self.open.truncate(index);
                }
                return;
            }
            "button" | "object" | "marquee" => &["html", "table", "td", "th"],
            _ => &["html", "table", "td", "th", "caption", "template"],
        };
        if let Some(index) = self.in_scope(&wanted, limits) {
            let keep_root = usize::from(!self.fragment || index == 0);
            match matches!(name.as_str(), "td" | "th" | "table" | "caption") {
                true => self.close_to(index.max(keep_root)),
                false => self.open.truncate(index.max(keep_root)),
            }
        }
    }

    fn text(&mut self, text: &str) {
        let blank = text.bytes().all(|b| b.is_ascii_whitespace());
        let raw_parent = RAW.contains(&self.current_tag()) || self.current_tag() == "noscript";
        if self.body.is_none() && !raw_parent {
            if blank || self.open.len() > 2 {
                if let Some(parent) = self.current().filter(|_| self.open.len() > 1) {
                    self.document.append_text(parent, text);
                }
                return;
            }
            self.need_body();
        }
        if TABLE_PARTS.contains(&self.current_tag()) {
            if !blank {
                let node = self.document.create(Content::Text(text.into()));
                self.foster(node);
            }
            return;
        }
        if !raw_parent && !blank && !self.is_foreign() {
            self.reopen_formatting();
        }
        let after_open = self
            .current()
            .is_some_and(|c| self.document.node(c).first_child.is_none());
        let text = match matches!(self.current_tag(), "pre" | "textarea" | "listing") && after_open {
            true => text.strip_prefix("\r\n").or(text.strip_prefix('\n')).unwrap_or(text),
            false => text,
        };
        let parent = self.current().unwrap_or(ROOT);
        self.document.append_text(parent, text);
    }
}
