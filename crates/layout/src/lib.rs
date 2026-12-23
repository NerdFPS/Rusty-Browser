//! Layout engine: block, inline, float, flex, grid, table and positioned boxes.
//!
//! [`build_layout_tree`] turns the style tree into boxes and gives every box
//! its final position; `paint_tree` turns the boxes into paint commands.
//!
//! Started from Falco (MIT, github.com/poxk/Falco), file: src/layout/mod.rs;
//! the formatting algorithms were rewritten.

mod absolute;
mod build;
mod flex;
mod float;
mod grid;
mod inline;
pub mod media;
mod paint_tree;
mod svg;
mod table;

pub use inline::{Fragment, InlineBox, InlineContent, InlineItem, InlineStyle};
pub use lite_common::Rect;
pub use paint_tree::{char_at, paint_page, Caret, Hit, Painted, Scroller, SELECTED};

use css_style::style::{
    BorderEdges, BorderStyle, BoxSizing, Clear, ComputedStyle, Display, EdgeSizes, Float, Length,
    Overflow, Position, StyleTree,
};
use float::Floats;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// A laid-out box.
#[derive(Debug, Clone)]
pub struct LayoutBox {
    pub style: ComputedStyle,
    /// Border box, in page coordinates.
    pub bounds: Rect,
    pub content: BoxContent,
    /// Tag of the element; `None` for anonymous boxes.
    pub tag: Option<String>,
    pub attrs: core_dom::dom::Attrs,
    /// Identity of the element; 0 for anonymous boxes.
    pub uid: u32,
    /// List item marker, painted left of the first line.
    pub marker: Option<String>,
    /// How far the content was scrolled.
    pub scroll: (f32, f32),
    /// Memoized [`content_widths`]: nested shrink-to-fit boxes ask repeatedly.
    widths: Cell<Option<(f32, f32)>>,
    /// Width that the percentages in margin and padding were last added for.
    resolved_for: f32,
    /// Height of the containing block, if it does not depend on the content.
    base_height: Option<f32>,
    /// Border-box height decided by the container.
    forced_height: Option<f32>,
    /// Memoized natural size of an `<img>`; the inner `None` is "unknown".
    natural: Cell<Option<Option<(f32, f32)>>>,
}

#[derive(Debug, Clone)]
pub enum BoxContent {
    /// Children stack vertically.
    Block(Vec<LayoutBox>),
    Flex(Vec<LayoutBox>),
    Grid(Vec<LayoutBox>),
    /// Rows, each with `Table` content holding its cells; anything else
    /// (a caption) takes a full-width row.
    Table(Vec<LayoutBox>),
    /// Text and inline-level boxes, flowed into lines.
    Inline(InlineContent),
    /// An `<svg>` element, as XML.
    Svg(Rc<str>),
    Empty,
}

/// Pseudo tag of the box of the document itself.
const ROOT_TAG: &str = "#document";

/// Tallest page, in pixels: keeps page-controlled sizes inside the exact
/// integer range of `f32`.
const MAX_PAGE_HEIGHT: f32 = 16_000_000.0;

/// How far the content of scrolling boxes was moved, by element.
pub type Offsets = HashMap<u32, (f32, f32)>;

/// Build the boxes of a page and lay them out in a viewport of this width.
pub fn build_layout_tree(style_root: &StyleTree, viewport_width: f32) -> LayoutBox {
    let mut root = build::build_root(style_root);
    let mut floats = Floats::default();
    let viewport = Rect::new(0.0, 0.0, viewport_width, css_style::viewport().1);
    root.base_height = Some(viewport.height);
    layout_box(
        &mut root,
        0.0,
        0.0,
        viewport_width,
        Sizing::Fill,
        &mut floats,
    );
    absolute::position_children(&mut root, viewport, viewport);
    root
}

/// Move the content of the boxes that were scrolled.
pub fn apply_scroll(b: &mut LayoutBox, offsets: &Offsets) {
    if let Some((x, y)) = offsets.get(&b.uid).filter(|_| b.clips()) {
        let (max_x, max_y) = b.scroll_room();
        b.scroll = (x.clamp(0.0, max_x), y.clamp(0.0, max_y));
        let (dx, dy) = b.scroll;
        if let BoxContent::Inline(c) = &mut b.content {
            c.translate(-dx, -dy);
        }
        b.for_each_child_mut(&mut |c| c.translate(-dx, -dy));
    }
    b.for_each_child_mut(&mut |c| apply_scroll(c, offsets));
}

