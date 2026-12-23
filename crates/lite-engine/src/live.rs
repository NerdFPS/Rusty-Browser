//! Selectors and computed styles on the live document, for scripts.

use crate::Page;
use core_dom::document::{Document, Id, Kind};
use css_style::css::{self, Color, ElementLike, PseudoElement, Selector};
use css_style::style::{element_style, ComputedStyle, Length};

/// An element of the live document.
#[derive(Clone, Copy)]
pub(crate) struct Live<'a> {
    pub document: &'a Document,
    pub id: Id,
}

impl PartialEq for Live<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Live<'_> {
    fn element(&self, id: Option<Id>, step: impl Fn(Id) -> Option<Id>) -> Option<Self> {
        std::iter::successors(id, |n| step(*n))
            .find(|n| self.document.element(*n).is_some())
            .map(|id| Self { id, ..*self })
    }
}

impl ElementLike for Live<'_> {
    fn tag(&self) -> &str {
        self.document.tag(self.id)
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.document.attr(self.id, name)
    }
    fn parent(&self) -> Option<Self> {
        self.element(self.document.parent(self.id), |_| None)
    }
    fn previous(&self) -> Option<Self> {
        let d = self.document;
        self.element(d.previous(self.id), |n| d.previous(n))
    }
    fn next(&self) -> Option<Self> {
        let d = self.document;
        self.element(d.next(self.id), |n| d.next(n))
    }
    fn first_child(&self) -> Option<Self> {
        let d = self.document;
        self.element(d.first_child(self.id), |n| d.next(n))
    }
    fn is_empty(&self) -> bool {
        self.document
            .children(self.id)
            .all(|c| match self.document.kind(c) {
                Kind::Element(_) => false,
                Kind::Text(t) => t.is_empty(),
                _ => true,
            })
    }
    fn state(&self) -> u8 {
        self.document.element(self.id).map_or(0, |e| e.state)
    }
    fn host(&self) -> Option<Self> {
        let root = self.document.parent(self.id)?;
        self.element(self.document.host(root), |_| None)
    }
    fn slot(&self) -> Option<Self> {
        self.element(self.document.assigned_slot(self.id), |_| None)
    }
    fn scope(&self) -> u32 {
        let d = self.document;
        d.host(d.root_of(self.id)).unwrap_or(0)
    }
    fn shadow(&self) -> Option<u32> {
        self.document.shadow(self.id).map(|_| self.id)
    }
}

pub fn matches(document: &Document, id: Id, selectors: &[Selector]) -> bool {
    let e = Live { document, id };
    document.element(id).is_some()
        && selectors
            .iter()
            .any(|s| s.pseudo.is_none() && css::matches(s, e))
}

/// Descendants of `root` that match, in document order.
pub fn query(document: &Document, root: Id, selectors: &[Selector], first: bool) -> Vec<Id> {
    let found = document
        .descendants(root)
        .filter(|n| matches(document, *n, selectors));
    found.take(if first { 1 } else { usize::MAX }).collect()
}

pub fn closest(document: &Document, id: Id, selectors: &[Selector]) -> Option<Id> {
    document
        .ancestors(id)
        .find(|n| matches(document, *n, selectors))
}

