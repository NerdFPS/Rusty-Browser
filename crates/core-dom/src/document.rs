//! The live document: nodes in one vector, linked by index.
//!
//! Scripts and forms change this tree; style and layout read a snapshot of it
//! made by [`Document::to_node`]. A node keeps its [`Id`] for its whole life.

use crate::dom::{DoctypeData, DocumentData, ElementData, Node, TextData};
use std::collections::HashMap;

pub type Id = u32;

/// The document node.
pub const ROOT: Id = 0;

/// Elements nested deeper than this are not shown, copied nor written: every
/// step after this one recurses with the depth of the document.
const MAX_DEPTH: u32 = 1000;
const NONE: Id = Id::MAX;

#[derive(Debug, Clone)]
pub enum Kind {
    Document,
    /// `children` of the data is always empty here: they are linked.
    Element(ElementData),
    Text(String),
    Comment(String),
    Doctype(String),
    /// Root of a tree outside the document.
    Fragment,
    /// Recycled.
    Free,
}

#[derive(Debug, Clone)]
struct Entry {
    kind: Kind,
    parent: Id,
    previous: Id,
    next: Id,
    first: Id,
    last: Id,
    /// Something outside may hold the id: the entry is never recycled.
    pinned: bool,
}

#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Entry>,
    free: Vec<Id>,
    /// Contents of the `<template>` elements.
    templates: HashMap<Id, Id>,
    /// Shadow root of each element that has one, and the way back.
    shadows: HashMap<Id, Id>,
    hosts: HashMap<Id, Id>,
    /// Value and check mark that forms go back to when reset.
    initial: HashMap<Id, (Option<String>, bool)>,
    /// Incremented by every change that may be visible.
    version: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

fn some(id: Id) -> Option<Id> {
    (id != NONE).then_some(id)
}

impl Document {
    pub fn new() -> Self {
        let mut d = Self {
            nodes: Vec::new(),
            free: Vec::new(),
            templates: HashMap::new(),
            shadows: HashMap::new(),
            hosts: HashMap::new(),
            initial: HashMap::new(),
            version: 0,
        };
        d.create(Kind::Document);
        d
    }