/// Height of the page: everything laid out counts, not only the root box.
pub fn page_height(root: &LayoutBox) -> f32 {
    root.extent().1.min(MAX_PAGE_HEIGHT)
}

/// Where an element is, for scripts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// Border box, before clipping: in the page, or in the window if `fixed`.
    pub rect: Rect,
    pub fixed: bool,
    /// Inside of the border.
    pub inner: Rect,
    /// How far the content was scrolled, and how much further it can be.
    pub scroll: (f32, f32),
    pub room: (f32, f32),
}

/// Places of all elements with a box or text.
pub fn collect_places(b: &LayoutBox, fixed: bool, out: &mut HashMap<u32, Placed>) {
    let fixed = fixed || b.style.position == Position::Fixed;
    let mut add = |uid: u32, p: Placed| {
        if uid == 0 {
            return;
        }
        out.entry(uid)
            .and_modify(|old| {
                let (a, r) = (old.rect, p.rect);
                let (x, y) = (a.x.min(r.x), a.y.min(r.y));
                let (w, h) = (a.right().max(r.right()) - x, a.bottom().max(r.bottom()) - y);
                old.rect = Rect::new(x, y, w, h);
                old.inner = old.rect;
            })
            .or_insert(p);
    };
    if b.tag.is_some() {
        let (r, w) = (b.bounds, border_widths(&b.style.border));
        add(
            b.uid,
            Placed {
                rect: r,
                fixed,
                inner: Rect::new(
                    r.x + w.left,
                    r.y + w.top,
                    r.width - w.left - w.right,
                    r.height - w.top - w.bottom,
                ),
                scroll: b.scroll,
                room: b.scroll_room(),
            },
        );
    }
    if let BoxContent::Inline(c) = &b.content {
        for f in &c.fragments {
            if let InlineItem::Text { style, .. } | InlineItem::Edge { style, .. } =
                &c.items[f.item as usize]
            {
                if style.uid != b.uid {
                    let rect = Rect::new(f.x, f.y, f.width, style.font_size * 1.15);
                    add(
                        style.uid,
                        Placed {
                            rect,
                            fixed,
                            inner: rect,
                            scroll: (0.0, 0.0),
                            room: (0.0, 0.0),
                        },
                    );
                }
            }
        }
    }
    b.for_each_child(&mut |c| collect_places(c, fixed, out));
}

/// How a box gets its width when CSS does not set one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Sizing {
    /// As wide as the containing block.
    Fill,
    /// As wide as the content, up to the available width.
    Shrink,
    /// This border-box width, whatever CSS says (decided by flex or table).
    Exact(f32),
}

impl LayoutBox {
    pub(crate) fn for_each_child<'a>(&'a self, f: &mut dyn FnMut(&'a LayoutBox)) {
        match &self.content {
            BoxContent::Block(c)
            | BoxContent::Flex(c)
            | BoxContent::Grid(c)
            | BoxContent::Table(c) => c.iter().for_each(f),
            BoxContent::Inline(c) => c.items.iter().for_each(|i| {
                if let InlineItem::Atom(b) = i {
                    f(b);
                }
            }),
            BoxContent::Svg(_) | BoxContent::Empty => {}
        }
    }

    pub(crate) fn for_each_child_mut(&mut self, f: &mut dyn FnMut(&mut LayoutBox)) {
        match &mut self.content {
            BoxContent::Block(c)
            | BoxContent::Flex(c)
            | BoxContent::Grid(c)
            | BoxContent::Table(c) => c.iter_mut().for_each(f),
            BoxContent::Inline(c) => c.items.iter_mut().for_each(|i| {
                if let InlineItem::Atom(b) = i {
                    f(b);
                }
            }),
            BoxContent::Svg(_) | BoxContent::Empty => {}
        }
    }

    /// Content outside of the box is not shown.
    pub(crate) fn clips(&self) -> bool {
        self.style.overflow != Overflow::Visible
    }

