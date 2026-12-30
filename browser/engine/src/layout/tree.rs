use std::rc::Rc;

use super::frame::{Frame, FrameId, Kind, Marker, Replaced, Source};
use super::numbering::numbered;
use super::past::{Past, blank};
use crate::atom::{Atom, QuickMap, QuickSet};
use crate::controls;
use crate::css::{ContentPart, Display, ListStyle, Matcher, Pseudo, Style, TextTransform};
use crate::dom::{Content, Document, Element, NodeId};
use crate::motion::{Motions, Shown, Slot};
use crate::resources::{Resources, chosen_source};
use crate::svg::{Dresser, Looks};

const SPARE_FRAMES: usize = 64;
const MAX_DEPTH: usize = 500;
const MAX_SPAN: u32 = 1000;
const INFINITE_HEIGHT: f32 = 150.0;
const FRAME_WIDTH: f32 = 300.0;
const FRAME_HEIGHT: f32 = 150.0;

pub type Styles = QuickMap<NodeId, Rc<Style>>;

pub struct Tree {
    pub frames: Vec<Frame>,
    pub root: FrameId,
    pub looks: Looks,
    pub restless: Vec<NodeId>,
    pub rebuilt: QuickSet<NodeId>,
    pub old_frames: Vec<Frame>,
}

struct Builder<'a, 'm> {
    document: &'a Document,
    matcher: &'m mut Matcher<'a>,
    resources: &'a Resources,
    motions: &'m mut Motions,
    frames: Vec<Frame>,
    past: Option<Past>,
    blank: Frame,
    looks: Looks,
    restless: Vec<NodeId>,
    rebuilt: QuickSet<NodeId>,
    kept: QuickSet<NodeId>,
    counters: Vec<(Atom, i32, usize)>,
    quotes: usize,
    depth: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Caption,
    Group,
    Row,
    Cell,
    Column,
    Other,
}

const fn part_of(display: Display) -> Part {
    match display {
        Display::Caption => Part::Caption,
        Display::RowGroup | Display::HeaderGroup | Display::FooterGroup => Part::Group,
        Display::TableRow => Part::Row,
        Display::TableCell => Part::Cell,
        Display::Column | Display::ColumnGroup => Part::Column,
        _ => Part::Other,
    }
}

