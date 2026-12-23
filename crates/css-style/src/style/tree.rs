//! The cascade: which declarations apply to an element, and in what order.

use super::apply::{self, substitute};
use super::*;
use crate::css::{Declaration, ElementLike, PseudoElement, Sheets, Stylesheet, Value};
use core_dom::dom::Node;
use std::sync::OnceLock;

/// A node, or a generated `::before`/`::after` box, and its computed style.
pub struct StyleTree<'a> {
    pub node: &'a Node,
    pub style: ComputedStyle,
    pub children: Vec<StyleTree<'a>>,
}

/// Elements of a document in document order, linked by index.
struct Flat<'a> {
    nodes: Vec<Links<'a>>,
    /// What is shown in each slot that has something: nodes, and their index
    /// if they are elements.
    assigned: HashMap<u32, Vec<(&'a Node, Option<u32>)>>,
}

struct Links<'a> {
    data: &'a ElementData,
    parent: Option<u32>,
    previous: Option<u32>,
    next: Option<u32>,
    first: Option<u32>,
    empty: bool,
    /// Host of the shadow tree that the element is directly in.
    host: Option<u32>,
    /// See [`ElementLike::scope`].
    scope: u32,
    /// First element of its own shadow tree.
    shadow: Option<u32>,
    /// The slot it is shown in.
    slot: Option<u32>,
}

/// Where a list of nodes is.
#[derive(Clone, Copy, Default)]
struct Around {
    parent: Option<u32>,
    host: Option<u32>,
    scope: u32,
}

#[derive(Clone, Copy)]
struct Element<'a> {
    flat: &'a Flat<'a>,
    index: u32,
}

impl PartialEq for Element<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl<'a> Flat<'a> {
    fn add(&mut self, children: &'a [Node], around: Around) {
        let parent = around.parent;
        let mut previous: Option<u32> = None;
        for data in children.iter().filter_map(Node::as_element) {
            let index = self.nodes.len() as u32;
            self.nodes.push(Links {
                data,
                parent,
                previous,
                next: None,
                first: None,
                empty: data.children.iter().all(|c| match c {
                    Node::Text(t) => t.text.is_empty(),
                    Node::Element(_) => false,
                    _ => true,
                }),
                host: around.host,
                scope: around.scope,
                shadow: None,
                slot: None,
            });
            match (previous, parent) {
                (Some(p), _) => self.nodes[p as usize].next = Some(index),
                (None, Some(p)) => self.nodes[p as usize].first = Some(index),
                _ => {}
            }
            previous = Some(index);
            let inside = Around {
                parent: Some(index),
                host: None,
                scope: around.scope,
            };
            self.add(&data.children, inside);
            if let Some(shadow) = &data.shadow {
                self.nodes[index as usize].shadow = Some(self.nodes.len() as u32);
                let inside = Around {
                    parent: None,
                    host: Some(index),
                    scope: data.uid,
                };
                self.add(shadow, inside);
                self.fill_slots(index);
            }
        }
    }

    /// Decide which children of a shadow host go in which slot.
    fn fill_slots(&mut self, host: u32) {
        let data = self.nodes[host as usize].data;
        let mut slots: Vec<(&str, u32)> = Vec::new();
        let from = self.nodes[host as usize].shadow.unwrap_or(0);
        for i in from..self.nodes.len() as u32 {
            let e = &self.nodes[i as usize];
            if e.scope == data.uid && e.data.tag == "slot" {
                let name = e.data.attrs.get("name").map_or("", String::as_str);
                if !slots.iter().any(|(n, _)| *n == name) {
                    slots.push((name, i));
                }
            }
        }
        let mut next = self.nodes[host as usize].first;
        for c in &data.children {
            let (name, index) = match c {
                Node::Element(e) => {
                    let i = next;
                    next = i.and_then(|i| self.nodes[i as usize].next);
                    (e.attrs.get("slot").map_or("", String::as_str), i)
                }
                Node::Text(_) => ("", None),
                _ => continue,
            };
            if let Some((_, slot)) = slots.iter().find(|(n, _)| *n == name) {
                self.assigned.entry(*slot).or_default().push((c, index));
                if let Some(i) = index {
                    self.nodes[i as usize].slot = Some(*slot);
                }
            }
        }
    }