    /// Bottom right corner of everything that can be seen of the box.
    pub(crate) fn extent(&self) -> (f32, f32) {
        let mut max = (self.bounds.right(), self.bounds.bottom());
        if !self.clips() {
            self.content_extent(&mut max, false);
        }
        max
    }

    /// `margins`: include the ones below the children.
    fn content_extent(&self, max: &mut (f32, f32), margins: bool) {
        if let BoxContent::Inline(c) = &self.content {
            for f in &c.fragments {
                max.0 = max.0.max(f.x + f.width);
            }
            max.1 = max.1.max(c.bottom);
        }
        self.for_each_child(&mut |c| {
            if c.style.position != Position::Fixed {
                let (x, y) = c.extent();
                let m = if c.is_absolute() || !margins {
                    0.0
                } else {
                    c.style.margin.bottom.max(0.0)
                };
                *max = (max.0.max(x), max.1.max(y + m));
            }
        });
    }

    /// How far the content can be scrolled. Only valid before it is.
    pub(crate) fn scroll_room(&self) -> (f32, f32) {
        let (b, p) = (border_widths(&self.style.border), self.style.padding);
        let (right, bottom) = (
            self.bounds.right() - b.right,
            self.bounds.bottom() - b.bottom,
        );
        let mut max = (f32::MIN, f32::MIN);
        self.content_extent(&mut max, true);
        (
            (max.0 - right).max(0.0),
            (max.1 + p.bottom - bottom).max(0.0),
        )
    }

    /// Take over the percentages of margin and padding, now that the width
    /// of the container is known.
    pub(crate) fn resolve_edges(&mut self, width: f32) {
        let by = (width - self.resolved_for) / 100.0;
        self.resolved_for = width;
        let s = &mut self.style;
        for (edges, percent) in [
            (&mut s.margin, s.margin_percent),
            (&mut s.padding, s.padding_percent),
        ] {
            edges.left += percent.left * by;
            edges.right += percent.right * by;
            edges.top += percent.top * by;
            edges.bottom += percent.bottom * by;
        }
    }

    /// Prepare the children for a content area of this size.
    pub(crate) fn resolve_children(&mut self, width: f32, height: Option<f32>) {
        self.for_each_child_mut(&mut |c| {
            c.resolve_edges(width);
            c.base_height = height;
        });
    }

    /// Lay out again, at the same place and width, with this border-box
    /// height. Nothing to do if no child depends on it.
    pub(crate) fn stretch(&mut self, height: f32) {
        thread_local! {
            /// Each level can double the work of the ones inside it.
            static NESTING: Cell<u32> = const { Cell::new(0) };
        }
        let mut depends = matches!(self.content, BoxContent::Flex(_) | BoxContent::Grid(_));
        self.for_each_child(&mut |c| {
            let percent = |l| matches!(l, Some(Length::Percent(_) | Length::Calc(_)));
            depends |= percent(c.style.height) || percent(c.style.min_height);
        });
        let nesting = NESTING.get();
        if (height - self.bounds.height).abs() < 0.01 || !depends || nesting >= 3 {
            self.bounds.height = height;
            return;
        }
        NESTING.set(nesting + 1);
        let old = self.forced_height.replace(height);
        let (x, y, w) = (self.bounds.x, self.bounds.y, self.bounds.width);
        let left = x - self.style.margin.left;
        layout_box(self, left, y, w, Sizing::Exact(w), &mut Floats::default());
        self.forced_height = old;
        NESTING.set(nesting);
    }

    /// Move the box and everything in it.
    pub(crate) fn translate(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.bounds.x += dx;
        self.bounds.y += dy;
        if let BoxContent::Inline(c) = &mut self.content {
            c.translate(dx, dy);
        }
        self.for_each_child_mut(&mut |c| c.translate(dx, dy));
    }

    /// Padding + border.
    pub(crate) fn edges(&self) -> EdgeSizes {
        let (p, b) = (self.style.padding, border_widths(&self.style.border));
        EdgeSizes {
            left: p.left + b.left,
            right: p.right + b.right,
            top: p.top + b.top,
            bottom: p.bottom + b.bottom,
        }
    }

    pub(crate) fn is_floating(&self) -> bool {
        self.style.float != Float::None && !self.is_absolute()
    }