/// `InlineBlock` to `inline-block`.
fn keyword(value: impl std::fmt::Debug) -> String {
    let mut out = String::new();
    for c in format!("{value:?}").chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn px(v: f32) -> String {
    format!("{}px", (v * 1000.0).round() / 1000.0)
}

fn color(c: Color) -> String {
    let Color { r, g, b, a } = c;
    if a == 255 {
        return format!("rgb({r}, {g}, {b})");
    }
    let alpha = (f32::from(a) / 255.0 * 1000.0).round() / 1000.0;
    format!("rgba({r}, {g}, {b}, {alpha})")
}

impl Page {
    /// Computed style of an element or of its generated content.
    pub fn computed(&mut self, id: Id, pseudo: Option<PseudoElement>) -> Option<ComputedStyle> {
        self.style_sheets();
        let (w, h) = self.viewport;
        css_style::set_viewport(w as f32, h as f32);
        let d = &self.document;
        let mut chain: Vec<Id> = d.path(id).filter(|n| d.element(*n).is_some()).collect();
        chain.reverse();
        let mut style = ComputedStyle::default();
        for id in &chain {
            let e = Live {
                document: d,
                id: *id,
            };
            style = element_style(e, d.element(*id)?, &style, &self.styles, None);
        }
        if pseudo.is_some() {
            let e = Live { document: d, id };
            style = element_style(e, d.element(id)?, &style, &self.styles, pseudo);
        }
        Some(style)
    }

    /// `getComputedStyle(...)[name]`, as text.
    pub fn computed_value(&mut self, id: Id, name: &str, pseudo: Option<PseudoElement>) -> String {
        if !self.document.is_connected(id) {
            return String::new();
        }
        let Some(s) = self.computed(id, pseudo) else {
            return String::new();
        };
        if name.starts_with("--") {
            return s.custom_properties.get(name).cloned().unwrap_or_default();
        }
        let hidden = keyword(s.display) == "none";
        let length = |l: Option<Length>, none: &str| match l {
            Some(Length::Px(v)) => px(v),
            Some(Length::Percent(p)) => format!("{p}%"),
            _ => none.to_string(),
        };
        let b = &s.border;
        let side = |name: &str| match name {
            "top" => (s.margin.top, s.padding.top, b.top),
            "right" => (s.margin.right, s.padding.right, b.right),
            "bottom" => (s.margin.bottom, s.padding.bottom, b.bottom),
            _ => (s.margin.left, s.padding.left, b.left),
        };
        let four = |v: [String; 4]| {
            if v.iter().all(|x| *x == v[0]) {
                v[0].clone()
            } else {
                v.join(" ")
            }
        };
        let sides = ["top", "right", "bottom", "left"];
        let width = |e: css_style::style::BorderEdge| match keyword(e.style).as_str() {
            "none" => px(0.0),
            _ => px(e.width),
        };
        match name {
            "width" | "height" => {
                let own = if name == "width" { s.width } else { s.height };
                match self.place(id).filter(|_| pseudo.is_none() && !hidden) {
                    Some(p) => {
                        let content = keyword(s.box_sizing) == "content-box";
                        px(match (name, content) {
                            ("width", true) => p.inner.width - s.padding.left - s.padding.right,
                            ("width", false) => p.rect.width,
                            (_, true) => p.inner.height - s.padding.top - s.padding.bottom,
                            (_, false) => p.rect.height,
                        }
                        .max(0.0))
                    }
                    None => length(own, "auto"),
                }
            }
            "display" => keyword(s.display),
            "position" => keyword(s.position),
            "visibility" => keyword(s.visibility),
            "float" | "css-float" => keyword(s.float),
            "clear" => keyword(s.clear),
            "color" => color(s.color),
            "background-color" => color(s.background_color),
            "background-image" => match &s.background_image {
                Some(css_style::style::BackgroundImage::Url(u)) => format!("url(\"{u}\")"),
                Some(_) => "linear-gradient()".into(),
                None => "none".into(),
            },
            "font-size" => px(s.font_size),
            "font-weight" => s.font_weight.to_string(),
            "font-style" => keyword(s.font_style),
            "font-family" => s.font_family.to_string(),
            "line-height" => px(s.line_px()),
            "text-align" => keyword(s.text_align),
            "text-transform" => keyword(s.text_transform),
            "text-decoration" | "text-decoration-line" => keyword(s.text_decoration),
            "white-space" => match keyword(s.white_space).as_str() {
                "pre" => "pre".into(),
                other => other.to_string(),
            },
            "letter-spacing" if s.letter_spacing == 0.0 => "normal".into(),
            "letter-spacing" => px(s.letter_spacing),
            "opacity" => s.opacity.to_string(),
            "z-index" => s.z_index.map_or("auto".into(), |z| z.to_string()),
            "overflow" | "overflow-x" | "overflow-y" => keyword(s.overflow),
            "cursor" => keyword(s.cursor),
            "pointer-events" => if s.click_through { "none" } else { "auto" }.into(),
            "box-sizing" => keyword(s.box_sizing),
            "content" => match &s.content {
                Some(c) => format!("\"{c}\""),
                None => if pseudo.is_some() { "none" } else { "normal" }.into(),
            },
            "top" => length(s.top, "auto"),
            "right" => length(s.right, "auto"),
            "bottom" => length(s.bottom, "auto"),
            "left" => length(s.left, "auto"),
            "min-width" => length(s.min_width, "0px"),
            "min-height" => length(s.min_height, "0px"),
            "max-width" => length(s.max_width, "none"),
            "max-height" => length(s.max_height, "none"),
            "flex-direction" => keyword(s.flex_direction),
            "flex-wrap" => keyword(s.flex_wrap),
            "flex-grow" => s.flex_grow.to_string(),
            "flex-shrink" => s.flex_shrink.to_string(),
            "justify-content" => keyword(s.justify_content),
            "align-items" => keyword(s.align_items),
            "row-gap" => px(s.row_gap),
            "column-gap" => px(s.column_gap),
            "order" => s.order.to_string(),
            "margin" => four(sides.map(|n| px(side(n).0))),
            "padding" => four(sides.map(|n| px(side(n).1))),
            "border-width" => four(sides.map(|n| width(side(n).2))),
            "border-radius" => px(s.border_radius.top_left),
            "transform" => match s.translate {
                Some((x, y)) => {
                    let (x, y) = (x.constant().unwrap_or(0.0), y.constant().unwrap_or(0.0));
                    format!("matrix(1, 0, 0, 1, {x}, {y})")
                }
                None => "none".into(),
            },
            "transition-duration"
            | "animation-duration"
            | "transition-delay"
            | "animation-delay" => "0s".into(),
            "animation-name" => "none".into(),
            _ => {
                let parts: Vec<&str> = name.split('-').collect();
                match parts[..] {
                    ["margin", at] => px(side(at).0),
                    ["padding", at] => px(side(at).1),
                    ["border", at, "width"] => width(side(at).2),
                    ["border", at, "color"] => color(side(at).2.color),
                    ["border", at, "style"] => keyword(side(at).2.style),
                    _ => s.property_store.get(name).cloned().unwrap_or_default(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_dom::document::ROOT;

    #[test]
    fn queries_and_computed_values() {
        let mut p = Page::from_html(
            "<style>.a b{color:red;--x: 1px} div{display:flex;padding:2px 3px}</style>\
             <div class=a style='width:100px'><i></i><b id=t>x</b></div><b>y</b>",
            "http://h/",
            (800, 600),
        );
        let s = css::parse_selectors(".a > b:last-child, i").unwrap();
        let found = query(&p.document, ROOT, &s, false);
        assert_eq!(found.len(), 2);
        let b = p.document.by_id("t").unwrap();
        assert_eq!(found[1], b);
        let div = p.document.parent(b).unwrap();
        assert_eq!(p.computed_value(b, "color", None), "rgb(255, 0, 0)");
        assert_eq!(p.computed_value(b, "--x", None), "1px");
        assert_eq!(p.computed_value(div, "display", None), "flex");
        assert_eq!(p.computed_value(div, "padding-left", None), "3px");
        assert_eq!(p.computed_value(div, "width", None), "100px");
        assert_eq!(p.place(div).unwrap().rect.width, 106.0);
        let any = css::parse_selectors("div").unwrap();
        assert_eq!(closest(&p.document, b, &any), Some(div));
    }
}