    /// The nodes shown inside an element.
    fn shown(&self, index: u32) -> Vec<(&'a Node, Option<u32>)> {
        let links = &self.nodes[index as usize];
        if let Some(nodes) = self.assigned.get(&index) {
            return nodes.clone();
        }
        match &links.data.shadow {
            Some(shadow) => self.numbered(shadow, links.shadow),
            None => self.numbered(&links.data.children, links.first),
        }
    }

    /// Siblings with their indices, given that of the first element.
    fn numbered(&self, list: &'a [Node], first: Option<u32>) -> Vec<(&'a Node, Option<u32>)> {
        let mut next = first;
        list.iter()
            .map(|n| {
                let index = n.as_element().and(next);
                if let Some(i) = index {
                    next = self.nodes[i as usize].next;
                }
                (n, index)
            })
            .collect()
    }
}

impl<'a> Element<'a> {
    fn links(&self) -> &'a Links<'a> {
        &self.flat.nodes[self.index as usize]
    }

    fn at(&self, index: Option<u32>) -> Option<Self> {
        index.map(|index| Self { index, ..*self })
    }
}

impl ElementLike for Element<'_> {
    fn tag(&self) -> &str {
        &self.links().data.tag
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.links().data.attrs.get(name).map(String::as_str)
    }
    fn parent(&self) -> Option<Self> {
        self.at(self.links().parent)
    }
    fn previous(&self) -> Option<Self> {
        self.at(self.links().previous)
    }
    fn next(&self) -> Option<Self> {
        self.at(self.links().next)
    }
    fn first_child(&self) -> Option<Self> {
        self.at(self.links().first)
    }
    fn is_empty(&self) -> bool {
        self.links().empty
    }
    fn state(&self) -> u8 {
        self.links().data.state
    }
    fn host(&self) -> Option<Self> {
        self.at(self.links().host)
    }
    fn slot(&self) -> Option<Self> {
        self.at(self.links().slot)
    }
    fn scope(&self) -> u32 {
        self.links().scope
    }
    fn shadow(&self) -> Option<u32> {
        let data = self.links().data;
        data.shadow.is_some().then_some(data.uid)
    }
}

/// Build the style tree by walking the DOM and applying the cascade.
pub fn build_style_tree<'a>(root: &'a Node, sheets: &Sheets) -> StyleTree<'a> {
    crate::set_root_font_size(16.0);
    if let Node::Document(d) = root {
        // Pages without a doctype expect what browsers did before there were any.
        crate::set_quirks(!d.children.iter().any(|c| matches!(c, Node::Doctype(_))));
    }
    let mut flat = Flat {
        nodes: Vec::new(),
        assigned: HashMap::new(),
    };
    match root {
        Node::Document(d) => flat.add(&d.children, Around::default()),
        node => flat.add(std::slice::from_ref(node), Around::default()),
    }
    let index = root.as_element().map(|_| 0);
    build((root, index), &ComputedStyle::default(), &flat, sheets)
}