    pub(crate) fn is_absolute(&self) -> bool {
        matches!(self.style.position, Position::Absolute | Position::Fixed)
    }

    /// First (`last = false`) or last text baseline inside the box.
    pub(crate) fn baseline(&self, last: bool) -> Option<f32> {
        match &self.content {
            BoxContent::Inline(c) => {
                if last {
                    c.last_baseline
                } else {
                    c.first_baseline
                }
            }
            BoxContent::Block(c)
            | BoxContent::Flex(c)
            | BoxContent::Grid(c)
            | BoxContent::Table(c) => {
                if last {
                    c.iter().rev().find_map(|c| c.baseline(true))
                } else {
                    c.iter().find_map(|c| c.baseline(false))
                }
            }
            _ => None,
        }
    }

    /// Holds only floats and absolutely positioned boxes: no line, no height.
    fn is_out_of_flow_only(&self) -> bool {
        matches!(&self.content, BoxContent::Inline(c) if self.tag.is_none() && !c.has_flow_content())
    }

    /// Floats inside and outside do not see each other, and margins of the
    /// children stay inside.
    fn is_formatting_root(&self) -> bool {
        self.clips()
            || self.is_floating()
            || self.is_absolute()
            || matches!(self.tag.as_deref(), Some("html" | ROOT_TAG))
            || !matches!(self.style.display, Display::Block)
    }

    fn joins_top_margin(&self) -> bool {
        matches!(self.content, BoxContent::Block(_))
            && self.edges().top == 0.0
            && !self.is_formatting_root()
    }

    fn joins_bottom_margin(&self) -> bool {
        matches!(self.content, BoxContent::Block(_))
            && self.edges().bottom == 0.0
            && !self.is_formatting_root()
            && matches!(self.style.height, None | Some(Length::Auto))
            && self.forced_height.is_none()
    }

    /// Top margin, joined with the ones of its first descendants.
    pub(crate) fn top_margin(&self) -> f32 {
        fn at(b: &LayoutBox, depth: u32) -> f32 {
            let own = b.style.margin.top;
            if depth == 0 || !b.joins_top_margin() {
                return own;
            }
            let BoxContent::Block(children) = &b.content else {
                return own;
            };
            match children.iter().find(|c| !c.is_out_of_flow_only()) {
                Some(first) => collapse(own, at(first, depth - 1)),
                None => own,
            }
        }
        at(self, 32)
    }
}

/// Collapsed size of two adjoining vertical margins.
fn collapse(a: f32, b: f32) -> f32 {
    a.max(b).max(0.0) + a.min(b).min(0.0)
}

pub(crate) fn border_widths(b: &BorderEdges) -> EdgeSizes {
    let width = |e: &css_style::style::BorderEdge| {
        if e.style == BorderStyle::None {
            0.0
        } else {
            e.width
        }
    };
    EdgeSizes {
        left: width(&b.left),
        right: width(&b.right),
        top: width(&b.top),
        bottom: width(&b.bottom),
    }
}

/// `None` for `auto`, and for percentages of an unknown (`None`) base.
pub(crate) fn resolve(len: Option<Length>, base: Option<f32>) -> Option<f32> {
    let v = match len? {
        Length::Auto | Length::FitContent => return None,
        Length::Px(v) => v,
        Length::Percent(p) => base? * p / 100.0,
        Length::Calc(l) => match base {
            Some(base) => l.at(base),
            None => l.constant()?,
        },
    };
    v.is_finite().then_some(v)
}

