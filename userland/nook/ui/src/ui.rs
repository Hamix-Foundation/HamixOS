use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use hxdraw::{Color, Damage, ImageMut, Rect};
use hxkeymap::Key;
use hxproto::window::{Event, SCROLL_MOVED, SCROLL_RELEASED};

use crate::colors::{Picker, Tint};
use crate::controls::{Choices, Span};
use crate::cursor::Cursor;
use crate::dnd::Held;
use crate::edit::{Caret, Modifiers};
use crate::fonts::{Face, Fonts, Text};
use crate::history::History;
use crate::icons::Icon;
use crate::list::Rows;
use crate::motion::Motion;
use crate::nodes::{Arena, PerNode};
use crate::paint::reach;
use crate::roller::Roller;
use crate::style::{Edges, Fill, Style};
use crate::svg::Layer;
use crate::theme::{Element, State, Theme};

pub use crate::nodes::{NodeId, ROOT};

const WHEEL_STEP: i32 = 40;
const PERMILLE: u32 = 1000;
const SLIDER_KEY_STEPS: u32 = 20;
pub(crate) const ICON_GAP: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Column,
    Row,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Plain,
    Button,
    Item,
    Scroll,
    Editor,
    Toggle,
    Radio,
    Slider,
    Dropdown,
    Spin,
    Field,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    Clicked(NodeId),
    Selected(NodeId),
    Changed(NodeId),
    Command(char),
    Key(Key),
    Wheel(Wheel),
    Scroll(ScrollStep),
    Secondary(Option<NodeId>, i32, i32),
    Toggled(NodeId, bool),
    Activated(NodeId),
    Menu(u32),
    Dialog(u32, usize),
    Resized(u32, u32),
    Picked(NodeId, usize),
    Opened(NodeId, usize),
    Dropped(NodeId, NodeId),
    Carried(NodeId),
    Received(Option<NodeId>),
    Delivered,
    Escaped,
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level {
    pub value: u32,
    pub max: u32,
}

impl Level {
    pub fn permille(self) -> u32 {
        match self.max {
            0 => 0,
            max => (self.value.min(max) as u64 * PERMILLE as u64 / max as u64) as u32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Spacer,
    Fill,
    Thumb,
    Less,
    More,
}

#[derive(Clone, Debug, Default)]
pub struct Spec {
    pub(crate) tag: &'static str,
    pub(crate) id: Option<&'static str>,
    pub(crate) classes: Vec<&'static str>,
    pub(crate) text: String,
    pub(crate) icon: Option<Icon>,
    pub(crate) direction: Direction,
    pub(crate) grow: u32,
    pub(crate) role: Role,
    pub(crate) wrap: bool,
    pub(crate) shrinks: bool,
    pub(crate) disabled: bool,
    pub(crate) checked: bool,
    pub(crate) hidden: bool,
    pub(crate) cursor: Option<Cursor>,
    pub(crate) tooltip: Option<String>,
    pub(crate) placeholder: Option<String>,
    pub(crate) fraction: Option<u32>,
    pub(crate) single_line: bool,
    pub(crate) masked: bool,
    pub(crate) level: Level,
    pub(crate) part: Option<Part>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) cell: Option<u32>,
    pub(crate) draggable: bool,
    pub(crate) accepts_drops: bool,
    pub(crate) tint: Option<Tint>,
    pub(crate) ground: Option<Color>,
}

impl Spec {
    pub fn new(tag: &'static str) -> Self {
        Self { tag, ..Self::default() }
    }

    pub fn button(text: &str) -> Self {
        Self::new("button").text(text).role(Role::Button)
    }

    pub fn label(text: &str) -> Self {
        Self::new("label").text(text)
    }

    pub fn item(text: &str) -> Self {
        Self::new("item").text(text).role(Role::Item)
    }

    pub fn editor(text: &str) -> Self {
        Self::new("textview").text(text).role(Role::Editor)
    }

    pub fn image(icon: &Icon) -> Self {
        Self::new("image").icon(icon)
    }

    pub fn class(mut self, class: &'static str) -> Self {
        self.classes.push(class);
        self
    }

    pub(crate) fn part(mut self, part: Part) -> Self {
        self.part = Some(part);
        self
    }

    pub fn id(mut self, id: &'static str) -> Self {
        self.id = Some(id);
        self
    }

    pub fn text(mut self, text: &str) -> Self {
        self.text = String::from(text);
        self
    }

    pub fn icon(mut self, icon: &Icon) -> Self {
        self.icon = Some(icon.clone());
        self
    }

    pub fn row(mut self) -> Self {
        self.direction = Direction::Row;
        self
    }

    pub fn grow(mut self, grow: u32) -> Self {
        self.grow = grow;
        self
    }

    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn scroll(self) -> Self {
        self.role(Role::Scroll)
    }

    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn shrink(mut self) -> Self {
        self.shrinks = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn entry(text: &str) -> Self {
        Self::new("entry").text(text).role(Role::Editor).single_line()
    }

    pub fn separator() -> Self {
        Self::new("separator")
    }

    pub fn cursor(mut self, cursor: Cursor) -> Self {
        self.cursor = Some(cursor);
        self
    }

    pub fn tooltip(mut self, tooltip: &str) -> Self {
        self.tooltip = Some(String::from(tooltip));
        self
    }

    pub fn placeholder(mut self, placeholder: &str) -> Self {
        self.placeholder = Some(String::from(placeholder));
        self
    }

    pub fn fraction(mut self, permille: u32) -> Self {
        self.fraction = Some(permille.min(PERMILLE));
        self
    }

    pub fn width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: u32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn grid(mut self, narrowest_cell: u32) -> Self {
        self.cell = Some(narrowest_cell.max(1));
        self
    }

    pub fn draggable(mut self) -> Self {
        self.draggable = true;
        self
    }

    pub fn drop_target(mut self) -> Self {
        self.accepts_drops = true;
        self
    }

    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }

    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    pub(crate) fn tint(mut self, tint: Tint) -> Self {
        self.tint = Some(tint);
        self
    }

    pub fn level(mut self, value: u32, max: u32) -> Self {
        self.level = Level {
            value: value.min(max),
            max,
        };
        self
    }
}

#[derive(Default)]
pub(crate) struct Node {
    pub(crate) spec: Spec,
    pub(crate) parent: Option<NodeId>,
    pub(crate) children: Vec<NodeId>,
    pub(crate) frame: Rect,
    pub(crate) scroll: u32,
    pub(crate) stretch: i32,
    pub(crate) extent: u32,
    pub(crate) caret: Caret,
    pub(crate) history: History,
    pub(crate) rows: Option<Box<Rows>>,
    pub(crate) choices: Option<Box<Choices>>,
    pub(crate) span: Span,
    pub(crate) picker: Option<Box<Picker>>,
}

impl Node {
    fn is_sideways(&self) -> bool {
        self.spec.role == Role::Scroll && self.spec.direction == Direction::Row
    }

    pub(crate) const fn offset(&self) -> i32 {
        (self.scroll as i32).saturating_add(self.stretch)
    }

