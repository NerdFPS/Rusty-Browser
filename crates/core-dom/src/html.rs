//! HTML parsing, by `html5ever`, into a [`Document`].

use crate::document::{Document, Id, Kind, ROOT};
use crate::dom::{ElementData, Node};
use html5ever::interface::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{ns, Attribute, LocalName, ParseOpts, QualName};
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

/// Parse a page into a snapshot, for pages without scripts.
pub fn parse(src: &str) -> Node {
    parse_document(src).to_node()
}

pub fn parse_document(src: &str) -> Document {
    let sink = Sink {
        document: RefCell::new(Document::new()),
        page: true,
    };
    html5ever::parse_document(sink, options()).one(src)
}

/// Parse `src` as the contents of an element called `context`. Returns a
/// fragment.
pub fn parse_fragment(document: &mut Document, context: &str, src: &str) -> Id {
    let sink = Sink {
        document: RefCell::new(std::mem::take(document)),
        page: false,
    };
    let namespace = if context == "svg" {
        ns!(svg)
    } else {
        ns!(html)
    };
    let name = QualName::new(None, namespace, LocalName::from(context));
    // The parser puts an `<html>` with the nodes at the end of the document.
    *document = html5ever::parse_fragment(sink, options(), name, Vec::new(), true).one(src);
    let fragment = document.create(Kind::Fragment);
    if let Some(html) = document.last_child(ROOT) {
        document.detach(html);
        while let Some(c) = document.first_child(html) {
            document.append(fragment, c);
        }
        document.recycle(html);
    }
    fragment
}

fn options() -> ParseOpts {
    let mut o = ParseOpts::default();
    o.tree_builder.scripting_enabled = true;
    o
}

struct Sink {
    document: RefCell<Document>,
    /// Whole page, not a piece of one: `<template shadowrootmode>` works.
    page: bool,
}

#[derive(Clone)]
struct Handle {
    id: Id,
    /// Only elements have one.
    name: Option<Rc<QualName>>,
}

impl Handle {
    fn node(id: Id) -> Self {
        Self { id, name: None }
    }
}

fn attribute_name(name: &QualName) -> String {
    match &name.prefix {
        Some(p) if !p.is_empty() => format!("{p}:{}", name.local),
        _ => name.local.to_string(),
    }
}

impl Sink {
    fn add(&self, parent: Id, child: NodeOrText<Handle>, before: Option<Id>) {
        let d = &mut *self.document.borrow_mut();
        let child = match child {
            NodeOrText::AppendNode(n) => n.id,
            NodeOrText::AppendText(text) => {
                let last = match before {
                    Some(b) => d.previous(b),
                    None => d.last_child(parent),
                };
                if let Some((id, Kind::Text(t))) = last.map(|l| (l, d.kind(l))) {
                    let joined = [t, &*text].concat();
                    return d.set_text(id, &joined);
                }
                d.create(Kind::Text(text.to_string()))
            }
        };
        d.insert(parent, child, before);
    }
}

impl TreeSink for Sink {
    type Handle = Handle;
    type Output = Document;
    type ElemName<'a> = &'a QualName;

    fn finish(self) -> Document {
        self.document.into_inner()
    }

    fn parse_error(&self, _: Cow<'static, str>) {}

    fn get_document(&self) -> Handle {
        Handle::node(ROOT)
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> &'a QualName {
        target.name.as_ref().expect("the parser asks only elements")
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _: ElementFlags) -> Handle {
        let data = ElementData {
            tag: name.local.to_string(),
            attrs: attrs
                .into_iter()
                .map(|a| (attribute_name(&a.name), a.value.to_string()))
                .collect(),
            ..ElementData::default()
        };
        Handle {
            id: self.document.borrow_mut().create(Kind::Element(data)),
            name: Some(Rc::new(name)),
        }
    }

    fn create_comment(&self, text: StrTendril) -> Handle {
        let kind = Kind::Comment(text.to_string());
        Handle::node(self.document.borrow_mut().create(kind))
    }

    fn create_pi(&self, _: StrTendril, data: StrTendril) -> Handle {
        self.create_comment(data)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        self.add(parent.id, child, None);
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        previous: &Handle,
        child: NodeOrText<Handle>,
    ) {
        let has_parent = self.document.borrow().parent(element.id).is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(previous, child);
        }
    }