/// A property the cascade keeps as text, in pixels.
pub(crate) fn stored_px(style: &ComputedStyle, name: &str) -> Option<f32> {
    let v = style.property_store.get(name)?;
    let v = v.split_ascii_whitespace().next()?;
    v.trim_end_matches("px")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

/// Border-box width set by CSS (`width`), before `min-width`/`max-width`.
pub(crate) fn css_width(b: &LayoutBox, avail: Option<f32>) -> Option<f32> {
    let w = resolve(b.style.width, avail)?;
    Some(outer_from_css(b, w, true))
}

fn outer_from_css(b: &LayoutBox, size: f32, horizontal: bool) -> f32 {
    let e = b.edges();
    let edges = if horizontal {
        e.left + e.right
    } else {
        e.top + e.bottom
    };
    // Table and cell widths in HTML include the border.
    let border_box = b.style.box_sizing == BoxSizing::BorderBox
        || matches!(b.style.display, Display::Table | Display::TableCell);
    if border_box {
        size.max(edges)
    } else {
        size.max(0.0) + edges
    }
}

/// Apply `min-width`/`max-width` to a border-box width.
pub(crate) fn clamp_width(b: &LayoutBox, w: f32, avail: Option<f32>) -> f32 {
    let limit = |l| resolve(l, avail).map(|v| outer_from_css(b, v, true));
    let w = limit(b.style.max_width).map_or(w, |max| w.min(max));
    limit(b.style.min_width).map_or(w, |min| w.max(min))
}

/// Narrowest and widest useful border-box widths of a box.
pub(crate) fn content_widths(b: &LayoutBox) -> (f32, f32) {
    if let Some(w) = b.widths.get() {
        return w;
    }
    let widths = if let Some((w, _)) = replaced_size(b, None, None) {
        // An image that follows its container can become as narrow as it.
        let fluid = matches!(b.style.width, Some(Length::Percent(_)))
            || matches!(b.style.max_width, Some(Length::Percent(_)));
        (if fluid { 0.0 } else { w }, w)
    } else {
        let (mut min, mut max) = automatic_widths(b);
        if let Some(w) = css_width(b, None) {
            let table = matches!(b.content, BoxContent::Table(_));
            max = if table { w.max(min) } else { w };
            min = max;
        }
        (clamp_width(b, min, None), clamp_width(b, max, None))
    };
    b.widths.set(Some(widths));
    widths
}

/// [`content_widths`] as if CSS did not limit the width.
fn automatic_widths(b: &LayoutBox) -> (f32, f32) {
    let (min, max) = match &b.content {
        BoxContent::Inline(c) => c.widths(),
        BoxContent::Block(children) => widest(children),
        BoxContent::Flex(children) => flex::widths(children, &b.style),
        BoxContent::Grid(children) => grid::widths(children, &b.style),
        BoxContent::Table(rows) => table::widths(rows, &b.style, &b.attrs),
        BoxContent::Svg(_) | BoxContent::Empty => (0.0, 0.0),
    };
    let e = b.edges();
    (min + e.left + e.right, max + e.left + e.right)
}

/// [`content_widths`] plus horizontal margins; nothing if out of flow.
pub(crate) fn outer_widths(b: &LayoutBox) -> (f32, f32) {
    if b.is_absolute() {
        return (0.0, 0.0);
    }
    let (min, max) = content_widths(b);
    let m = b.style.margin.left + b.style.margin.right;
    (min + m, max + m)
}

fn widest(children: &[LayoutBox]) -> (f32, f32) {
    children
        .iter()
        .map(outer_widths)
        .fold((0.0, 0.0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
}

/// Border-box size of images and other boxes whose content has its own size.
/// `forced`: border-box width decided by the container.
pub(crate) fn replaced_size(
    b: &LayoutBox,
    avail: Option<f32>,
    forced: Option<f32>,
) -> Option<(f32, f32)> {
    let e = b.edges();
    let (ew, eh) = (e.left + e.right, e.top + e.bottom);
    let tag = b.tag.as_deref()?;
    let natural = match tag {
        "img" => paint_tree::natural_image_size(b),
        "svg" => svg_size(
            b,
            avail.map(|a| a - b.style.margin.left - b.style.margin.right - ew),
        ),
        "video" => Some((480.0, 270.0)),
        "audio" => Some((300.0, 40.0)),
        _ => return None,
    };
    let css_w = forced
        .map(|w| (w - ew).max(0.0))
        .or_else(|| css_width(b, avail).map(|w| w - ew));
    let css_h = css_height(b).map(|h| h - eh);
    // The ratio of the width/height attributes is known before the image is.
    let attr = |name: &str| {
        b.attrs
            .get(name)
            .and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok())
            .filter(|v| *v > 0.0)
    };
    let ratio = natural
        .or_else(|| Some((attr("width")?, attr("height")?)))
        .filter(|(w, h)| *w > 0.0 && *h > 0.0)
        .map(|(w, h)| h / w);
    let ratio = match b.style.aspect_ratio {
        Some(r) => Some(1.0 / r),
        None => ratio,
    };
    let unknown = || paint_tree::placeholder_size(b);
    let (mut w, mut h) = match (css_w, css_h) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, ratio.map_or_else(|| unknown().1, |r| w * r)),
        (None, Some(h)) => (ratio.map_or_else(|| unknown().0, |r| h / r), h),
        (None, None) => natural.unwrap_or_else(unknown),
    };
    if forced.is_none() {
        let limited = clamp_width(b, w + ew, avail) - ew;
        if limited != w {
            if let (None, Some(r)) = (css_h, ratio) {
                h = limited * r;
            }
            w = limited;
        }
        let limited = clamp_height(b, h + eh) - eh;
        if limited != h {
            if let (None, Some(r)) = (css_w, ratio) {
                w = clamp_width(b, limited / r + ew, avail) - ew;
            }
            h = limited;
        }
    }
    Some((w.max(0.0) + ew, h.max(0.0) + eh))
}