fn build<'a>(
    (node, index): (&'a Node, Option<u32>),
    parent: &ComputedStyle,
    flat: &Flat<'a>,
    sheet: &Sheets,
) -> StyleTree<'a> {
    let (style, children) = match (node, index) {
        (Node::Element(e), Some(index)) => {
            let element = Element { flat, index };
            let style = element_style(element, e, parent, sheet, None);
            let mut children = Vec::new();
            if style.display != Display::None {
                let pseudo = |kind| {
                    let s = element_style(element, e, &style, sheet, Some(kind));
                    let shown = s.content.is_some() && s.display != Display::None;
                    shown.then(|| StyleTree {
                        node: generated(),
                        style: s,
                        children: Vec::new(),
                    })
                };
                // Replaced elements have no place for generated content.
                let replaced = matches!(
                    e.tag.as_str(),
                    "img" | "input" | "br" | "svg" | "select" | "textarea" | "video" | "iframe"
                ) || e.tag == "option";
                let (before, after) = if replaced {
                    (None, None)
                } else {
                    (pseudo(PseudoElement::Before), pseudo(PseudoElement::After))
                };
                let shown = flat.shown(index);
                children.reserve_exact(shown.len() + 2);
                children.extend(before);
                for c in shown {
                    children.push(build(c, &style, flat, sheet));
                }
                children.extend(after);
            }
            (style, children)
        }
        (Node::Document(d), _) => {
            let mut style = parent.clone();
            // Force document to be a block container.
            style.display = Display::Block;
            let first = (!flat.nodes.is_empty()).then_some(0);
            let children = flat
                .numbered(&d.children, first)
                .into_iter()
                .map(|c| build(c, &style, flat, sheet))
                .collect();
            (style, children)
        }
        // Text, comment, doctype: painted with the style of the parent
        // element, whose box (margin, border...) must not be repeated.
        _ => (ComputedStyle::default(), Vec::new()),
    };
    StyleTree {
        node,
        style,
        children,
    }
}

/// Stands for the element of all generated boxes.
fn generated() -> &'static Node {
    static NODE: OnceLock<Node> = OnceLock::new();
    NODE.get_or_init(|| Node::Element(ElementData::new("::generated")))
}

/// Computed style of an element, or of one of its pseudo-elements (then
/// `parent` is the style of the element itself). `data` is the element `e`.
pub fn element_style<E: ElementLike>(
    e: E,
    data: &ElementData,
    parent: &ComputedStyle,
    sheets: &Sheets,
    pseudo: Option<PseudoElement>,
) -> ComputedStyle {
    let [mut list, important] = sheets.declarations(e, pseudo);
    if pseudo.is_some() && list.is_empty() && important.is_empty() && data.tag != "q" {
        return ComputedStyle::default(); // Not generated: `content` is `None`.
    }

    let mut style = inherited(parent);
    if pseudo.is_none() {
        defaults(data, parent, &mut style);
    } else if data.tag == "q" {
        style.content = Some("\"".into());
    }

    let inline = match data.attrs.get("style") {
        Some(s) if pseudo.is_none() => crate::css::parse_declarations(s),
        _ => Vec::new(),
    };
    list.extend(inline.iter().filter(|d| !d.important));
    list.extend(important);
    list.extend(inline.iter().filter(|d| d.important));

    if list.iter().any(|d| d.property.starts_with("--")) {
        style.custom_properties = custom_properties(&list, parent, data);
    }
    apply_all(&mut style, &list, parent, data);
    if data.tag == "html" && pseudo.is_none() {
        crate::set_root_font_size(style.font_size);
    }
    if let Some(sheet) = sheets.of(e.scope()) {
        finish_animation(&mut style, sheet, parent, data);
    }
    finish(&mut style, data);
    style
}

/// What an element takes from its parent before any rule.
fn inherited(parent: &ComputedStyle) -> ComputedStyle {
    ComputedStyle {
        list_depth: parent.list_depth,
        color: parent.color,
        font_size: parent.font_size,
        font_weight: parent.font_weight,
        font_style: parent.font_style,
        font_family: parent.font_family.clone(),
        line_height: parent.line_height,
        line_height_px: parent.line_height_px,
        text_align: parent.text_align,
        text_indent: parent.text_indent,
        white_space: parent.white_space,
        break_words: parent.break_words,
        text_transform: parent.text_transform,
        letter_spacing: parent.letter_spacing,
        word_spacing: parent.word_spacing,
        list_style_type: parent.list_style_type,
        cursor: parent.cursor,
        visibility: parent.visibility,
        click_through: parent.click_through,
        custom_properties: Arc::clone(&parent.custom_properties),
        ..ComputedStyle::default()
    }
}