    /// Changes whenever the tree does.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn touch(&mut self) {
        self.version += 1;
    }

    pub fn create(&mut self, mut kind: Kind) -> Id {
        let id = self.free.pop().unwrap_or(self.nodes.len() as Id);
        if let Kind::Element(e) = &mut kind {
            e.uid = id;
        }
        let entry = Entry {
            kind,
            parent: NONE,
            previous: NONE,
            next: NONE,
            first: NONE,
            last: NONE,
            pinned: false,
        };
        match self.nodes.get_mut(id as usize) {
            Some(slot) => *slot = entry,
            None => self.nodes.push(entry),
        }
        id
    }

    pub fn create_element(&mut self, tag: &str) -> Id {
        self.create(Kind::Element(ElementData {
            tag: tag.to_string(),
            ..ElementData::default()
        }))
    }

    /// Keep the node for as long as the document lives.
    pub fn pin(&mut self, id: Id) {
        if let Some(n) = self.nodes.get_mut(id as usize) {
            n.pinned = true;
        }
    }

    pub fn exists(&self, id: Id) -> bool {
        matches!(self.nodes.get(id as usize), Some(n) if !matches!(n.kind, Kind::Free))
    }

    fn entry(&self, id: Id) -> &Entry {
        &self.nodes[id as usize]
    }

    fn entry_mut(&mut self, id: Id) -> &mut Entry {
        &mut self.nodes[id as usize]
    }

    pub fn kind(&self, id: Id) -> &Kind {
        &self.entry(id).kind
    }

    pub fn parent(&self, id: Id) -> Option<Id> {
        some(self.entry(id).parent)
    }

    pub fn previous(&self, id: Id) -> Option<Id> {
        some(self.entry(id).previous)
    }

    pub fn next(&self, id: Id) -> Option<Id> {
        some(self.entry(id).next)
    }

    pub fn first_child(&self, id: Id) -> Option<Id> {
        some(self.entry(id).first)
    }

    pub fn last_child(&self, id: Id) -> Option<Id> {
        some(self.entry(id).last)
    }

    pub fn children(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        std::iter::successors(self.first_child(id), |c| self.next(*c))
    }

    /// The node, its parent, and so on up to the root.
    pub fn ancestors(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        std::iter::successors(Some(id), |n| self.parent(*n))
    }

    /// Descendants of `id` in document order, itself excluded.
    pub fn descendants(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        std::iter::successors(self.first_child(id), move |n| self.following(*n, id))
    }

    /// Next node in document order inside `root`.
    fn following(&self, id: Id, root: Id) -> Option<Id> {
        if let Some(c) = self.first_child(id) {
            return Some(c);
        }
        let mut n = id;
        while n != root {
            if let Some(s) = self.next(n) {
                return Some(s);
            }
            n = self.parent(n)?;
        }
        None
    }

    pub fn element(&self, id: Id) -> Option<&ElementData> {
        match &self.nodes.get(id as usize)?.kind {
            Kind::Element(e) => Some(e),
            _ => None,
        }
    }

    fn element_mut(&mut self, id: Id) -> Option<&mut ElementData> {
        match &mut self.nodes.get_mut(id as usize)?.kind {
            Kind::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn tag(&self, id: Id) -> &str {
        self.element(id).map_or("", |e| &e.tag)
    }

    pub fn attr(&self, id: Id, name: &str) -> Option<&str> {
        self.element(id)?.attrs.get(name).map(String::as_str)
    }

    pub fn set_attr(&mut self, id: Id, name: &str, value: &str) {
        let Some(e) = self.element_mut(id) else {
            return;
        };
        if e.attrs.get(name).is_some_and(|v| v == value) {
            return;
        }
        e.attrs.insert(name.to_string(), value.to_string());
        self.touch();
    }

    pub fn remove_attr(&mut self, id: Id, name: &str) {
        let removed = self.element_mut(id).and_then(|e| e.attrs.remove(name));
        if removed.is_some() {
            self.touch();
        }
    }

    /// Add or remove one state bit; see [`crate::dom::HOVER`].
    pub fn set_state(&mut self, id: Id, bit: u8, on: bool) {
        if let Some(e) = self.element_mut(id) {
            let new = if on { e.state | bit } else { e.state & !bit };
            if new != e.state {
                e.state = new;
                self.touch();
            }
        }
    }

    pub fn text(&self, id: Id) -> Option<&str> {
        match self.kind(id) {
            Kind::Text(t) | Kind::Comment(t) => Some(t),
            _ => None,
        }
    }

    pub fn set_text(&mut self, id: Id, text: &str) {
        if let Kind::Text(t) | Kind::Comment(t) = &mut self.entry_mut(id).kind {
            if t != text {
                *t = text.to_string();
                self.touch();
            }
        }
    }

    /// Text of all descendants.
    pub fn text_content(&self, id: Id) -> String {
        if let Some(t) = self.text(id) {
            return t.to_string();
        }
        let mut out = String::new();
        for n in self.descendants(id) {
            if let Kind::Text(t) = self.kind(n) {
                out.push_str(t);
            }
        }
        out
    }

    pub fn is_inside(&self, id: Id, ancestor: Id) -> bool {
        self.ancestors(id).any(|n| n == ancestor)
    }

    pub fn is_connected(&self, id: Id) -> bool {
        let mut root = id;
        loop {
            while let Some(p) = self.parent(root) {
                root = p;
            }
            match self.hosts.get(&root) {
                Some(host) => root = *host,
                None => return root == ROOT,
            }
        }
    }

    /// Give an element a shadow tree. `None` if it has one already.
    pub fn attach_shadow(&mut self, host: Id) -> Option<Id> {
        if self.element(host).is_none() || self.shadows.contains_key(&host) {
            return None;
        }
        let root = self.create(Kind::Fragment);
        self.shadows.insert(host, root);
        self.hosts.insert(root, host);
        self.touch();
        Some(root)
    }

    /// The same, filled with what the parser puts in a `<template>`.
    pub fn attach_shadow_from(&mut self, host: Id, template: Id) -> bool {
        let root = self.attach_shadow(host);
        if let Some(root) = root {
            self.templates.insert(template, root);
        }
        root.is_some()
    }

    /// Shadow root of an element.
    pub fn shadow(&self, host: Id) -> Option<Id> {
        self.shadows.get(&host).copied()
    }

    /// The element whose shadow root this is.
    pub fn host(&self, root: Id) -> Option<Id> {
        self.hosts.get(&root).copied()
    }

    pub fn shadow_roots(&self) -> impl Iterator<Item = Id> + '_ {
        self.hosts.keys().copied()
    }

    /// Root of the tree a node is in.
    pub fn root_of(&self, id: Id) -> Id {
        self.ancestors(id).last().unwrap_or(id)
    }

    /// Where a child of a shadow host is shown.
    pub fn assigned_slot(&self, id: Id) -> Option<Id> {
        let shadow = self.shadow(self.parent(id)?)?;
        let name = match self.kind(id) {
            Kind::Element(e) => e.attrs.get("slot").map_or("", String::as_str),
            Kind::Text(_) => "",
            _ => return None,
        };
        self.slot(shadow, name)
    }

    fn slot(&self, shadow: Id, name: &str) -> Option<Id> {
        self.descendants(shadow)
            .find(|n| self.tag(*n) == "slot" && self.attr(*n, "name").unwrap_or("") == name)
    }

    /// What is shown in a `<slot>`, besides its own children.
    pub fn assigned(&self, slot: Id) -> Vec<Id> {
        let Some(host) = self.host(self.root_of(slot)) else {
            return Vec::new();
        };
        self.children(host)
            .filter(|c| self.assigned_slot(*c) == Some(slot))
            .collect()
    }

    /// The node and what is around it as shown, slots and shadow roots
    /// included: the way events go.
    pub fn path(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        std::iter::successors(Some(id), |n| {
            let slot = if self.shadows.is_empty() {
                None
            } else {
                self.assigned_slot(*n)
            };
            slot.or_else(|| self.parent(*n)).or_else(|| self.host(*n))
        })
    }

    /// Descendants of a node, those in shadow trees included.
    pub fn all_descendants(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        if let Some(s) = self.shadow(id) {
            out.extend(self.all_descendants(s));
        }
        for n in self.descendants(id) {
            out.push(n);
            if let Some(s) = self.shadow(n) {
                out.extend(self.all_descendants(s));
            }
        }
        out
    }

    /// Take the node out of its parent.
    pub fn detach(&mut self, id: Id) {
        let e = self.entry_mut(id);
        let (parent, previous, next) = (e.parent, e.previous, e.next);
        if parent == NONE {
            return;
        }
        (e.parent, e.previous, e.next) = (NONE, NONE, NONE);
        match some(previous) {
            Some(p) => self.entry_mut(p).next = next,
            None => self.entry_mut(parent).first = next,
        }
        match some(next) {
            Some(n) => self.entry_mut(n).previous = previous,
            None => self.entry_mut(parent).last = previous,
        }
        self.touch();
    }

    pub fn append(&mut self, parent: Id, child: Id) {
        self.insert(parent, child, None);
    }

    /// Insert `child` (or, for a fragment, what is in it) before `before`, or
    /// at the end. `false` if the tree would not be one any more.
    pub fn insert(&mut self, parent: Id, child: Id, before: Option<Id>) -> bool {
        if self.is_inside(parent, child) || before.is_some_and(|b| self.parent(b) != Some(parent)) {
            return false;
        }
        if matches!(self.kind(child), Kind::Fragment) {
            while let Some(c) = self.first_child(child) {
                self.insert(parent, c, before);
            }
            return true;
        }
        if before == Some(child) {
            return true;
        }
        self.detach(child);
        let previous = match before {
            Some(b) => self.entry(b).previous,
            None => self.entry(parent).last,
        };
        let next = before.unwrap_or(NONE);
        let e = self.entry_mut(child);
        (e.parent, e.previous, e.next) = (parent, previous, next);
        match some(previous) {
            Some(p) => self.entry_mut(p).next = child,
            None => self.entry_mut(parent).first = child,
        }
        match some(next) {
            Some(n) => self.entry_mut(n).previous = child,
            None => self.entry_mut(parent).last = child,
        }
        self.touch();
        true
    }

    /// Remove all children, and recycle the ones nobody else can reach.
    pub fn clear(&mut self, id: Id) {
        while let Some(c) = self.first_child(id) {
            self.detach(c);
            self.recycle(c);
        }
    }

    /// Reuse the memory of a detached tree, unless part of it is pinned.
    pub fn recycle(&mut self, root: Id) {
        if self.parent(root).is_some() || root == ROOT {
            return;
        }
        let all: Vec<Id> = std::iter::once(root)
            .chain(self.descendants(root))
            .collect();
        if all.iter().any(|n| self.entry(*n).pinned) {
            return;
        }
        for id in all {
            if let Some(contents) = self.templates.remove(&id) {
                self.recycle(contents);
            }
            if let Some(shadow) = self.shadows.get(&id).copied() {
                let all = self.all_descendants(id);
                if self.entry(shadow).pinned || all.iter().any(|n| self.entry(*n).pinned) {
                    continue; // Scripts may still look at it.
                }
                self.shadows.remove(&id);
                self.hosts.remove(&shadow);
                self.recycle(shadow);
            }
            self.initial.remove(&id);
            self.entry_mut(id).kind = Kind::Free;
            self.free.push(id);
        }
    }

    /// Contents of a `<template>`, as a fragment.
    pub fn template(&mut self, id: Id) -> Id {
        if let Some(t) = self.templates.get(&id) {
            return *t;
        }
        let t = self.create(Kind::Fragment);
        self.templates.insert(id, t);
        t
    }

    pub fn clone_node(&mut self, id: Id, deep: bool) -> Id {
        self.copy(id, deep, 0)
    }

    fn copy(&mut self, id: Id, deep: bool, depth: u32) -> Id {
        let copy = self.create(self.kind(id).clone());
        if let Some(t) = self.templates.get(&id).copied().filter(|_| deep) {
            let t = self.copy(t, true, depth + 1);
            self.templates.insert(copy, t);
        }
        if deep && depth < MAX_DEPTH {
            let children: Vec<Id> = self.children(id).collect();
            for c in children {
                let c = self.copy(c, true, depth + 1);
                self.append(copy, c);
            }
        }
        copy
    }

    /// First element with this tag, in document order.
    pub fn find_tag(&self, root: Id, tag: &str) -> Option<Id> {
        self.descendants(root).find(|n| self.tag(*n) == tag)
    }

    pub fn by_id(&self, id: &str) -> Option<Id> {
        self.descendants(ROOT)
            .find(|n| self.attr(*n, "id") == Some(id))
    }

    /// Text of a control: what the user typed, or its default.
    pub fn value(&self, id: Id) -> String {
        match self.tag(id) {
            "textarea" => match self.attr(id, "value") {
                Some(v) => v.to_string(),
                None => self.text_content(id),
            },
            "select" => self.selected(id).map_or(String::new(), |o| self.value(o)),
            "option" => match self.attr(id, "value") {
                Some(v) => v.to_string(),
                None => self
                    .text_content(id)
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            },
            "input" if self.attr(id, "value").is_none() => {
                let kind = self.attr(id, "type").unwrap_or("");
                let toggle = matches!(kind, "checkbox" | "radio");
                String::from(if toggle { "on" } else { "" })
            }
            _ => self.attr(id, "value").unwrap_or("").to_string(),
        }
    }

    fn remember(&mut self, id: Id) {
        if self.initial.contains_key(&id) {
            return;
        }
        let value = self.attr(id, "value").map(str::to_string);
        let checked = self.attr(id, "checked").is_some();
        self.initial.insert(id, (value, checked));
    }

    pub fn set_value(&mut self, id: Id, value: &str) {
        if self.tag(id) == "select" {
            let option = self
                .options(id)
                .into_iter()
                .find(|o| self.value(*o) == value);
            return self.select(id, option);
        }
        self.remember(id);
        self.set_attr(id, "value", value);
    }

    pub fn set_checked(&mut self, id: Id, on: bool) {
        self.remember(id);
        if !on {
            return self.remove_attr(id, "checked");
        }
        if self.attr(id, "type") == Some("radio") {
            // The others of the group, in the same form.
            let name = self.attr(id, "name").unwrap_or("").to_string();
            let form = self.form_of(id);
            let others: Vec<Id> = self
                .descendants(ROOT)
                .filter(|n| {
                    *n != id
                        && !name.is_empty()
                        && self.attr(*n, "type") == Some("radio")
                        && self.attr(*n, "name") == Some(&name)
                        && self.form_of(*n) == form
                })
                .collect();
            for n in others {
                self.remember(n);
                self.remove_attr(n, "checked");
            }
        }
        self.set_attr(id, "checked", "");
    }

    /// The form a control belongs to.
    pub fn form_of(&self, id: Id) -> Option<Id> {
        match self.attr(id, "form") {
            Some(form) => self.by_id(form),
            None => self.ancestors(id).find(|n| self.tag(*n) == "form"),
        }
    }

    /// Controls of a form, in document order.
    pub fn controls(&self, form: Id) -> Vec<Id> {
        self.descendants(ROOT)
            .filter(|n| {
                matches!(self.tag(*n), "input" | "select" | "textarea" | "button")
                    && self.form_of(*n) == Some(form)
            })
            .collect()
    }

    pub fn reset(&mut self, form: Id) {
        for id in self.controls(form) {
            if let Some((value, checked)) = self.initial.remove(&id) {
                match value {
                    Some(v) => self.set_attr(id, "value", &v),
                    None => self.remove_attr(id, "value"),
                }
                if checked {
                    self.set_attr(id, "checked", "");
                } else {
                    self.remove_attr(id, "checked");
                }
            }
        }
    }

    pub fn options(&self, select: Id) -> Vec<Id> {
        self.descendants(select)
            .filter(|n| self.tag(*n) == "option")
            .collect()
    }

    /// Chosen option of a `<select>`: the last one marked, or the first.
    pub fn selected(&self, select: Id) -> Option<Id> {
        let all = self.options(select);
        let marked = all
            .iter()
            .rev()
            .find(|o| self.attr(**o, "selected").is_some());
        marked
            .or_else(|| all.iter().find(|o| self.attr(**o, "disabled").is_none()))
            .copied()
    }

    pub fn select(&mut self, select: Id, option: Option<Id>) {
        for o in self.options(select) {
            if Some(o) == option {
                self.set_attr(o, "selected", "");
            } else {
                self.remove_attr(o, "selected");
            }
        }
    }

    /// Snapshot of the document for style and layout.
    pub fn to_node(&self) -> Node {
        self.snapshot(ROOT, 0)
    }

    fn snapshot(&self, id: Id, depth: u32) -> Node {
        let children = || -> Vec<Node> {
            let all = self.children(id).filter(|_| depth < MAX_DEPTH);
            all.map(|c| self.snapshot(c, depth + 1)).collect()
        };
        match self.kind(id) {
            Kind::Element(e) => Node::Element(ElementData {
                children: children(),
                shadow: self.shadow(id).filter(|_| depth < MAX_DEPTH).map(|s| {
                    let all = self.children(s);
                    all.map(|c| self.snapshot(c, depth + 1)).collect()
                }),
                ..e.clone()
            }),
            Kind::Text(t) => Node::Text(TextData { text: t.clone() }),
            Kind::Comment(_) | Kind::Free => Node::Comment(String::new()),
            Kind::Doctype(name) => Node::Doctype(DoctypeData { name: name.clone() }),
            Kind::Document | Kind::Fragment => Node::Document(DocumentData {
                children: children(),
            }),
        }
    }

    /// HTML of the children of a node.
    pub fn inner_html(&self, id: Id) -> String {
        let mut out = String::new();
        self.serialize_children(id, 0, &mut out);
        out
    }

    fn serialize_children(&self, id: Id, depth: u32, out: &mut String) {
        let root = self.templates.get(&id).copied().unwrap_or(id);
        for c in self.children(root).filter(|_| depth < MAX_DEPTH) {
            self.serialize(c, depth + 1, out);
        }
    }

    pub fn outer_html(&self, id: Id) -> String {
        let mut out = String::new();
        self.serialize(id, 0, &mut out);
        out
    }

    fn serialize(&self, id: Id, depth: u32, out: &mut String) {
        match self.kind(id) {
            Kind::Element(e) => {
                out.push('<');
                out.push_str(&e.tag);
                for (name, value) in e.attrs.iter() {
                    out.push(' ');
                    out.push_str(name);
                    out.push_str("=\"");
                    escape(value, true, out);
                    out.push('"');
                }
                out.push('>');
                if !Node::is_void_tag(&e.tag) {
                    self.serialize_children(id, depth, out);
                    out.push_str("</");
                    out.push_str(&e.tag);
                    out.push('>');
                }
            }
            Kind::Text(t) => {
                let raw = self
                    .parent(id)
                    .is_some_and(|p| matches!(self.tag(p), "script" | "style"));
                if raw {
                    out.push_str(t);
                } else {
                    escape(t, false, out);
                }
            }
            Kind::Comment(t) => {
                out.push_str("<!--");
                out.push_str(t);
                out.push_str("-->");
            }
            Kind::Doctype(name) => {
                out.push_str("<!DOCTYPE ");
                out.push_str(name);
                out.push('>');
            }
            Kind::Document | Kind::Fragment | Kind::Free => {
                self.serialize_children(id, depth, out);
            }
        }
    }
}