/// Default size of an inline SVG: its `viewBox`, as wide as possible.
fn svg_size(b: &LayoutBox, avail: Option<f32>) -> Option<(f32, f32)> {
    let number = |v: &str| v.parse::<f32>().ok().filter(|v| *v > 0.0);
    let view = b.attrs.get("viewBox").and_then(|v| {
        let mut parts = v.split([' ', ',']).filter(|p| !p.is_empty()).skip(2);
        Some((number(parts.next()?)?, number(parts.next()?)?))
    });
    Some(match view {
        Some((w, h)) => {
            let width = avail.unwrap_or(300.0).max(0.0);
            (width, width * h / w)
        }
        None => (300.0, 150.0),
    })
}

/// Border-box height set by CSS, before `min-height`/`max-height`.
pub(crate) fn css_height(b: &LayoutBox) -> Option<f32> {
    resolve(b.style.height, b.base_height).map(|h| outer_from_css(b, h, false))
}

/// Apply `min-height`/`max-height` to a border-box height.
pub(crate) fn clamp_height(b: &LayoutBox, h: f32) -> f32 {
    let limit = |l| resolve(l, b.base_height).map(|v| outer_from_css(b, v, false));
    let h = limit(b.style.max_height).map_or(h, |max| h.min(max));
    limit(b.style.min_height).map_or(h, |min| h.max(min))
}