    fn append_doctype_to_document(&self, name: StrTendril, _: StrTendril, _: StrTendril) {
        let d = &mut *self.document.borrow_mut();
        let id = d.create(Kind::Doctype(name.to_string()));
        d.append(ROOT, id);
    }

    fn get_template_contents(&self, target: &Handle) -> Handle {
        Handle::node(self.document.borrow_mut().template(target.id))
    }

    fn allow_declarative_shadow_roots(&self, _: &Handle) -> bool {
        self.page
    }

    fn attach_declarative_shadow(&self, host: &Handle, template: &Handle, _: &[Attribute]) -> bool {
        let d = &mut *self.document.borrow_mut();
        d.attach_shadow_from(host.id, template.id)
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        x.id == y.id
    }

    fn set_quirks_mode(&self, _: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Handle, child: NodeOrText<Handle>) {
        let parent = self.document.borrow().parent(sibling.id);
        if let Some(parent) = parent {
            self.add(parent, child, Some(sibling.id));
        }
    }

    fn add_attrs_if_missing(&self, target: &Handle, attrs: Vec<Attribute>) {
        let d = &mut *self.document.borrow_mut();
        for a in attrs {
            let name = attribute_name(&a.name);
            if d.attr(target.id, &name).is_none() {
                d.set_attr(target.id, &name, &a.value);
            }
        }
    }

    fn remove_from_parent(&self, target: &Handle) {
        self.document.borrow_mut().detach(target.id);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let d = &mut *self.document.borrow_mut();
        while let Some(c) = d.first_child(node.id) {
            d.append(new_parent.id, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(src: &str) -> String {
        let d = parse_document(src);
        d.inner_html(d.find_tag(ROOT, "body").unwrap())
    }

    #[test]
    fn builds_the_tree_the_standard_asks_for() {
        for (src, expected) in [
            ("<p>a<p>b", "<p>a</p><p>b</p>"),
            ("<ul><li>1<li>2</ul>", "<ul><li>1</li><li>2</li></ul>"),
            (
                "a &amp; b &lt; &copy; &#65; &hearts;",
                "a &amp; b &lt; © A ♥",
            ),
            ("<b><i>x</b>y</i>", "<b><i>x</i></b><i>y</i>"),
            (
                "<table><tr><td>1</table>",
                "<table><tbody><tr><td>1</td></tr></tbody></table>",
            ),
            (
                "<p><script>if (a < b) '</p>'</script>",
                "<p><script>if (a < b) '</p>'</script></p>",
            ),
            ("x<br>y<img src=a>", "x<br>y<img src=\"a\">"),
        ] {
            assert_eq!(body(src), expected);
        }
    }

    #[test]
    fn keeps_the_case_of_svg_names() {
        let html = body("<svg viewBox='0 0 1 1'><linearGradient/></svg>");
        assert!(html.contains("viewBox") && html.contains("linearGradient"));
    }

    #[test]
    fn fragments_do_not_touch_the_document() {
        let mut d = parse_document("<body><p>a</p>");
        let before = d.outer_html(ROOT);
        let f = parse_fragment(&mut d, "tr", "<td>1<td>2");
        assert_eq!(d.outer_html(f), "<td>1</td><td>2</td>");
        assert_eq!(d.outer_html(ROOT), before);
        let t = parse_fragment(&mut d, "div", "<template><b>x</b></template>");
        assert_eq!(d.outer_html(t), "<template><b>x</b></template>");
    }
}