    const fn is_scrollable(&self) -> bool {
        matches!(self.spec.role, Role::Scroll | Role::Editor)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wheel {
    pub lines: i32,
    pub percent: i32,
    pub glides: bool,
}

impl Wheel {
    pub const fn of(event: &Event) -> Self {
        Self {
            lines: event.value as i32,
            percent: event.wheel_percent(),
            glides: event.wheel_glides(),
        }
    }

    pub const fn pixels(self, step: i32) -> i32 {
        -self.lines.saturating_mul(step).saturating_mul(self.percent) / 100
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollStep {
    Touched,
    Moved(i32),
    Released { coasts: bool },
}

impl ScrollStep {
    pub const fn of(event: &Event) -> Self {
        match event.scroll_phase() {
            SCROLL_MOVED => Self::Moved(event.scroll().1),
            SCROLL_RELEASED => Self::Released { coasts: event.coasts() },
            _ => Self::Touched,
        }
    }
}

pub struct Ui {
    pub(crate) theme: Theme,
    pub(crate) fonts: Fonts,
    pub(crate) nodes: Arena<Node>,
    pub(crate) styles: PerNode<Style>,
    pub(crate) sliders: PerNode<Option<Style>>,
    pub(crate) selections: PerNode<Option<Style>>,
    pub(crate) icons: RefCell<BTreeMap<(String, u32), Vec<Layer>>>,
    hovered: Option<NodeId>,
    pub(crate) pressed: Option<NodeId>,
    pub(crate) held: Option<Held>,
    dragging: Option<NodeId>,
    pub(crate) focus: Option<NodeId>,
    focus_visible: bool,
    single_highlight: bool,
    led_by_keys: bool,
    pointer_at: Option<(i32, i32)>,
    backdrop: bool,
    pub(crate) motion: Motion,
    pub(crate) last_press: Option<(NodeId, usize, u64)>,
    roll: Option<(NodeId, Roller)>,
    last_pointer: (i32, i32),
    pub(crate) dirty: bool,
    whole: bool,
    touched: Vec<NodeId>,
    painted: PerNode<Option<Painted>>,
    painted_focus: Option<NodeId>,
    wraps: PerNode<bool>,
    resolved: PerNode<Option<Resolved>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Painted {
    frame: Rect,
    scroll: u32,
    stretch: i32,
    extent: u32,
    caret: Caret,
}

struct Resolved {
    state: State,
    classes: Vec<&'static str>,
    style: Style,
    slider: Option<Style>,
    selection: Option<Style>,
}

struct Looks {
    styles: PerNode<Style>,
    sliders: PerNode<Option<Style>>,
    selections: PerNode<Option<Style>>,
}

pub(crate) fn shrink(rect: Rect, edges: Edges) -> Rect {
    Rect::new(
        rect.x.saturating_add(edges.left as i32),
        rect.y.saturating_add(edges.top as i32),
        rect.width.saturating_sub(edges.horizontal()),
        rect.height.saturating_sub(edges.vertical()),
    )
}

pub(crate) fn frame_edges(style: &Style) -> Edges {
    let b = style.borders.widths();
    Edges {
        top: b.top + style.padding.top,
        right: b.right + style.padding.right,
        bottom: b.bottom + style.padding.bottom,
        left: b.left + style.padding.left,
    }
}

fn grid_columns(cell: u32, gap: u32, room: Option<u32>, count: usize) -> (usize, Option<u32>) {
    let Some(room) = room else {
        return (count.max(1), None);
    };
    let columns = ((room + gap) / (cell + gap)).max(1);
    let width = room.saturating_sub(gap * (columns - 1)) / columns;
    (columns as usize, Some(width))
}

fn node(spec: Spec, parent: Option<NodeId>) -> Node {
    Node {
        spec,
        parent,
        children: Vec::new(),
        frame: Rect::default(),
        scroll: 0,
        stretch: 0,
        extent: 0,
        caret: Caret::default(),
        history: History::default(),
        rows: None,
        choices: None,
        span: Span::default(),
        picker: None,
    }
}

impl Ui {
    pub fn new(theme: Theme, fonts: Fonts, root: Spec) -> Self {
        Self {
            theme,
            fonts,
            nodes: Arena::new(node(root, None)),
            styles: PerNode::default(),
            sliders: PerNode::default(),
            selections: PerNode::default(),
            icons: RefCell::new(BTreeMap::new()),
            hovered: None,
            pressed: None,
            held: None,
            dragging: None,
            focus: None,
            focus_visible: false,
            single_highlight: false,
            led_by_keys: false,
            pointer_at: None,
            backdrop: false,
            motion: Motion::default(),
            last_press: None,
            roll: None,
            last_pointer: (0, 0),
            dirty: true,
            whole: true,
            touched: Vec::new(),
            painted: PerNode::default(),
            painted_focus: None,
            wraps: PerNode::default(),
            resolved: PerNode::default(),
        }
    }

    pub fn add(&mut self, parent: NodeId, spec: Spec) -> NodeId {
        if !self.nodes.is_live(parent) {
            return NodeId::NONE;
        }
        let id = self.nodes.insert(node(spec, Some(parent)));
        self.nodes[parent].children.push(id);
        self.mark_dirty();
        id
    }

    pub const fn fonts(&self) -> &Fonts {
        &self.fonts
    }

    pub fn exists(&self, id: NodeId) -> bool {
        self.nodes.is_live(id)
    }

    pub fn node_count(&self) -> usize {
        self.nodes.live()
    }

    pub fn frame(&self, id: NodeId) -> Rect {
        self.nodes.get(id).map_or_else(Rect::default, |node| node.frame)
    }

    pub fn style(&self, id: NodeId) -> Option<&Style> {
        self.styles.get(id).filter(|_| self.nodes.is_live(id))
    }

    pub fn is_checked(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some_and(|node| node.spec.checked)
    }

    pub fn text(&self, id: NodeId) -> &str {
        self.nodes.get(id).map_or("", |node| &node.spec.text)
    }

    pub fn set_text(&mut self, id: NodeId, text: &str) {
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        node.spec.text = String::from(text);
        node.history = History::default();
        node.caret = node.caret.clamped(text);
        self.touch(id);
    }

    pub fn set_disabled(&mut self, id: NodeId, disabled: bool) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.spec.disabled = disabled;
            self.restate();
        }
    }

    pub fn set_checked(&mut self, id: NodeId, checked: bool) {
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        node.spec.checked = checked;
        let parts: Vec<NodeId> = self
            .order()
            .into_iter()
            .filter(|&p| p != id && self.contains(id, p))
            .collect();
        for part in parts {
            if self.nodes[part].spec.part == Some(Part::Spacer) {
                self.nodes[part].spec.hidden = !checked;
            }
        }
        self.restate();
    }

    pub fn set_class(&mut self, id: NodeId, class: &'static str, present: bool) {
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        let classes = &mut node.spec.classes;
        let has = classes.contains(&class);
        match (has, present) {
            (false, true) => classes.push(class),
            (true, false) => classes.retain(|&c| c != class),
            _ => return,
        }
        self.restate();
    }

    pub fn has_class(&self, id: NodeId, class: &str) -> bool {
        self.nodes
            .get(id)
            .is_some_and(|node| node.spec.classes.contains(&class))
    }

    pub fn set_hidden(&mut self, id: NodeId, hidden: bool) {
        if let Some(node) = self.nodes.get_mut(id).filter(|node| node.spec.hidden != hidden) {
            node.spec.hidden = hidden;
            self.restate();
        }
    }

    pub fn set_row(&mut self, id: NodeId, is_row: bool) {
        let direction = if is_row { Direction::Row } else { Direction::Column };
        if let Some(node) = self.nodes.get_mut(id).filter(|node| node.spec.direction != direction) {
            node.spec.direction = direction;
            self.restate();
        }
    }

    pub fn is_hidden(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some_and(|node| node.spec.hidden)
    }

    pub fn remove_children(&mut self, parent: NodeId) {
        if !self.nodes.is_live(parent) {
            return;
        }
        self.free_children(parent);
        self.nodes[parent].scroll = 0;
        self.stop_roll(parent);
        self.forget_lost();
        self.mark_dirty();
    }

    pub(crate) fn free_children(&mut self, parent: NodeId) {
        let mut below = core::mem::take(&mut self.nodes[parent].children);
        while let Some(id) = below.pop() {
            below.append(&mut self.nodes[id].children);
            self.stop_roll(id);
            self.motion.forget(id);
            if let Some(resolved) = self.resolved.get_mut(id) {
                *resolved = None;
            }
            if let Some(painted) = self.painted.get_mut(id) {
                *painted = None;
            }
            self.nodes.remove(id);
        }
    }

    pub(crate) fn forget_lost(&mut self) {
        let nodes = &self.nodes;
        for held in [
            &mut self.focus,
            &mut self.hovered,
            &mut self.pressed,
            &mut self.dragging,
        ] {
            if held.is_some_and(|n| !nodes.is_live(n)) {
                *held = None;
            }
        }
    }

    pub fn insert(&mut self, parent: NodeId, index: usize, spec: Spec) -> NodeId {
        let id = self.add(parent, spec);
        if id == NodeId::NONE {
            return id;
        }
        let children = &mut self.nodes[parent].children;
        children.pop();
        children.insert(index.min(children.len()), id);
        id
    }

    pub fn set_icon(&mut self, id: NodeId, icon: &Icon) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.spec.icon = Some(icon.clone());
            self.touch(id);
        }
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(id)?.parent
    }

    pub fn children(&self, parent: NodeId) -> &[NodeId] {
        self.nodes.get(parent).map_or(&[], |node| &node.children)
    }

    pub fn set_scroll(&mut self, id: NodeId, scroll: u32) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.scroll = scroll;
            self.stop_roll(id);
            self.restate();
        }
    }