/// Lay out `b` with the left edge of its margin box at `x` and the top of its
/// *border* box at `y`. Returns its bottom margin, joined with the ones of its
/// last descendants.
pub(crate) fn layout_box(
    b: &mut LayoutBox,
    x: f32,
    y: f32,
    avail: f32,
    sizing: Sizing,
    floats: &mut Floats,
) -> f32 {
    let margin = b.style.margin;
    let e = b.edges();
    let room = avail - margin.left - margin.right;
    b.bounds.y = y;

    let forced = match sizing {
        Sizing::Exact(w) => Some(w),
        _ => None,
    };
    let replaced = replaced_size(b, Some(avail), forced);
    let width = match (replaced, sizing) {
        (Some((w, _)), _) => w,
        (None, Sizing::Exact(w)) => w,
        (None, _) => {
            let from_height = || Some(css_height(b)? * b.style.aspect_ratio?);
            let own = css_width(b, Some(avail)).or_else(|| {
                let shrinks = sizing == Sizing::Shrink;
                shrinks.then(from_height).flatten()
            });
            let w = own.unwrap_or_else(|| {
                // A table is never wider than its content needs.
                if sizing == Sizing::Shrink
                    || matches!(b.content, BoxContent::Table(_))
                    || matches!(b.style.width, Some(Length::FitContent))
                {
                    let (min, max) = content_widths(b);
                    room.min(max.ceil()).max(min)
                } else {
                    room
                }
            });
            let w = clamp_width(b, w, Some(avail));
            if matches!(b.content, BoxContent::Table(_)) {
                w.max(content_widths(b).0)
            } else {
                w
            }
        }
    }
    .max(e.left + e.right);
    b.bounds.width = width;
    b.bounds.x = x + margin.left;
    if sizing == Sizing::Fill {
        let free = (room - width).max(0.0);
        b.bounds.x += match (b.style.margin_left_auto, b.style.margin_right_auto) {
            (true, true) => free / 2.0,
            (true, false) => free,
            _ => 0.0,
        };
    }
    if let Some((_, h)) = replaced {
        b.bounds.height = h;
        return margin.bottom;
    }

    let edges = e.top + e.bottom;
    let definite_height = b
        .forced_height
        .or_else(|| css_height(b).map(|h| clamp_height(b, h)))
        .or_else(|| Some(clamp_height(b, width / b.style.aspect_ratio?)))
        .map(|h| (h - edges).max(0.0));
    let min_height = clamp_height(b, 0.0) - edges;

    let area = Rect::new(
        b.bounds.x + e.left,
        y + e.top,
        width - e.left - e.right,
        definite_height.unwrap_or(0.0),
    );
    b.resolve_children(area.width, definite_height);
    let isolated = b.is_formatting_root() || sizing != Sizing::Fill;
    let mut own_floats = Floats::default();
    let inner_floats = if isolated { &mut own_floats } else { floats };

    let (join_top, join_bottom) = (b.joins_top_margin(), b.joins_bottom_margin());
    let mut bottom_margin = margin.bottom;
    let mut height = match &mut b.content {
        BoxContent::Block(children) => {
            let (height, last_margin) =
                layout_children(children, area, join_top && !isolated, inner_floats);
            if join_bottom && !isolated {
                bottom_margin = collapse(bottom_margin, last_margin);
                height
            } else {
                height + last_margin.max(0.0)
            }
        }
        BoxContent::Inline(c) => {
            let indent = b.style.text_indent.at(area.width);
            c.layout(b.style.text_align, indent, area, inner_floats)
        }
        BoxContent::Flex(children) => {
            let target = definite_height.or((min_height > 0.0).then_some(min_height));
            flex::layout(children, &b.style, area, target)
        }
        BoxContent::Grid(children) => grid::layout(children, &b.style, area, definite_height),
        BoxContent::Table(rows) => table::layout(rows, &b.style, &b.attrs, area),
        BoxContent::Svg(_) | BoxContent::Empty => 0.0,
    };
    if isolated {
        height = height.max(own_floats.bottom() - area.y);
    }
    let lines = b.style.property_store.get("-webkit-line-clamp");
    if let Some(n) = lines.and_then(|n| n.parse::<f32>().ok()) {
        height = height.min(n * b.style.line_px());
    }
    let mut total = match definite_height {
        Some(h) => h + edges,
        None => clamp_height(b, height.max(0.0) + edges),
    };
    if matches!(b.content, BoxContent::Table(_)) {
        total = total.max(height + edges);
    }
    b.bounds.height = total;
    if matches!(b.tag.as_deref(), Some("button" | "input" | "select")) {
        // The label is in the middle.
        let dy = ((total - edges - height) / 2.0).max(0.0);
        if let BoxContent::Inline(c) = &mut b.content {
            c.translate(0.0, dy);
        }
        b.for_each_child_mut(&mut |c| c.translate(0.0, dy));
    }
    bottom_margin
}

/// Stack block-level children. Returns the height used, without the margin
/// after the last child, and that margin.
fn layout_children(
    children: &mut [LayoutBox],
    area: Rect,
    join_top: bool,
    floats: &mut Floats,
) -> (f32, f32) {
    let mut y = area.y;
    let mut margin = 0.0;
    let mut first = true;
    for child in children {
        if child.is_out_of_flow_only() {
            layout_box(child, area.x, y + margin, area.width, Sizing::Fill, floats);
            continue;
        }
        let gap = if first && join_top {
            0.0
        } else {
            collapse(margin, child.top_margin())
        };
        let mut top = y + gap;
        if child.style.clear != Clear::None {
            top = top.max(floats.clear(child.style.clear));
        }
        let (mut x, mut width) = (area.x, area.width);
        if child.is_formatting_root() {
            // Such a box does not flow around floats: it sits beside them.
            let need = css_width(child, Some(width)).unwrap_or(1.0).min(width);
            top = floats.fit(top, area.x, area.right(), need);
            let (left, right) = floats.interval(top, area.x, area.right());
            (x, width) = (left, right - left);
        }
        margin = layout_box(child, x, top, width, Sizing::Fill, floats);
        y = child.bounds.bottom();
        first = false;
    }
    (y - area.y, margin)
}
