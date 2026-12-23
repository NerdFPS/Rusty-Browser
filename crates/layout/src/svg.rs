//! `<svg>` elements back to XML, with the style sheet applied to them.

use core_dom::dom::{ElementData, Node};
use css_style::css::Color;
use css_style::style::{ComputedStyle, Display, StyleTree};
use std::fmt::Write;

/// Properties that CSS can set and that the renderer knows.
const PAINT: &[&str] = &[
    "fill",
    "fill-opacity",
    "stroke",
    "stroke-width",
    "stroke-opacity",
];

/// Shapes shared through `<use>` that are followed, at most: a page could
/// refer to them in circles.
const MAX_SHARED: usize = 200;

pub(crate) fn to_xml(svg: &StyleTree, page: &Node) -> String {
    let mut out = String::new();
    let mut wanted = Vec::new();
    styled(svg, true, &mut out, &mut wanted);
    // Symbols are often kept in another, hidden drawing.
    let mut shared = String::new();
    let mut n = 0;
    while n < wanted.len().min(MAX_SHARED) {
        let id = format!(" id=\"{}\"", wanted[n]);
        if !out.contains(&id) && !shared.contains(&id) {
            if let Some(e) = find(page, &wanted[n]) {
                plain(e, &mut shared, &mut wanted);
            }
        }
        n += 1;
    }
    if !shared.is_empty() && out.ends_with("</svg>") {
        out.truncate(out.len() - "</svg>".len());
        let _ = write!(out, "<defs>{shared}</defs></svg>");
    }
    out
}

fn find<'a>(node: &'a Node, id: &str) -> Option<&'a ElementData> {
    let children = match node {
        Node::Element(e) if e.attrs.get("id").is_some_and(|v| v == id) => return Some(e),
        Node::Element(e) => &e.children,
        Node::Document(d) => &d.children,
        _ => return None,
    };
    children.iter().find_map(|c| find(c, id))
}

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
}

fn styled(node: &StyleTree, root: bool, out: &mut String, wanted: &mut Vec<String>) {
    let e = match node.node {
        Node::Text(t) => return escape(&t.text, out),
        Node::Element(e) => e,
        _ => return,
    };
    if node.style.display == Display::None && !is_hidden_by_default(&e.tag) {
        return;
    }
    if is_foreign(&e.tag) {
        return;
    }
    open(e, root, Some(&node.style), out, wanted);
    for c in &node.children {
        styled(c, false, out, wanted);
    }
    let _ = write!(out, "</{}>", e.tag);
}

/// A tree that has no computed style.
fn plain(e: &ElementData, out: &mut String, wanted: &mut Vec<String>) {
    if is_foreign(&e.tag) {
        return;
    }
    open(e, false, None, out, wanted);
    for c in &e.children {
        match c {
            Node::Text(t) => escape(&t.text, out),
            Node::Element(e) => plain(e, out, wanted),
            _ => {}
        }
    }
    let _ = write!(out, "</{}>", e.tag);
}

/// Not drawn by the browser's own rules, but part of a drawing.
fn is_hidden_by_default(tag: &str) -> bool {
    matches!(tag, "style" | "title")
}

fn is_foreign(tag: &str) -> bool {
    matches!(tag, "script" | "foreignObject" | "::generated")
}

fn open(
    e: &ElementData,
    root: bool,
    style: Option<&ComputedStyle>,
    out: &mut String,
    wanted: &mut Vec<String>,
) {
    let _ = write!(out, "<{}", e.tag);
    if root {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    if root || e.attrs.keys().any(|k| k.starts_with("xlink:")) {
        out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
    }
    let mut css = String::new();
    if let Some(s) = style {
        let _ = write!(css, ";color:{}", hex(s.color));
        for name in PAINT {
            if let Some(v) = s.property_store.get(*name) {
                // The drawing library only knows it with a capital C.
                let v = if v.eq_ignore_ascii_case("currentcolor") {
                    "currentColor"
                } else {
                    v
                };
                let _ = write!(css, ";{name}:{v}");
            }
        }
        if s.opacity < 1.0 && !root {
            let _ = write!(css, ";opacity:{}", s.opacity);
        }
    }
    let mut attrs: Vec<_> = e.attrs.iter().collect();
    attrs.sort_unstable();
    for (name, value) in attrs {
        let plain_name = name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'));
        // The size comes from the layout.
        if !plain_name
            || name.starts_with("xmlns")
            || name.starts_with("on")
            || (root && matches!(name.as_str(), "width" | "height" | "style"))
        {
            continue;
        }
        if name.ends_with("href") {
            if let Some(id) = value.strip_prefix('#') {
                wanted.push(id.to_string());
            }
        }
        if let Some((_, rest)) = value.split_once("url(#") {
            wanted.extend(rest.split(')').next().map(str::to_string));
        }
        if name == "style" {
            css.insert_str(0, value);
            continue;
        }
        let _ = write!(out, " {name}=\"");
        escape(value, out);
        out.push('"');
    }
    if !css.is_empty() {
        out.push_str(" style=\"");
        escape(css.trim_start_matches(';'), out);
        out.push('"');
    }
    out.push('>');
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}