/// The style sheet of the browser itself.
fn defaults(e: &ElementData, parent: &ComputedStyle, style: &mut ComputedStyle) {
    let ua = ComputedStyle::ua_for(&e.tag);
    let plain = ComputedStyle::default();
    style.display = ua.display;
    if ua.font_size != plain.font_size {
        style.font_size = ua.font_size;
    }
    if ua.font_weight != plain.font_weight {
        style.font_weight = ua.font_weight;
    }
    if ua.font_style != plain.font_style {
        style.font_style = ua.font_style;
    }
    if ua.font_family != plain.font_family {
        style.font_family = ua.font_family;
    }
    style.margin = ua.margin;
    style.padding = ua.padding;
    style.border = ua.border;
    if matches!(e.tag.as_str(), "audio" | "video") {
        style.width = ua.width;
        style.height = ua.height;
    }
    if e.tag == "table" && crate::quirks() {
        style.text_align = plain.text_align;
        style.font_size = plain.font_size;
        style.font_weight = plain.font_weight;
        style.font_style = plain.font_style;
        style.white_space = plain.white_space;
        (style.line_height, style.line_height_px) = (plain.line_height, plain.line_height_px);
    }
    relative_defaults(e, parent.font_size, style);
    element_defaults(e, style);
}

fn apply_all(
    style: &mut ComputedStyle,
    list: &[&Declaration],
    parent: &ComputedStyle,
    data: &ElementData,
) {
    let original = list
        .iter()
        .any(|d| matches!(&d.value, Value::Keyword(k) if k == "revert" || k == "revert-layer"))
        .then(|| style.clone());
    let vars = Arc::clone(&style.custom_properties);
    // `em` and `currentColor` in other properties need these first.
    let size = style.font_size;
    for first in [true, false] {
        if !first && size > 0.0 && style.font_size != size {
            // The margins that the browser gives follow the size of the font.
            style.margin.top *= style.font_size / size;
            style.margin.bottom *= style.font_size / size;
        }
        for d in list {
            let base = matches!(d.property.as_str(), "font-size" | "color" | "font" | "all");
            if (first && !base) || d.property.starts_with("--") {
                continue;
            }
            let parsed;
            let value = if let Value::Var(text) = &d.value {
                match substitute(text, &d.property, &|n| vars.get(n).cloned(), data, 0) {
                    Some(t) => {
                        parsed = crate::css::parse_value(&t);
                        &parsed
                    }
                    // Invalid at computed-value time.
                    None => {
                        parsed = Value::Keyword("unset".into());
                        &parsed
                    }
                }
            } else {
                &d.value
            };
            apply::declaration(style, &d.property, value, parent, original.as_ref(), first);
        }
    }
}

fn custom_properties(
    list: &[&Declaration],
    parent: &ComputedStyle,
    data: &ElementData,
) -> Arc<HashMap<String, String>> {
    let mut own: HashMap<&str, &str> = HashMap::new();
    for d in list.iter().filter(|d| d.property.starts_with("--")) {
        if let Value::Var(text) = &d.value {
            own.insert(&d.property, text);
        }
    }
    let inherited = &parent.custom_properties;
    let done = std::cell::RefCell::new(HashMap::new());
    let values = Values {
        own: &own,
        inherited,
        done: &done,
        data,
    };
    for name in own.keys() {
        values.get(name, 0);
    }
    let done = done.into_inner();
    // `* { --x: 1 }` gives every element what it already inherits: share it.
    let same = |(name, value): (&String, &Option<String>)| inherited.get(name) == value.as_ref();
    if done.iter().all(same) {
        return Arc::clone(inherited);
    }
    let mut all = HashMap::clone(inherited);
    for (name, value) in done {
        match value {
            Some(v) => all.insert(name, v),
            None => all.remove(&name),
        };
    }
    Arc::new(all)
}

/// Custom properties of an element while they are being resolved.
struct Values<'a> {
    own: &'a HashMap<&'a str, &'a str>,
    inherited: &'a HashMap<String, String>,
    done: &'a std::cell::RefCell<HashMap<String, Option<String>>>,
    data: &'a ElementData,
}