fn escape(text: &str, quotes: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{A0}' => out.push_str("&nbsp;"),
            '"' if quotes => out.push_str("&quot;"),
            '<' if !quotes => out.push_str("&lt;"),
            '>' if !quotes => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(d: &Document, id: Id) -> Vec<Id> {
        d.children(id).collect()
    }

    #[test]
    fn moves_nodes_and_keeps_links() {
        let mut d = Document::new();
        let [p, a, b, c] = ["p", "a", "b", "i"].map(|t| d.create_element(t));
        d.append(ROOT, p);
        for n in [a, b, c] {
            d.append(p, n);
        }
        assert!(d.insert(p, c, Some(a)));
        assert_eq!(list(&d, p), [c, a, b]);
        assert_eq!(d.last_child(p), Some(b));
        assert_eq!(d.previous(a), Some(c));
        // A node cannot go inside itself.
        assert!(!d.insert(a, p, None));
        assert!(!d.insert(a, a, None));
        d.detach(a);
        assert_eq!(list(&d, p), [c, b]);
        assert_eq!(list(&d, ROOT), [p]);
        assert!(!d.is_connected(a));
    }

    #[test]
    fn recycles_only_what_nobody_holds() {
        let mut d = Document::new();
        let p = d.create_element("p");
        d.append(ROOT, p);
        let (a, b) = (d.create_element("a"), d.create_element("b"));
        d.append(p, a);
        d.append(p, b);
        d.pin(b);
        d.clear(p);
        assert!(!d.exists(a) && d.exists(b));
        assert_eq!(d.create_element("i"), a);
    }

    #[test]
    fn radio_buttons_exclude_each_other_and_reset() {
        let mut d = crate::html::parse_document(
            "<form><input type=radio name=a checked><input type=radio name=a>\
             <input name=t value=x></form><input type=radio name=a checked>",
        );
        let inputs: Vec<Id> = d
            .descendants(ROOT)
            .filter(|n| d.tag(*n) == "input")
            .collect();
        d.set_checked(inputs[1], true);
        d.set_value(inputs[2], "typed");
        let on = |d: &Document, i: usize| d.attr(inputs[i], "checked").is_some();
        assert!(!on(&d, 0) && on(&d, 1) && on(&d, 3));
        let form = d.find_tag(ROOT, "form").unwrap();
        d.reset(form);
        assert!(on(&d, 0) && !on(&d, 1));
        assert_eq!(d.value(inputs[2]), "x");
    }
}