fn is_unseen(c: char) -> bool {
    matches!(c, '\u{fe0e}' | '\u{fe0f}' | '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

fn transformed(text: &str, transform: TextTransform) -> Rc<str> {
    if !text.is_ascii() && text.contains(is_unseen) {
        return transformed(&text.replace(is_unseen, ""), transform);
    }
    match transform {
        TextTransform::None => text.into(),
        TextTransform::Uppercase => text.to_uppercase().into(),
        TextTransform::Lowercase => text.to_lowercase().into(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut inside = false;
            for c in text.chars() {
                match inside {
                    true => out.push(c),
                    false => out.extend(c.to_uppercase()),
                }
                inside = c.is_alphanumeric() || (inside && matches!(c, '\'' | '’'));
            }
            out.into()
        }
    }
}

fn text_style_of(style: &Style) -> Style {
    let is_inline = style.display == Display::Inline;
    let source = if is_inline { style } else { &Style::initial() };
    Style {
        vertical_align: source.vertical_align,
        ..Style::inherit(style)
    }
}

fn is_restless(document: &Document, node: NodeId, element: &Element) -> bool {
    const TAGS: [&str; 16] = [
        "li", "ol", "ul", "menu", "input", "textarea", "select", "button", "details", "dialog", "video", "audio",
        "iframe", "canvas", "object", "embed",
    ];
    let is_choice = || element.tag == "img" && document.parent(node).is_some_and(|p| document.is(p, "picture"));
    TAGS.contains(&element.tag.as_str()) || is_choice()
}

pub fn build<'a>(
    document: &'a Document,
    matcher: &mut Matcher<'a>,
    resources: &'a Resources,
    motions: &mut Motions,
    mut past: Option<Past>,
) -> Tree {
    let style = Rc::new(Style {
        display: Display::Block,
        ..Style::initial()
    });
    let mut frames = Vec::with_capacity(past.as_ref().map_or(0, |p| p.frames.len()) + SPARE_FRAMES);
    frames.push(Frame::new(None, style.clone(), Kind::Block));
    let mut builder = Builder {
        document,
        matcher,
        resources,
        motions,
        frames,
        looks: past
            .as_mut()
            .map_or_else(Looks::default, |p| std::mem::take(&mut p.looks)),
        blank: blank(&style),
        past,
        restless: Vec::new(),
        rebuilt: QuickSet::default(),
        kept: QuickSet::default(),
        counters: Vec::new(),
        quotes: 0,
        depth: 0,
    };
    let root = FrameId(0);
    if let Some(element) = document.root_element() {
        let children = builder.element(element, &style);
        builder.adopt(root, children);
        builder.normalize(root);
    }
    if builder.past.is_some() {
        builder.forget_unseen();
    }
    if builder.past.is_none() {
        builder.frames.shrink_to_fit();
    }
    Tree {
        restless: builder.restless,
        rebuilt: builder.rebuilt,
        old_frames: builder.past.map_or_else(Vec::new, |p| p.frames),
        frames: builder.frames,
        root,
        looks: builder.looks,
    }
}

impl Builder<'_, '_> {
    fn add(&mut self, frame: Frame) -> FrameId {
        self.frames.push(frame);
        FrameId(self.frames.len() as u32 - 1)
    }

    fn frame(&self, id: FrameId) -> &Frame {
        &self.frames[id.0 as usize]
    }

    fn frame_mut(&mut self, id: FrameId) -> &mut Frame {
        &mut self.frames[id.0 as usize]
    }

    fn adopt(&mut self, parent: FrameId, children: Vec<FrameId>) {
        for child in &children {
            self.frame_mut(*child).parent = Some(parent);
        }
        self.frame_mut(parent).children = children;
    }

    fn anonymous(&mut self, parent: &Rc<Style>, display: Display, children: Vec<FrameId>) -> FrameId {
        let style = self.matcher.inside(parent, display);
        let id = self.add(Frame::new(None, style, Kind::Block));
        self.adopt(id, children);
        self.normalize(id);
        id
    }

    fn text_frame(&mut self, node: Option<NodeId>, text: &str, style: &Rc<Style>) -> FrameId {
        let mut text = transformed(text, style.text_transform);
        if let Some(joined) = self.matcher.fonts.ligated(style.face, &text) {
            text = joined.into();
        }
        self.add(Frame::new(node, style.clone(), Kind::Text(text)))
    }

    fn count(&mut self, node: NodeId, style: &Style) {
        if !style.counter_reset.is_empty() || !style.counter_increment.is_empty() {
            self.restless.push(node);
        }
        for (name, value) in style.counter_reset.iter() {
            self.counters.push((*name, *value, self.depth));
        }
        for (name, by) in style.counter_increment.iter() {
            match self.counters.iter_mut().rev().find(|(n, ..)| n == name) {
                Some((_, value, _)) => *value = value.saturating_add(*by),
                None => self.counters.push((*name, *by, self.depth)),
            }
        }
    }

    fn generated_text(&mut self, element: &Element, parts: &[ContentPart]) -> (String, Option<Rc<str>>) {
        let mut out = String::new();
        let mut image = None;
        for part in parts {
            match part {
                ContentPart::Text(text) => out.push_str(text),
                ContentPart::Attribute(name) => out.push_str(element.get(name).unwrap_or("")),
                ContentPart::Counter(name, style) => {
                    let value = self.counters.iter().rev().find(|(n, ..)| n == name).map_or(0, |c| c.1);
                    out.push_str(&numbered(*style, value));
                }
                ContentPart::Counters(name, between, style) => {
                    let all = self.counters.iter().filter(|(n, ..)| n == name);
                    let all: Vec<String> = all.map(|c| numbered(*style, c.1)).collect();
                    out.push_str(&all.join(between));
                }
                ContentPart::Image(url) => image = Some(url.clone()),
                ContentPart::Quote(true) => {
                    out.push(if self.quotes == 0 { '“' } else { '‘' });
                    self.quotes += 1;
                }
                ContentPart::Quote(false) => {
                    self.quotes = self.quotes.saturating_sub(1);
                    out.push(if self.quotes == 0 { '”' } else { '’' });
                }
            }
        }
        (out, image)
    }

    fn pseudo(&mut self, node: NodeId, style: &Rc<Style>, pseudo: Pseudo) -> Option<FrameId> {
        let own = self.matcher.pseudo(node, style, pseudo)?;
        let slot = match pseudo {
            Pseudo::After => Slot::After,
            _ => Slot::Before,
        };
        let own = self.motions.adjust(self.matcher, (node, slot), style, own).style;
        let content = own.content.clone()?;
        self.count(node, &own);
        if content.iter().any(|p| {
            !matches!(
                p,
                ContentPart::Text(_) | ContentPart::Attribute(_) | ContentPart::Image(_)
            )
        }) {
            self.restless.push(node);
        }
        let element = self.document.element(node)?;
        let (text, image) = self.generated_text(element, &content);
        let mut children = Vec::new();
        if let Some(url) = image {
            let replaced = self.image(&self.resources.resolve(&url));
            let mut inner = Style::inherit(&own);
            inner.display = Display::InlineBlock;
            children.push(self.add(Frame::new(None, Rc::new(inner), Kind::Replaced(replaced))));
        }
        if !text.is_empty() {
            let text_style = self.matcher.text_style(&own, text_style_of);
            children.push(self.text_frame(None, &text, &text_style));
        }
        let kind = if own.display == Display::Inline {
            Kind::Inline
        } else {
            Kind::Block
        };
        let mut frame = Frame::new(Some(node), own, kind);
        frame.anonymous = true;
        frame.slot = Some(slot);
        let id = self.add(frame);
        self.adopt(id, children);
        self.normalize(id);
        Some(id)
    }

    fn children(&mut self, node: NodeId, style: &Rc<Style>) -> Vec<FrameId> {
        let mut out = Vec::new();
        out.extend(self.pseudo(node, style, Pseudo::Before));
        let document = self.document;
        if let Some(element) = document.element(node) {
            self.matcher.enter(element);
        }
        let mut text_style = None;
        for child in document.flat_children(node) {
            match &document.node(child).content {
                Content::Element(_) => out.extend(self.element(child, style)),
                Content::Text(text) if !text.is_empty() => {
                    let own = text_style
                        .get_or_insert_with(|| self.matcher.text_style(style, text_style_of))
                        .clone();
                    out.push(self.text_frame(Some(child), text, &own));
                }
                _ => {}
            }
        }
        if let Some(element) = document.element(node) {
            self.matcher.leave(element);
        }
        out.extend(self.pseudo(node, style, Pseudo::After));
        out
    }

    fn image(&self, url: &Rc<str>) -> Replaced {
        let natural = self.resources.size(url);
        Replaced {
            source: Source::Image(url.clone()),
            width: natural.map(|n| n.0),
            height: natural.map(|n| n.1),
        }
    }

    fn replaced(&self, node: NodeId, element: &Element) -> Option<Replaced> {
        let blank = |width: f32, height: f32| Replaced {
            source: Source::Blank,
            width: Some(width),
            height: Some(height),
        };
        match element.tag.as_str() {
            "img" => {
                let url =
                    chosen_source(self.document, node, self.matcher.medium()).map(|s| self.resources.resolve(&s))?;
                let hidden = self.resources.has_failed(&url) && element.get("alt").is_some_and(|a| !a.is_empty());
                (!hidden).then(|| self.image(&url))
            }
            "input" if element.get("type").is_some_and(|t| t.eq_ignore_ascii_case("image")) => {
                Some(self.image(&self.resources.resolve(element.get("src")?)))
            }
            "svg" => {
                let (width, height) = crate::svg::natural_size(element);
                Some(Replaced {
                    source: Source::Svg(node),
                    width,
                    height,
                })
            }
            "video" => {
                let reel = self.resources.reels.by_node.get(&node);
                let size = reel.and_then(|r| r.size);
                Some(match element.get("poster") {
                    Some(poster) if reel.is_none_or(|r| !r.has_started) => self.image(&self.resources.resolve(poster)),
                    _ => Replaced {
                        source: Source::Film(node),
                        width: Some(size.map_or(FRAME_WIDTH, |s| s.0)),
                        height: Some(size.map_or(FRAME_HEIGHT, |s| s.1)),
                    },
                })
            }
            "audio" => Some(Replaced {
                source: Source::Film(node),
                width: Some(FRAME_WIDTH),
                height: Some(crate::reels::BAR_HEIGHT),
            }),
            "iframe" => Some(Replaced {
                source: Source::Window(node),
                ..blank(FRAME_WIDTH, INFINITE_HEIGHT)
            }),
            "canvas" => {
                let side = |name: &str, natural: f32| {
                    let given = element.get(name).and_then(|v| v.trim().parse::<u32>().ok());
                    Some(given.map_or(natural, |v| v as f32))
                };
                Some(Replaced {
                    source: Source::Surface(node),
                    width: side("width", FRAME_WIDTH),
                    height: side("height", FRAME_HEIGHT),
                })
            }
            "object" | "embed" => Some(blank(FRAME_WIDTH, INFINITE_HEIGHT)),
            _ => None,
        }
    }

    fn marker(&mut self, node: NodeId, element: &Element, style: &Style) -> Option<Marker> {
        if let Some(url) = &style.list_image {
            return Some(Marker::Image(self.resources.resolve(url)));
        }
        Some(match style.list_style {
            ListStyle::None => return None,
            ListStyle::Disc => Marker::Disc,
            ListStyle::Circle => Marker::Circle,
            ListStyle::Square => Marker::Square,
            ListStyle::DisclosureOpen => Marker::Disclosure { is_open: true },
            ListStyle::DisclosureClosed => Marker::Disclosure { is_open: false },
            kind => Marker::Text(numbered(kind, self.ordinal(node, element)) + "."),
        })
    }

    fn hides_marker(&mut self, node: NodeId, style: &Rc<Style>) -> bool {
        let own = self.matcher.pseudo(node, style, Pseudo::Marker);
        own.is_some_and(|m| {
            m.display == Display::None
                || m.content
                    .as_ref()
                    .is_some_and(|c| c.iter().all(|p| matches!(p, ContentPart::Text(t) if t.is_empty())))
        })
    }

    fn ordinal(&self, node: NodeId, element: &Element) -> i32 {
        if let Some(value) = element.get("value").and_then(|v| v.trim().parse().ok()) {
            return value;
        }
        let Some(parent) = self.document.parent(node) else {
            return 1;
        };
        let known = self.counters.iter().rev().find(|(n, ..)| *n == "list-item");
        let start = self
            .document
            .attribute(parent, "start")
            .and_then(|v| v.trim().parse().ok());
        if self.document.attribute(parent, "reversed").is_some() {
            return self.counted_down(node, parent, start);
        }
        match known {
            Some((_, value, _)) => *value,
            None => start.unwrap_or(1),
        }
    }

    fn counted_down(&self, node: NodeId, parent: NodeId, start: Option<i32>) -> i32 {
        let items = || {
            let children = self.document.child_elements(parent);
            children.filter(|c| self.document.is(*c, "li"))
        };
        let mut next = start.unwrap_or_else(|| i32::try_from(items().count()).unwrap_or(i32::MAX));
        for item in items() {
            let given = self
                .document
                .attribute(item, "value")
                .and_then(|v| v.trim().parse().ok());
            let here = given.unwrap_or(next);
            if item == node {
                return here;
            }
            next = here.saturating_sub(1);
        }
        next
    }

    fn summaries(&mut self, node: NodeId, heir: &Rc<Style>) -> Vec<FrameId> {
        let summary = self
            .document
            .child_elements(node)
            .find(|c| self.document.is(*c, "summary"));
        let Some((summary, details)) = summary.zip(self.document.element(node)) else {
            return Vec::new();
        };
        self.matcher.enter(details);
        let frames = self.element(summary, heir);
        self.matcher.leave(details);
        frames
    }

    fn element(&mut self, node: NodeId, parent: &Rc<Style>) -> Vec<FrameId> {
        let Some(element) = self.document.element(node) else {
            return Vec::new();
        };
        self.matcher.open(node);
        let result = match self.kept_branch(node, parent) {
            Some(kept) => vec![kept],
            None => self.opened(node, element, parent),
        };
        self.matcher.close();
        result
    }

    fn backdrop(&mut self, node: NodeId, style: &Rc<Style>) -> Option<FrameId> {
        let own = self.matcher.pseudo(node, style, Pseudo::Backdrop)?;
        let mut frame = Frame::new(Some(node), own, Kind::Block);
        frame.anonymous = true;
        frame.slot = None;
        Some(self.add(frame))
    }

    fn kept_branch(&mut self, node: NodeId, parent: &Rc<Style>) -> Option<FrameId> {
        let past = self.past.as_mut().filter(|p| p.is_calm(node))?;
        if !self.matcher.is_settled(node, parent) {
            return None;
        }
        let kept = past.move_into(node, &mut self.frames, &self.blank)?;
        self.kept.insert(node);
        Some(kept)
    }

    fn forget_unseen(&mut self) {
        let mut unseen = Vec::new();
        for node in &self.rebuilt {
            let children = self.document.flat_children(*node).into_iter();
            unseen.extend(children.filter(|c| !self.is_seen(*c)));
        }
        unseen.retain(|n| !self.document.flat_ancestors(*n).any(|a| self.document.is(a, "svg")));
        unseen.into_iter().for_each(|n| self.forget(n));
    }

    fn is_seen(&self, node: NodeId) -> bool {
        self.rebuilt.contains(&node) || self.kept.contains(&node)
    }

    fn forget(&mut self, top: NodeId) {
        let mut stack = vec![top];
        while let Some(node) = stack.pop() {
            if node == top || !self.is_seen(node) {
                self.looks.styles.remove(&node);
                self.looks.clones.remove(&node);
                stack.extend(self.document.flat_children(node));
            }
        }
    }

    fn opened(&mut self, node: NodeId, element: &Element, parent: &Rc<Style>) -> Vec<FrameId> {
        self.rebuilt.insert(node);
        let start = self.frames.len() as u32;
        let style = self.matcher.style(node, parent);
        if style.display == Display::None || self.depth > MAX_DEPTH {
            self.looks.styles.insert(node, style);
            return Vec::new();
        }
        let Shown { style, heir } = self.motions.adjust(self.matcher, (node, Slot::Own), parent, style);
        self.looks.styles.insert(node, style.clone());
        self.depth += 1;
        let is_container = self.matcher.enter_container(node, &style);
        let backdrop = element.is_modal().then(|| self.backdrop(node, &style)).flatten();
        let mut result = self.styled(node, element, style, &heir);
        match (backdrop, result.as_slice()) {
            (Some(backdrop), _) => result.insert(0, backdrop),
            (None, [only]) => {
                let end = self.frames.len() as u32 - 1;
                let frame = self.frame_mut(*only);
                if frame.node == Some(node) && !frame.anonymous {
                    frame.reach = Some((only.0 - start, end - only.0));
                }
            }
            _ => {}
        }
        if is_container {
            self.matcher.leave_container();
        }
        self.depth -= 1;
        let depth = self.depth;
        self.counters.retain(|(_, _, level)| *level <= depth + 1);
        result
    }

    fn styled(&mut self, node: NodeId, element: &Element, mut style: Rc<Style>, heir: &Rc<Style>) -> Vec<FrameId> {
        self.count(node, &style);
        if is_restless(self.document, node, element) {
            self.restless.push(node);
        }
        match element.tag.as_str() {
            "ol" | "ul" | "menu" => {
                let start = element
                    .get("start")
                    .and_then(|v| v.trim().parse::<i32>().ok())
                    .unwrap_or(1);
                self.counters.push((Atom::new("list-item"), start - 1, self.depth));
            }
            "li" => {
                let given = element.get("value").and_then(|v| v.trim().parse().ok());
                if let Some((_, value, _)) = self.counters.iter_mut().rev().find(|(n, ..)| *n == "list-item") {
                    *value = given.unwrap_or(value.saturating_add(1));
                }
            }
            "br" => return vec![self.add(Frame::new(Some(node), style, Kind::Break))],
            "wbr" => return vec![self.text_frame(Some(node), "\u{200b}", &style)],
            _ => {}
        }
        if style.display == Display::Contents {
            return self.children(node, heir);
        }
        if let Some(replaced) = self.replaced(node, element) {
            if matches!(replaced.source, Source::Svg(_)) {
                let inside: Vec<NodeId> = self.document.child_elements(node).collect();
                if self.past.is_some() {
                    inside.into_iter().for_each(|n| self.forget(n));
                }
                let mut dresser = Dresser {
                    document: self.document,
                    matcher: self.matcher,
                    adjust: self.motions,
                };
                dresser.dress(node, heir, &mut self.looks);
            }
            if matches!(style.display, Display::Inline) {
                style = self.matcher.turned(&style, Display::InlineBlock);
            }
            return vec![self.add(Frame::new(Some(node), style, Kind::Replaced(replaced)))];
        }
        let shown = controls::shown_text(self.document, node, element);
        if shown.is_some() && matches!(element.tag.as_str(), "input" | "textarea") {
            let display = match style.display {
                Display::Flex | Display::Grid => Display::Block,
                Display::InlineFlex | Display::InlineGrid => Display::InlineBlock,
                other => other,
            };
            if display != style.display {
                style = self.matcher.turned(&style, display);
            }
        }
        let children = match shown {
            Some(shown) => {
                let text_style = match shown.placeholder {
                    true => self.matcher.pseudo(node, &style, Pseudo::Placeholder),
                    false => None,
                };
                let text_style = text_style.unwrap_or_else(|| self.matcher.inside(&style, Display::Inline));
                let text = match shown.text.as_str() {
                    "" => "\u{200b}",
                    text => text,
                };
                vec![self.text_frame(None, text, &text_style)]
            }
            None if element.tag == "img" => {
                let alt = element.get("alt").unwrap_or("");
                match alt.is_empty() {
                    true => Vec::new(),
                    false => vec![self.text_frame(None, alt, &style)],
                }
            }
            None if element.tag == "details" && !element.has("open") => self.summaries(node, heir),
            None => self.children(node, heir),
        };
        let is_inline = style.display == Display::Inline;
        let kind = if is_inline { Kind::Inline } else { Kind::Block };
        let mut frame = Frame::new(Some(node), style.clone(), kind);
        if style.display == Display::ListItem && !self.hides_marker(node, &style) {
            frame.marker = self.marker(node, element, &style);
        }
        if style.display == Display::TableCell {
            let span = |name: &str| element.get(name).and_then(|v| v.trim().parse::<u32>().ok());
            let columns = span("colspan").unwrap_or(1).clamp(1, MAX_SPAN);
            let rows = match span("rowspan") {
                Some(0) => MAX_SPAN,
                rows => rows.unwrap_or(1).min(MAX_SPAN),
            };
            frame.span = (columns, rows);
        }
        if matches!(style.display, Display::Column | Display::ColumnGroup) {
            let span = element.get("span").and_then(|v| v.trim().parse::<u32>().ok());
            frame.span = (span.unwrap_or(1).clamp(1, MAX_SPAN), 1);
        }
        let id = self.add(frame);
        self.adopt(id, children);
        self.normalize(id);
        self.lower_inside_marker(id);
        if element.tag == "fieldset" {
            self.raise_legend(id);
        }
        vec![id]
    }

    fn lower_inside_marker(&mut self, id: FrameId) {
        let frame = self.frame(id);
        let Some(first) = frame.children.first().copied().filter(|_| frame.style.list_inside) else {
            return;
        };
        let child = self.frame(first);
        if child.node.is_some() || !matches!(child.kind, Kind::Block) {
            return;
        }
        let marker = self.frame_mut(id).marker.take();
        self.frame_mut(first).marker = marker;
    }

    fn raise_legend(&mut self, id: FrameId) {
        let frame = self.frame(id);
        if frame.is_flex() || frame.is_grid() || frame.holds_inline {
            return;
        }
        let legend = frame.children.first().copied().filter(|c| {
            let child = self.frame(*c);
            !child.is_out() && child.node.is_some_and(|n| self.document.is(n, "legend"))
        });
        self.frame_mut(id).legend = legend;
    }

    fn part(&self, id: FrameId) -> Part {
        let frame = self.frame(id);
        match frame.is_out() || !frame.is_container() {
            true => Part::Other,
            false => part_of(frame.style.display),
        }
    }

    fn wrap_runs(
        &mut self,
        children: Vec<FrameId>,
        style: &Rc<Style>,
        display: Display,
        keep: impl Fn(Part) -> bool,
    ) -> Vec<FrameId> {
        let mut out = Vec::with_capacity(children.len());
        let mut run: Vec<FrameId> = Vec::new();
        for child in children {
            if keep(self.part(child)) {
                if !run.is_empty() {
                    out.push(self.anonymous(style, display, std::mem::take(&mut run)));
                }
                out.push(child);
            } else if !run.is_empty() || !self.frame(child).is_blank_text() {
                run.push(child);
            }
        }
        if !run.is_empty() {
            out.push(self.anonymous(style, display, run));
        }
        out
    }

    fn normalize(&mut self, id: FrameId) {
        let frame = self.frame_mut(id);
        let (style, display) = (frame.style.clone(), frame.style.display);
        let mut children = std::mem::take(&mut frame.children);
        if frame.is_replaced() {
            return;
        }
        let fixed = match display {
            Display::Table | Display::InlineTable => {
                Some(self.wrap_runs(children.clone(), &style, Display::TableRow, |p| {
                    matches!(p, Part::Caption | Part::Group | Part::Row | Part::Column)
                }))
            }
            Display::RowGroup | Display::HeaderGroup | Display::FooterGroup => {
                Some(self.wrap_runs(children.clone(), &style, Display::TableRow, |p| p == Part::Row))
            }
            Display::TableRow => {
                Some(self.wrap_runs(children.clone(), &style, Display::TableCell, |p| p == Part::Cell))
            }
            Display::ColumnGroup => Some(
                children
                    .iter()
                    .copied()
                    .filter(|c| self.part(*c) == Part::Column)
                    .collect(),
            ),
            _ => None,
        };
        if let Some(fixed) = fixed {
            return self.adopt(id, fixed);
        }
        if children.iter().any(|c| self.part(*c) != Part::Other) {
            let mut out = Vec::new();
            let mut run = Vec::new();
            for child in children {
                let in_table = self.part(child) != Part::Other;
                if in_table || (!run.is_empty() && self.frame(child).is_blank_text()) {
                    run.push(child);
                    continue;
                }
                if !run.is_empty() {
                    out.push(self.anonymous(&style, Display::Table, std::mem::take(&mut run)));
                }
                out.push(child);
            }
            if !run.is_empty() {
                out.push(self.anonymous(&style, Display::Table, run));
            }
            children = out;
        }
        if matches!(
            display,
            Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
        ) {
            let mut out = Vec::new();
            for child in children {
                let frame = self.frame(child);
                if frame.is_only_spaces() {
                    continue;
                }
                match frame.kind {
                    Kind::Text(_) | Kind::Break | Kind::Inline => {
                        out.push(self.anonymous(&style, Display::Block, vec![child]));
                    }
                    _ => out.push(child),
                }
            }
            return self.adopt(id, out);
        }
        let is_block = |f: &Frame| !f.is_out() && !f.is_inline_level();
        let has_block = children.iter().any(|c| is_block(self.frame(*c)));
        if !has_block {
            let shown = |f: &Frame| !f.is_out() && !f.is_blank_text();
            let any = children.iter().any(|c| shown(self.frame(*c)));
            let frame = self.frame_mut(id);
            frame.holds_inline = any;
            if !any && frame.is_container() {
                children.retain(|c| self.frame(*c).is_out());
            }
            return self.adopt(id, children);
        }
        if matches!(self.frame(id).kind, Kind::Inline) {
            let block = self.matcher.turned(&style, Display::Block);
            let frame = self.frame_mut(id);
            frame.kind = Kind::Block;
            frame.style = block;
        }
        let mut out = Vec::new();
        let mut run: Vec<FrameId> = Vec::new();
        for child in children {
            if is_block(self.frame(child)) {
                self.flush(&mut run, &mut out, &style);
                out.push(child);
            } else {
                run.push(child);
            }
        }
        self.flush(&mut run, &mut out, &style);
        self.adopt(id, out);
    }

    fn flush(&mut self, run: &mut Vec<FrameId>, out: &mut Vec<FrameId>, style: &Rc<Style>) {
        let shown = |f: &Frame| !f.is_out() && !f.is_blank_text();
        let first = run.iter().position(|c| shown(self.frame(*c)));
        let run = std::mem::take(run);
        let Some(first) = first else {
            out.extend(run.into_iter().filter(|c| self.frame(*c).is_out()));
            return;
        };
        let (before, inline) = run.split_at(first);
        out.extend(before.iter().copied().filter(|c| self.frame(*c).is_out()));
        out.push(self.anonymous(style, Display::Block, inline.to_vec()));
    }
}