impl Values<'_> {
    fn get(&self, name: &str, depth: u32) -> Option<String> {
        if let Some(v) = self.done.borrow().get(name) {
            return v.clone();
        }
        let raw = match self.own.get(name) {
            None | Some(&("inherit" | "unset")) => return self.inherited.get(name).cloned(),
            Some(raw) => *raw,
        };
        // Seen again while resolving itself: a cycle, invalid.
        self.done.borrow_mut().insert(name.to_string(), None);
        let value = match raw {
            "initial" => None,
            _ => substitute(raw, name, &|n| self.get(n, depth + 1), self.data, depth),
        };
        self.done
            .borrow_mut()
            .insert(name.to_string(), value.clone());
        value
    }
}

/// Animations do not run: one that ends and stays (`forwards`) is shown at its
/// end, any other as if it were not there.
fn finish_animation(
    style: &mut ComputedStyle,
    sheet: &Stylesheet,
    parent: &ComputedStyle,
    data: &ElementData,
) {
    let get = |name: &str| style.property_store.get(name).map_or("", String::as_str);
    let (all, mode) = (get("animation"), get("animation-fill-mode"));
    if all.is_empty() && get("animation-name").is_empty() {
        return;
    }
    let stays = |s: &str| s.contains("forwards") || s.contains("both");
    let endless = all.contains("infinite") || get("animation-iteration-count") == "infinite";
    if endless || !(stays(all) || stays(mode)) {
        return;
    }
    let words = [all, get("animation-name")].join(" ");
    let last = words
        .split([' ', ','])
        .find_map(|w| {
            sheet
                .keyframes
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(w))
        })
        .and_then(|(_, k)| k.stops.last());
    if let Some(stop) = last {
        let list: Vec<&Declaration> = stop.declarations.iter().collect();
        apply_all(style, &list, parent, data);
    }
}

/// Values that depend on several properties.
fn finish(style: &mut ComputedStyle, e: &ElementData) {
    let fill = style.text_fill;
    if std::mem::take(&mut style.clip_to_text) {
        // Letters are of one colour here: the middle one of the background.
        let behind = match &style.background_image {
            Some(BackgroundImage::LinearGradient { stops, .. }) => average(stops),
            _ => style.background_color,
        };
        if behind.a > 0 && fill.unwrap_or(style.color).a < 128 {
            style.color = behind;
        }
        style.background_image = None;
        style.lower_backgrounds.clear();
        style.background_color = Color::TRANSPARENT;
    } else if let Some(c) = fill.filter(|c| c.a > 0) {
        style.color = c;
    }
    let color = style.color;
    let b = &mut style.border;
    for edge in [&mut b.left, &mut b.right, &mut b.top, &mut b.bottom] {
        if edge.color == BorderEdge::CURRENT {
            edge.color = color;
        }
    }
    if style.outline_color == BorderEdge::CURRENT {
        style.outline_color = color;
    }
    if style.position == Position::Absolute || style.position == Position::Fixed {
        style.float = Float::None;
    }
    if e.tag == "svg" {
        svg_size(style, e);
    }
}

fn average(stops: &[(f32, Color)]) -> Color {
    let n = stops.len().max(1) as u32;
    let part =
        |f: fn(&Color) -> u8| (stops.iter().map(|(_, c)| u32::from(f(c))).sum::<u32>() / n) as u8;
    Color::rgba(part(|c| c.r), part(|c| c.g), part(|c| c.b), part(|c| c.a))
}

/// `viewBox` gives an `<svg>` its proportions, and its size if nothing else does.
fn svg_size(style: &mut ComputedStyle, e: &ElementData) {
    let Some(view) = e.attrs.get("viewbox").or_else(|| e.attrs.get("viewBox")) else {
        return;
    };
    let numbers: Vec<f32> = view
        .split([' ', ','])
        .filter_map(|n| n.parse().ok())
        .collect();
    let [_, _, w, h] = numbers[..] else {
        return;
    };
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    style.aspect_ratio = style.aspect_ratio.or(Some(w / h));
    let auto = |l: Option<Length>| matches!(l, None | Some(Length::Auto));
    if auto(style.width) && auto(style.height) {
        style.width = Some(Length::Px(w));
        style.height = Some(Length::Px(h));
    }
}