    pub fn restate(&mut self) {
        self.dirty = true;
    }

    pub(crate) fn touch(&mut self, id: NodeId) {
        self.touched.push(id);
        self.dirty = true;
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.whole = true;
    }

    pub fn set_ground(&mut self, id: NodeId, ground: Option<Color>) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.spec.ground = ground;
            self.restate();
        }
    }

    pub fn theme_fill(&self, id: NodeId) -> Option<Fill> {
        Some(self.resolved.get(id)?.as_ref()?.style.fill)
    }

    pub fn set_mono(&mut self, face: Option<Face>) {
        self.fonts.set_mono(face);
        self.mark_dirty();
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.resolved.clear();
        self.icons.borrow_mut().clear();
        self.mark_dirty();
    }

    pub fn set_backdrop(&mut self, backdrop: bool) {
        if self.backdrop != backdrop {
            self.backdrop = backdrop;
            self.restate();
        }
    }

    pub fn focus(&mut self, id: NodeId) {
        if self.nodes.is_live(id) {
            self.focus = Some(id);
            self.restate();
        }
    }

    pub fn set_animated(&mut self, animated: bool) {
        self.motion.enabled = animated;
        self.motion.restart();
        self.mark_dirty();
    }

    pub fn set_lively(&mut self, lively: bool) {
        if self.motion.enabled != lively {
            self.set_animated(lively);
        }
    }

    pub const fn is_lively(&self) -> bool {
        self.motion.enabled
    }

    pub const fn set_time(&mut self, now: u64) {
        self.motion.now = now;
    }

    pub fn is_animating(&self) -> bool {
        self.motion.is_running() || self.roll.as_ref().is_some_and(|(_, roller)| roller.is_moving())
    }

    pub fn animate(&mut self, now: u64) -> Rect {
        self.set_time(now);
        let scrolled = self.shift_rolled();
        let covered = |ui: &Self, id: NodeId| reach(&ui.styles[id], ui.nodes[id].frame);
        let mut before = PerNode::filled(self.nodes.slots(), Rect::default());
        for id in self.nodes.ids().filter(|&id| self.styles.get(id).is_some()) {
            before[id] = covered(self, id);
        }
        let mut touched = self.motion.apply(&mut self.styles);
        for (id, frame) in self.motion.gliding(&self.styles) {
            self.nodes[id].frame = frame;
            if let Some(Some(painted)) = self.painted.get_mut(id) {
                painted.frame = frame;
            }
            touched.push(id);
        }
        touched
            .into_iter()
            .filter(|&id| self.nodes.is_live(id))
            .fold(scrolled, |all, id| all.union(&before[id]).union(&covered(self, id)))
    }

    pub fn repaint(&mut self, target: &mut ImageMut, area: Rect) {
        let clip = target.set_clip(area.intersect(&target.clip()));
        self.paint(target, ROOT);
        target.set_clip(clip);
    }

    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn contains(&self, ancestor: NodeId, mut node: NodeId) -> bool {
        while let Some(found) = self.nodes.get(node) {
            if node == ancestor {
                return true;
            }
            match found.parent {
                Some(p) => node = p,
                None => break,
            }
        }
        false
    }

    pub fn hovered(&self) -> Option<NodeId> {
        self.hovered
    }

    fn state(&self, id: NodeId) -> State {
        let spec = &self.nodes[id].spec;
        let focused = self.focus == Some(id);
        let over = self.hovered.is_some_and(|h| self.contains(id, h));
        State::empty()
            .with(State::HOVER, over && !self.led_by_keys)
            .with(State::ACTIVE, self.pressed == Some(id) && over)
            .with(State::FOCUS, focused)
            .with(State::FOCUS_VISIBLE, focused && self.focus_visible)
            .with(State::DISABLED, spec.disabled)
            .with(State::CHECKED, spec.checked || self.part_of_checked(id))
            .with(State::BACKDROP, self.backdrop)
    }

    fn part_of_checked(&self, id: NodeId) -> bool {
        let owner = self.nodes[id]
            .parent
            .and_then(|p| self.nearest(p, |n| matches!(n.spec.role, Role::Toggle | Role::Radio | Role::Slider)));
        self.nodes[id].spec.role == Role::Plain && owner.is_some_and(|o| self.nodes[o].spec.checked)
    }

    fn restyle(&mut self) -> Looks {
        let count = self.nodes.slots();
        let unseen = Style {
            hidden: true,
            ..Style::default()
        };
        let mut styles = PerNode::filled(count, unseen);
        let mut sliders = PerNode::filled(count, None);
        let mut selections = PerNode::filled(count, None);
        let mut states = PerNode::filled(count, State::empty());
        for id in self.nodes.ids() {
            states[id] = self.state(id);
        }
        let mut stack: Vec<(NodeId, usize, bool)> = alloc::vec![(ROOT, 0, true)];
        let mut path: Vec<Element> = Vec::new();
        let mut resolved = core::mem::take(&mut self.resolved);
        resolved.resize_with(count, || None);
        while let Some((id, depth, is_same_above)) = stack.pop() {
            path.truncate(depth);
            let spec = &self.nodes[id].spec;
            path.push(Element {
                tag: spec.tag,
                id: spec.id,
                classes: &spec.classes,
                state: states[id],
            });
            let known = resolved[id]
                .take()
                .filter(|known| is_same_above && known.state == states[id] && known.classes == spec.classes);
            let is_same = known.is_some();
            let look = known.unwrap_or_else(|| {
                let parent = self.nodes[id].parent.and_then(|p| resolved[p].as_ref());
                self.resolve(&mut path, parent.map(|p| &p.style), spec)
            });
            styles[id] = look.style.clone();
            styles[id].hidden |= spec.hidden;
            if let Some(ground) = spec.ground {
                styles[id].fill = Fill::Solid(ground);
            }
            sliders[id].clone_from(&look.slider);
            selections[id].clone_from(&look.selection);
            resolved[id] = Some(look);
            if !styles[id].hidden {
                stack.extend(self.nodes[id].children.iter().rev().map(|&c| (c, depth + 1, is_same)));
            }
        }
        self.resolved = resolved;
        self.motion.retarget(&self.styles, &styles, self.nodes.ids());
        let before = Looks {
            styles: core::mem::replace(&mut self.styles, styles),
            sliders: core::mem::replace(&mut self.sliders, sliders),
            selections: core::mem::replace(&mut self.selections, selections),
        };
        self.motion.apply(&mut self.styles);
        self.wraps = self.find_wrapping();
        before
    }

    fn resolve<'a>(&self, path: &mut Vec<Element<'a>>, parent: Option<&Style>, spec: &'a Spec) -> Resolved {
        let own = path.len();
        let state = path[own - 1].state;
        let style = self.theme.style(path, parent.unwrap_or(&Style::default()));
        let mut part = |tag: &'static str| {
            path.push(Element {
                tag,
                id: None,
                classes: &[],
                state: State::empty().with(State::BACKDROP, self.backdrop),
            });
            let part = self.theme.style(path, &style);
            path.truncate(own);
            part
        };
        let slider = matches!(spec.role, Role::Scroll | Role::Editor).then(|| part("slider"));
        let selection = (spec.role == Role::Editor).then(|| part("selection"));
        Resolved {
            state,
            classes: spec.classes.clone(),
            style,
            slider,
            selection,
        }
    }

    fn find_wrapping(&self) -> PerNode<bool> {
        let order = self.order();
        let mut wraps = PerNode::filled(self.nodes.slots(), false);
        for &id in order.iter().rev() {
            wraps[id] |= self.nodes[id].spec.wrap;
            if let Some(parent) = self.nodes[id].parent.filter(|_| wraps[id] && !self.styles[id].hidden) {
                wraps[parent] = true;
            }
        }
        wraps
    }

    fn painting(&self) -> PerNode<Option<Painted>> {
        let mut shown: PerNode<Option<Painted>> = PerNode::filled(self.nodes.slots(), None);
        for id in self.order() {
            let node = &self.nodes[id];
            let is_reached = match node.parent {
                Some(parent) => shown[parent].is_some(),
                None => id == ROOT,
            };
            shown[id] = (is_reached && !self.styles[id].hidden).then_some(Painted {
                frame: node.frame,
                scroll: node.scroll,
                stretch: node.stretch,
                extent: node.extent,
                caret: node.caret,
            });
        }
        shown
    }

    fn remember_painting(&mut self, painted: PerNode<Option<Painted>>) {
        self.painted = painted;
        self.painted_focus = self.focus;
        self.touched.clear();
        self.dirty = false;
        self.whole = false;
    }

    fn differences(&self, before: &Looks, now: &PerNode<Option<Painted>>) -> Damage {
        let mut damage = Damage::new();
        let refocused =
            |id: NodeId| self.painted_focus != self.focus && [self.painted_focus, self.focus].contains(&Some(id));
        for id in self.nodes.ids() {
            let now = &now[id];
            let was = self.painted.get(id).copied().flatten();
            let is_same = was == *now
                && before.styles.get(id) == self.styles.get(id)
                && before.sliders.get(id) == self.sliders.get(id)
                && before.selections.get(id) == self.selections.get(id)
                && !self.touched.contains(&id)
                && !refocused(id);
            if is_same {
                continue;
            }
            if let (Some(was), Some(style)) = (was, before.styles.get(id)) {
                damage.add(reach(style, was.frame));
            }
            if let Some(now) = now {
                damage.add(reach(&self.styles[id], now.frame));
            }
        }
        damage
    }

    pub fn update(&mut self, area: Rect) -> Option<Damage> {
        if self.whole {
            return None;
        }
        let before = self.arrange_all(area);
        let now = self.painting();
        let damage = self.differences(&before, &now);
        self.remember_painting(now);
        Some(damage)
    }

    fn content_size(&self, id: NodeId, width: Option<u32>) -> (u32, u32) {
        let node = &self.nodes[id];
        let style = &self.styles[id];
        let inner_width = width.map(|w| w.saturating_sub(frame_edges(style).horizontal()));
        if node.spec.role == Role::Editor {
            return (0, Text::of(&self.fonts, style, "").line_height());
        }
        if let Some(cell) = node.spec.cell {
            let visible = self.visible(id);
            let (columns, width) = grid_columns(cell, style.gap, inner_width, visible.len());
            let rows = self.grid_heights(&visible, columns, width);
            let gaps = style.gap * (rows.len() as u32).saturating_sub(1);
            let across = columns as u32 * width.unwrap_or(cell) + style.gap * (columns as u32 - 1);
            let down = match node.spec.role {
                Role::Scroll => 0,
                _ => rows.iter().sum::<u32>() + gaps,
            };
            return (if inner_width.is_some() { 0 } else { across }, down);
        }
        let icon = match &node.spec.icon {
            Some(_) => style.icon_size,
            None => 0,
        };
        let mut size = (icon, icon);
        if !node.spec.text.is_empty() {
            let text = Text::of(&self.fonts, style, &node.spec.text);
            let with_icon = match icon {
                0 => 0,
                i => i + ICON_GAP,
            };
            let (w, h) = match (node.spec.wrap, inner_width) {
                (true, Some(w)) => {
                    let lines = text.wrap(w.saturating_sub(with_icon));
                    let widest = lines.iter().map(|l| text.width_of(l)).max().unwrap_or(0);
                    (widest, text.wrapped_height(lines.len()))
                }
                (true, None) => (0, text.line_height()),
                (false, _) => (text.width_of(&text.content), text.line_height()),
            };
            size = (w + with_icon, h.max(icon));
        }
        let visible: Vec<NodeId> = node
            .children
            .iter()
            .copied()
            .filter(|&c| !self.styles[c].hidden)
            .collect();
        if visible.is_empty() {
            return size;
        }
        let gaps = style.gap * (visible.len() as u32 - 1);
        let child_width = match node.spec.direction {
            Direction::Column => inner_width,
            Direction::Row => None,
        };
        let widths = match (node.spec.direction, inner_width) {
            (Direction::Row, Some(room)) if self.wraps[id] => self.widths_in_row(&visible, room, style.gap),
            _ => alloc::vec![child_width; visible.len()],
        };
        let sizes = visible.iter().zip(widths).map(|(&c, width)| self.measure(c, width));
        let (main, cross) = match node.spec.direction {
            Direction::Column => sizes.fold((0u32, 0u32), |(h, w), (cw, ch)| (h + ch, w.max(cw))),
            Direction::Row => sizes.fold((0u32, 0u32), |(w, h), (cw, ch)| (w + cw, h.max(ch))),
        };
        let main = match node.spec.role {
            Role::Scroll => 0,
            _ => main + gaps,
        };
        match node.spec.direction {
            Direction::Column => (size.0.max(cross), size.1.max(main)),
            Direction::Row => (size.0.max(main), size.1.max(cross)),
        }
    }

    fn widths_in_row(&self, children: &[NodeId], room: u32, gap: u32) -> Vec<Option<u32>> {
        let mut sizes: Vec<(u32, u32)> = children.iter().map(|&c| self.measure(c, None)).collect();
        let gaps = gap * (children.len() as u32).saturating_sub(1);
        let used = |sizes: &[(u32, u32)]| sizes.iter().map(|size| size.0).sum::<u32>() + gaps;
        let excess = used(&sizes).saturating_sub(room);
        self.squeeze(children, &mut sizes, Direction::Row, excess);
        let extras = self.grown(children, room.saturating_sub(used(&sizes)));
        sizes
            .iter()
            .zip(extras)
            .map(|(size, extra)| Some(size.0 + extra))
            .collect()
    }

    fn grown(&self, children: &[NodeId], free: u32) -> Vec<u32> {
        let total: u32 = children.iter().map(|&c| self.nodes[c].spec.grow).sum();
        let last = children.iter().rposition(|&c| self.nodes[c].spec.grow > 0);
        let mut handed = 0;
        let share = |(i, &child): (usize, &NodeId)| {
            let extra = match self.nodes[child].spec.grow {
                0 => 0,
                _ if Some(i) == last => free - handed,
                grow => free * grow / total,
            };
            handed += extra;
            extra
        };
        children.iter().enumerate().map(share).collect()
    }

    pub(crate) fn measure(&self, id: NodeId, width: Option<u32>) -> (u32, u32) {
        let style = &self.styles[id];
        if style.hidden {
            return (0, 0);
        }
        let spec = &self.nodes[id].spec;
        if let (None, Some(height)) = (spec.width, spec.height) {
            return (0, height);
        }
        let own_width = width.map(|w| w.saturating_sub(style.margin.horizontal()));
        let fixed = spec.width.or(style.width);
        let own_width = fixed.or(own_width);
        let (cw, ch) = self.content_size(id, own_width);
        let edges = frame_edges(style);
        let w = fixed.unwrap_or((cw + edges.horizontal()).max(style.min_width));
        let h = style.height.unwrap_or((ch + edges.vertical()).max(style.min_height));
        (w + style.margin.horizontal(), h + style.margin.vertical())
    }

    fn visible(&self, id: NodeId) -> Vec<NodeId> {
        self.nodes[id]
            .children
            .iter()
            .copied()
            .filter(|&c| !self.styles[c].hidden)
            .collect()
    }

    fn grid_heights(&self, cells: &[NodeId], columns: usize, width: Option<u32>) -> Vec<u32> {
        let height = |row: &[NodeId]| row.iter().map(|&c| self.measure(c, width).1).max().unwrap_or(0);
        cells.chunks(columns).map(height).collect()
    }

    fn arrange_grid(&mut self, id: NodeId, inner: Rect, cell: u32, gap: u32) {
        let visible = self.visible(id);
        let (columns, width) = grid_columns(cell, gap, Some(inner.width), visible.len());
        let width = width.unwrap_or(cell);
        let heights = self.grid_heights(&visible, columns, Some(width));
        let used = heights.iter().sum::<u32>() + gap * (heights.len() as u32).saturating_sub(1);
        let scrolls = self.nodes[id].spec.role == Role::Scroll;
        if scrolls {
            self.nodes[id].extent = used;
            self.nodes[id].scroll = self.nodes[id].scroll.min(used.saturating_sub(inner.height));
        }
        let mut y = match scrolls {
            true => inner.y - self.nodes[id].offset(),
            false => inner.y,
        };
        for (row, height) in visible.chunks(columns).zip(heights) {
            for (column, &child) in row.iter().enumerate() {
                let x = inner.x + (column as u32 * (width + gap)) as i32;
                self.arrange(child, Rect::new(x, y, width, height));
            }
            y += (height + gap) as i32;
        }
    }

    fn squeeze(&self, children: &[NodeId], sizes: &mut [(u32, u32)], direction: Direction, excess: u32) {
        let shrinkable = |&(&child, _): &(&NodeId, &mut (u32, u32))| self.nodes[child].spec.shrinks;
        let main = |size: (u32, u32)| match direction {
            Direction::Column => size.1,
            Direction::Row => size.0,
        };
        let total: u32 = children
            .iter()
            .zip(sizes.iter_mut())
            .filter(shrinkable)
            .map(|(_, size)| main(*size))
            .sum();
        if excess == 0 || total == 0 {
            return;
        }
        for (_, size) in children.iter().zip(sizes.iter_mut()).filter(shrinkable) {
            let share = (u64::from(excess) * u64::from(main(*size))).div_ceil(u64::from(total)) as u32;
            match direction {
                Direction::Column => size.1 = size.1.saturating_sub(share),
                Direction::Row => size.0 = size.0.saturating_sub(share),
            }
        }
    }

    fn arrange(&mut self, id: NodeId, outer: Rect) {
        let style = self.styles[id].clone();
        let frame = shrink(outer, style.margin);
        self.nodes[id].frame = frame;
        let inner = shrink(frame, frame_edges(&style));
        let direction = self.nodes[id].spec.direction;
        let scrolls = self.nodes[id].spec.role == Role::Scroll;
        if self.nodes[id].spec.role == Role::Editor {
            self.fit_editor(id, inner);
        }
        if let Some(cell) = self.nodes[id].spec.cell {
            self.arrange_grid(id, inner, cell, style.gap);
            return;
        }
        let mut visible: Vec<NodeId> = self.nodes[id]
            .children
            .iter()
            .copied()
            .filter(|&c| !self.styles[c].hidden)
            .collect();
        if style.reversed {
            visible.reverse();
        }
        let child_width = match direction {
            Direction::Column => Some(inner.width),
            Direction::Row => None,
        };
        let fractions: Vec<Option<u32>> = visible.iter().map(|&c| self.nodes[c].spec.fraction).collect();
        let mut sizes: Vec<(u32, u32)> = visible
            .iter()
            .zip(&fractions)
            .map(|(&c, f)| match f {
                Some(_) => (0, 0),
                None => self.measure(c, child_width),
            })
            .collect();
        let main_of = |s: &(u32, u32)| match direction {
            Direction::Column => s.1,
            Direction::Row => s.0,
        };
        let inner_main = match direction {
            Direction::Column => inner.height,
            Direction::Row => inner.width,
        };
        let gaps = style.gap * (visible.len() as u32).saturating_sub(1);
        if !scrolls {
            let wanted = sizes.iter().map(main_of).sum::<u32>() + gaps;
            self.squeeze(&visible, &mut sizes, direction, wanted.saturating_sub(inner_main));
        }
        let used: u32 = sizes.iter().map(main_of).sum::<u32>() + gaps;
        let room = inner_main.saturating_sub(used);
        let shares: Vec<u32> = fractions
            .iter()
            .map(|f| f.map_or(0, |p| (u64::from(room) * u64::from(p) / u64::from(PERMILLE)) as u32))
            .collect();
        let shared: u32 = shares.iter().sum();
        let free = match scrolls {
            true => 0,
            false => room.saturating_sub(shared),
        };
        let extras = self.grown(&visible, free);
        if scrolls {
            self.nodes[id].extent = used;
            self.nodes[id].scroll = self.nodes[id].scroll.min(used.saturating_sub(inner_main));
        }
        let mut pen = match scrolls {
            true => -self.nodes[id].offset(),
            false => 0,
        };
        for (i, (&child, size)) in visible.iter().zip(&sizes).enumerate() {
            let main = main_of(size) + extras[i] + shares[i];
            let rect = match direction {
                Direction::Column => Rect::new(inner.x, inner.y + pen, inner.width, main),
                Direction::Row => Rect::new(inner.x + pen, inner.y, main, inner.height),
            };
            self.arrange(child, rect);
            pen += (main + style.gap) as i32;
        }
    }

    pub fn measure_root(&mut self, width: u32) -> (u32, u32) {
        self.restyle();
        self.mark_dirty();
        self.measure(ROOT, Some(width))
    }

    fn arrange_all(&mut self, area: Rect) -> Looks {
        let lists = self.lists();
        let was_over = self.hovered.is_some();
        for &list in &lists {
            self.fill_list(list, area.height);
        }
        let looks = self.restyle();
        self.roll_on();
        let before: Vec<(NodeId, Rect, Rect)> = self
            .nodes
            .ids()
            .filter(|&id| self.styles[id].transition.glides)
            .filter_map(|id| Some((id, self.nodes[id].frame, self.nodes[self.nodes[id].parent?].frame)))
            .collect();
        self.arrange(ROOT, area);
        for (id, frame, around) in before {
            let settled = self.nodes[id].frame;
            let stayed = self.nodes[id].parent.is_some_and(|p| self.nodes[p].frame == around);
            if stayed && !frame.is_empty() && frame != settled {
                self.motion.glide(id, frame, settled);
            }
        }
        for (id, frame) in self.motion.gliding(&self.styles) {
            self.nodes[id].frame = frame;
        }
        let mut refilled = false;
        for &list in &lists {
            self.measure_rows(list);
            refilled |= self.fill_list(list, area.height);
        }
        if refilled {
            self.restyle();
            self.arrange(ROOT, area);
        }
        if was_over && self.hovered.is_none() {
            self.hovered = self.hit(ROOT, self.last_pointer.0, self.last_pointer.1);
        }
        looks
    }

    pub fn render(&mut self, target: &mut ImageMut, area: Rect) {
        self.arrange_all(area);
        let clip = target.clip();
        self.paint(target, ROOT);
        target.set_clip(clip);
        let painted = self.painting();
        self.remember_painting(painted);
    }

    fn hit(&self, id: NodeId, x: i32, y: i32) -> Option<NodeId> {
        let node = self.nodes.get(id)?;
        let style = self.styles.get(id)?;
        if style.hidden || !node.frame.contains(x, y) {
            return None;
        }
        let inside = shrink(node.frame, style.borders.widths());
        if node.spec.role == Role::Scroll && !inside.contains(x, y) {
            return Some(id);
        }
        node.children.iter().rev().find_map(|&c| self.hit(c, x, y)).or(Some(id))
    }

    pub fn node_at(&self, x: i32, y: i32) -> Option<NodeId> {
        self.hit(ROOT, x, y)
    }

    pub(crate) fn nearest(&self, mut id: NodeId, want: impl Fn(&Node) -> bool) -> Option<NodeId> {
        loop {
            let node = self.nodes.get(id)?;
            if want(node) {
                return Some(id);
            }
            id = node.parent?;
        }
    }

    pub fn interactive(&self, id: NodeId) -> Option<NodeId> {
        self.nearest(id, |n| {
            let role = matches!(
                n.spec.role,
                Role::Button | Role::Item | Role::Toggle | Role::Radio | Role::Dropdown
            );
            role && !n.spec.disabled
        })
    }

    fn focusable(node: &Node) -> bool {
        matches!(
            node.spec.role,
            Role::Button
                | Role::Scroll
                | Role::Editor
                | Role::Toggle
                | Role::Radio
                | Role::Slider
                | Role::Dropdown
                | Role::Spin
                | Role::Field
        ) && !node.spec.disabled
            && node.spec.part.is_none()
    }

    pub fn set_single_highlight(&mut self) {
        self.single_highlight = true;
    }

    pub fn highlighted(&self) -> Option<NodeId> {
        match self.led_by_keys {
            true => self.focus.filter(|_| self.focus_visible),
            false => self.hovered.and_then(|n| self.interactive(n)),
        }
    }

    pub fn highlight(&mut self, id: NodeId) {
        if self.nodes.is_live(id) {
            self.focus = Some(id);
            self.lead_by_keys();
        }
    }

    pub fn clear_highlight(&mut self) {
        self.leave();
        self.dirty |= self.focus_visible;
        self.focus = None;
        self.focus_visible = false;
        self.led_by_keys = false;
        self.pointer_at = None;
    }

    fn lead_by_keys(&mut self) {
        self.focus_visible = true;
        self.led_by_keys = self.single_highlight;
        self.restate();
    }

    fn lead_by_pointer(&mut self, at: (i32, i32)) {
        if !self.single_highlight || self.pointer_at.replace(at) == Some(at) {
            return;
        }
        self.dirty |= self.focus_visible;
        self.focus_visible = false;
        self.led_by_keys = false;
        self.focus = self.hovered.and_then(|n| self.interactive(n));
    }

    fn hover(&mut self, x: i32, y: i32) {
        let hovered = self.hit(ROOT, x, y);
        let target = |h: Option<NodeId>| h.and_then(|n| self.interactive(n));
        if target(hovered) != target(self.hovered) {
            self.restate();
        }
        self.hovered = hovered;
        self.last_pointer = (x, y);
        self.lead_by_pointer((x, y));
    }

    pub fn pointer(&mut self, x: i32, y: i32) -> Option<Response> {
        let response = self.drag_to(x, y)?;
        Some(self.follow_color(response))
    }

    fn drag_to(&mut self, x: i32, y: i32) -> Option<Response> {
        self.hover(x, y);
        if self.carry(x, y) {
            return None;
        }
        let dragged = self.dragging?;
        match self.nodes[dragged].spec.role {
            Role::Editor => {
                self.place_caret(dragged, x, y, true);
                None
            }
            Role::Slider => self.slide_to(dragged, x),
            Role::Field => self.place_tone(dragged, x, y),
            _ => None,
        }
    }

    pub fn cursor_at(&self, x: i32, y: i32) -> Cursor {
        if self.is_carrying() {
            return Cursor::Move;
        }
        let Some(hit) = self.hit(ROOT, x, y) else {
            return Cursor::Default;
        };
        if let Some(chosen) = self.nearest(hit, |n| n.spec.cursor.is_some()) {
            return self.nodes[chosen].spec.cursor.unwrap_or_default();
        }
        if let Some(css) = self.styles.get(hit).and_then(|s| s.cursor) {
            return css;
        }
        let node = &self.nodes[hit];
        match (node.spec.role, node.spec.disabled) {
            (_, true) => Cursor::Default,
            (Role::Editor, false) => Cursor::Text,
            _ => Cursor::Default,
        }
    }

    pub fn tooltip_at(&self, x: i32, y: i32) -> Option<(NodeId, &str)> {
        let hit = self.hit(ROOT, x, y)?;
        let owner = self.nearest(hit, |n| n.spec.tooltip.is_some())?;
        Some((owner, self.nodes[owner].spec.tooltip.as_deref()?))
    }

    pub fn set_cursor(&mut self, id: NodeId, cursor: Option<Cursor>) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.spec.cursor = cursor;
        }
    }

    pub fn set_tooltip(&mut self, id: NodeId, tooltip: Option<&str>) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.spec.tooltip = tooltip.map(String::from);
        }
    }

    pub const fn focused(&self) -> Option<NodeId> {
        self.focus
    }

    pub fn is_editor(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some_and(|node| node.spec.role == Role::Editor)
    }

    pub fn level(&self, id: NodeId) -> u32 {
        self.nodes.get(id).map_or(0, |node| node.spec.level.value)
    }

    pub fn set_level(&mut self, id: NodeId, value: u32) {
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        let level = &mut node.spec.level;
        level.value = value.min(level.max);
        let permille = level.permille();
        for child in self.nodes[id].children.clone() {
            if self.nodes[child].spec.part == Some(Part::Fill) {
                self.nodes[child].spec.fraction = Some(permille);
            }
        }
        self.restate();
    }

    fn slide_to(&mut self, id: NodeId, x: i32) -> Option<Response> {
        let style = self.styles.get(id)?;
        let inner = shrink(self.nodes[id].frame, frame_edges(style));
        let thumb = self.nodes[id]
            .children
            .iter()
            .find(|&&c| self.nodes[c].spec.part == Some(Part::Thumb))
            .map_or(0, |&c| self.nodes[c].frame.width);
        let span = i64::from(inner.width.saturating_sub(thumb).max(1));
        let offset = (i64::from(x) - i64::from(inner.x) - i64::from(thumb / 2)).clamp(0, span);
        let level = self.nodes[id].spec.level;
        let value = ((offset * i64::from(level.max) + span / 2) / span) as u32;
        self.step_level(id, value)
    }

    fn step_level(&mut self, id: NodeId, value: u32) -> Option<Response> {
        let level = self.nodes[id].spec.level;
        let value = value.min(level.max);
        if value == level.value {
            return None;
        }
        self.set_level(id, value);
        Some(Response::Changed(id))
    }

    fn toggle(&mut self, id: NodeId) -> Response {
        let checked = !self.nodes[id].spec.checked;
        self.set_checked(id, checked);
        Response::Toggled(id, checked)
    }

    fn choose_radio(&mut self, id: NodeId) -> Response {
        if let Some(parent) = self.nodes[id].parent {
            for sibling in self.nodes[parent].children.clone() {
                if self.nodes[sibling].spec.role == Role::Radio {
                    self.nodes[sibling].spec.checked = sibling == id;
                }
            }
        }
        self.restate();
        Response::Toggled(id, true)
    }

    pub fn leave(&mut self) {
        if self.hovered.take().and_then(|n| self.interactive(n)).is_some() {
            self.restate();
        }
    }

    pub fn press(&mut self, x: i32, y: i32) -> Option<Response> {
        self.press_with(x, y, false)
    }

    pub fn press_with(&mut self, x: i32, y: i32, extend: bool) -> Option<Response> {
        let response = self.press_at(x, y, extend)?;
        Some(self.follow_color(response))
    }

    fn press_at(&mut self, x: i32, y: i32, extend: bool) -> Option<Response> {
        self.hover(x, y);
        let under = self.hovered?;
        self.pressed = self.interactive(under);
        self.take_hold(under, (x, y));
        self.restate();
        let focus_target = self.nearest(under, |n| Self::focusable(n) || n.spec.role == Role::Item);
        let target = focus_target.and_then(|t| self.nearest(t, Self::focusable))?;
        self.focus = Some(target);
        self.focus_visible = false;
        match self.nodes[target].spec.role {
            Role::Editor => {
                self.place_caret(target, x, y, extend);
                match !extend && self.pressed_twice(target) {
                    true => self.select_word(target),
                    false => self.dragging = Some(target),
                }
                None
            }
            Role::Slider => {
                self.dragging = Some(target);
                self.slide_to(target, x)
            }
            Role::Field => {
                self.dragging = Some(target);
                self.place_tone(target, x, y)
            }
            _ => None,
        }
    }

    pub fn release(&mut self) -> Option<Response> {
        let response = self.let_go()?;
        Some(self.follow_color(response))
    }

    fn let_go(&mut self) -> Option<Response> {
        self.dragging = None;
        if let Some(dropped) = self.drop_held() {
            return dropped;
        }
        self.held = None;
        let pressed = self.pressed.take()?;
        self.restate();
        let inside = self.hovered.is_some_and(|h| self.contains(pressed, h));
        let node = self.nodes.get(pressed)?;
        match (inside, node.spec.role) {
            (true, Role::Button) if matches!(node.spec.part, Some(Part::Less | Part::More)) => {
                let (spin, more) = (node.parent?, node.spec.part == Some(Part::More));
                self.spin(spin, more)
            }
            (true, Role::Button | Role::Dropdown) => Some(Response::Clicked(pressed)),
            (true, Role::Item) => self.select(pressed),
            (true, Role::Toggle) => Some(self.toggle(pressed)),
            (true, Role::Radio) => Some(self.choose_radio(pressed)),
            _ => None,
        }
    }

    fn view_length(&self, id: NodeId) -> u32 {
        let edges = self.styles.get(id).map(frame_edges).unwrap_or_default();
        let view = shrink(self.nodes[id].frame, edges);
        match self.nodes[id].is_sideways() {
            true => view.width,
            false => view.height,
        }
    }

    fn scroll_range(&self, id: NodeId) -> u32 {
        self.nodes[id].extent.saturating_sub(self.view_length(id))
    }

    fn roller(&mut self) -> Option<&mut Roller> {
        let under = self.hovered?;
        let overflows = |id: &NodeId| self.nodes[*id].is_scrollable() && self.scroll_range(*id) > 0;
        let above = core::iter::successors(Some(under), |&id| self.nodes[id].parent);
        let target = { above }.find(overflows)?;
        if self.roll.as_ref().is_none_or(|&(id, _)| id != target) {
            self.stop_current_roll();
            let fresh = Roller::new(
                self.nodes[target].scroll,
                self.scroll_range(target),
                self.view_length(target),
            );
            self.roll = Some((target, fresh));
        }
        self.nodes[target].caret.follow = false;
        self.roll.as_mut().map(|(_, roller)| roller)
    }

    fn stop_current_roll(&mut self) {
        if let Some((id, _)) = self.roll.take() {
            self.nodes[id].stretch = 0;
            self.restate();
        }
    }

    pub(crate) fn stop_roll(&mut self, id: NodeId) {
        if self.roll.as_ref().is_some_and(|&(rolling, _)| rolling == id) {
            self.stop_current_roll();
        }
    }

    pub fn wheel(&mut self, delta: i32) {
        self.wheel_by(-delta.saturating_mul(WHEEL_STEP), true);
    }

    pub fn wheel_by(&mut self, pixels: i32, glides: bool) {
        let (now, is_smooth) = (self.motion.now, glides && self.motion.enabled);
        if let Some(roller) = self.roller() {
            match is_smooth {
                true => roller.glide(pixels, now),
                false => roller.jump(pixels),
            }
        }
    }

    pub fn scroll(&mut self, step: ScrollStep) {
        let (now, is_lively) = (self.motion.now, self.motion.enabled);
        let held = self.roll.as_ref().is_some_and(|(_, roller)| roller.is_held());
        let roller = match held {
            true => self.roll.as_mut().map(|(_, roller)| roller),
            false => self.roller(),
        };
        let Some(roller) = roller else {
            return;
        };
        match step {
            ScrollStep::Touched => roller.touch(now),
            ScrollStep::Moved(moved) => roller.drag(moved, now),
            ScrollStep::Released { coasts } => roller.let_go(coasts && is_lively, now),
        }
        if !is_lively && roller.stretch() != 0 {
            roller.settle();
        }
    }

    fn roll_on(&mut self) -> Option<(NodeId, i32)> {
        let now = self.motion.now;
        let id = self.roll.as_ref().map(|&(id, _)| id)?;
        let (range, view) = (self.scroll_range(id), self.view_length(id));
        let (_, roller) = self.roll.as_mut()?;
        roller.fit(range, view);
        roller.advance(now);
        let (scroll, stretch) = (roller.place(), roller.stretch());
        let is_over = !roller.is_moving() && !roller.is_held();
        let node = &mut self.nodes[id];
        let before = node.offset();
        (node.scroll, node.stretch) = (scroll, stretch);
        let moved = before - node.offset();
        if is_over {
            self.roll = None;
        }
        Some((id, moved))
    }

    fn shift_rolled(&mut self) -> Rect {
        let Some((id, moved)) = self.roll_on().filter(|&(_, moved)| moved != 0) else {
            return Rect::default();
        };
        if self.nodes[id].spec.role == Role::Scroll {
            let (across, down) = match self.nodes[id].is_sideways() {
                true => (moved, 0),
                false => (0, moved),
            };
            let mut below = self.nodes[id].children.clone();
            while let Some(child) = below.pop() {
                self.nodes[child].frame = self.nodes[child].frame.offset(across, down);
                below.extend(&self.nodes[child].children);
            }
        }
        self.painted = self.painting();
        self.dirty |= self.needs_rows(id);
        if self.roll.is_none() && self.hovered.is_some() {
            let (x, y) = self.last_pointer;
            self.hover(x, y);
        }
        self.nodes[id].frame
    }

    pub fn select(&mut self, item: NodeId) -> Option<Response> {
        let parent = self.nodes.get(item)?.parent?;
        if self.is_virtual(parent) {
            return self.pick(parent, item);
        }
        for sibling in self.nodes[parent].children.clone() {
            self.nodes[sibling].spec.checked = sibling == item;
        }
        self.reveal(item);
        self.restate();
        Some(Response::Selected(item))
    }

    pub fn reveal(&mut self, item: NodeId) {
        let Some(list) = self.nodes[item]
            .parent
            .and_then(|p| self.nearest(p, |n| n.spec.role == Role::Scroll))
            .filter(|_| self.nodes.is_live(item))
        else {
            return;
        };
        let Some(style) = self.styles.get(list) else {
            return;
        };
        let inner = shrink(self.nodes[list].frame, frame_edges(style));
        let frame = self.nodes[item].frame;
        let scroll = self.nodes[list].scroll as i64;
        let (start, length, view) = match self.nodes[list].is_sideways() {
            true => (frame.x - inner.x, frame.width, inner.width),
            false => (frame.y - inner.y, frame.height, inner.height),
        };
        let top = i64::from(start) + scroll;
        let bottom = top + i64::from(length);
        let next = match (top < scroll, bottom > scroll + i64::from(view)) {
            (true, _) => top,
            (false, true) => bottom - i64::from(view),
            _ => scroll,
        };
        if next != scroll {
            self.nodes[list].scroll = next.max(0) as u32;
            self.stop_roll(list);
            self.restate();
        }
    }

    pub(crate) fn order(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = alloc::vec![ROOT];
        while let Some(id) = stack.pop() {
            out.push(id);
            stack.extend(self.nodes[id].children.iter().rev());
        }
        out
    }

    fn cycle_focus(&mut self, backwards: bool) {
        let mut ring: Vec<NodeId> = self
            .order()
            .into_iter()
            .filter(|&id| Self::focusable(&self.nodes[id]) && !self.styles.get(id).is_some_and(|s| s.hidden))
            .collect();
        if backwards {
            ring.reverse();
        }
        let next = match self.focus.and_then(|f| ring.iter().position(|&id| id == f)) {
            Some(i) => ring.get(i + 1).or(ring.first()),
            None => ring.first(),
        };
        self.focus = next.copied();
        self.lead_by_keys();
    }

    fn step_selection(&mut self, list: NodeId, forward: Option<bool>) -> Option<Response> {
        let items: Vec<NodeId> = self
            .order()
            .into_iter()
            .filter(|&id| {
                id != list
                    && self.contains(list, id)
                    && self.nodes[id].spec.role == Role::Item
                    && !self.nodes[id].spec.disabled
            })
            .collect();
        let current = items.iter().position(|&id| self.nodes[id].spec.checked);
        let index = match (forward, current) {
            (None, _) => 0,
            (Some(true), Some(i)) => (i + 1).min(items.len().checked_sub(1)?),
            (Some(false), Some(i)) => i.saturating_sub(1),
            (Some(_), None) => 0,
        };
        let target = *items.get(index)?;
        self.select(target)
    }

    pub fn key(&mut self, key: Key, shift: bool) -> Option<Response> {
        self.key_with(key, Modifiers { shift, ctrl: false })
    }

    pub fn key_with(&mut self, key: Key, modifiers: Modifiers) -> Option<Response> {
        let response = self.answer_key(key, modifiers)?;
        Some(self.follow_color(response))
    }

    fn answer_key(&mut self, key: Key, modifiers: Modifiers) -> Option<Response> {
        let shift = modifiers.shift;
        match key {
            Key::None => return None,
            Key::Ctrl(c) => return Some(Response::Command(c)),
            _ => {}
        }
        let focus = self.focus;
        let role = focus.map(|f| self.nodes[f].spec.role);
        if let (Some(f), Some(Role::Editor)) = (focus, role) {
            let single = self.nodes[f].spec.single_line;
            return match key {
                Key::Enter if single => Some(Response::Activated(f)),
                Key::Tab if single => {
                    self.cycle_focus(shift);
                    None
                }
                Key::Escape if single => Some(Response::Escaped),
                Key::Up | Key::Down | Key::PageUp | Key::PageDown if single => None,
                _ => self.edit(f, key, modifiers),
            };
        }
        if key == Key::Escape && self.cancel_drag() {
            return None;
        }
        if let Some(list) = focus.filter(|&f| self.is_list_key(f, key)) {
            return self.list_key(list, key);
        }
        match key {
            Key::Tab => {
                self.cycle_focus(shift);
                None
            }
            Key::Escape => Some(Response::Escaped),
            _ => {
                let Some((focus, role)) = focus.zip(role) else {
                    return Some(Response::Key(key));
                };
                match (key, role) {
                    (Key::Enter | Key::Char(' '), Role::Button | Role::Dropdown) => {
                        self.focus_visible = true;
                        Some(Response::Clicked(focus))
                    }
                    (Key::Left | Key::Up, Role::Dropdown) => self.step_choice(focus, false),
                    (Key::Right | Key::Down, Role::Dropdown) => self.step_choice(focus, true),
                    (Key::Left | Key::Down, Role::Spin) => self.spin(focus, false),
                    (Key::Right | Key::Up, Role::Spin) => self.spin(focus, true),
                    (Key::Enter | Key::Char(' '), Role::Toggle) => Some(self.toggle(focus)),
                    (Key::Enter | Key::Char(' '), Role::Radio) => Some(self.choose_radio(focus)),
                    (Key::Left | Key::Down, Role::Slider) => {
                        let level = self.nodes[focus].spec.level;
                        self.step_level(focus, level.value.saturating_sub((level.max / SLIDER_KEY_STEPS).max(1)))
                    }
                    (Key::Right | Key::Up, Role::Slider) => {
                        let level = self.nodes[focus].spec.level;
                        self.step_level(focus, level.value.saturating_add((level.max / SLIDER_KEY_STEPS).max(1)))
                    }
                    (_, Role::Field) => self.nudge_tone(focus, key),
                    (Key::Home, Role::Slider) => self.step_level(focus, 0),
                    (Key::End, Role::Slider) => self.step_level(focus, u32::MAX),
                    (Key::Up, Role::Scroll) => self.step_selection(focus, Some(false)),
                    (Key::Down, Role::Scroll) => self.step_selection(focus, Some(true)),
                    (Key::Home, Role::Scroll) => self.step_selection(focus, None),
                    _ => Some(Response::Key(key)),
                }
            }
        }
    }
}
