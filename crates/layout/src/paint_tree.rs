//! Boxes to paint commands, and to the areas that react to the pointer.
//!
//! Images and media started from Falco (MIT, github.com/poxk/Falco), file:
//! src/layout/mod.rs.

use crate::inline::{InlineContent, InlineItem, InlineStyle, ASCENT};
use crate::{border_widths, BoxContent, LayoutBox, Rect};
use css_style::css::{Color, Linear};
use css_style::style::{
    BackgroundImage, BackgroundSize, BorderEdge, BorderEdges, BorderRadius, BorderStyle,
    CursorType, EdgeSizes, Mask, ObjectFit, Overflow, Position, Visibility,
};
use paint::paint::{FontChoice, FontRasterizer, ImageSource, PaintCommand};
use std::rc::Rc;

/// Size of the alternative text of an image.
const ALT_SIZE: f32 = 12.0;
/// Space between a list marker and its item.
const MARKER_GAP: f32 = 8.0;
/// Width of the bar of a scrolling box.
const SCROLLBAR: f32 = 7.0;

/// Area of an element that can be pointed at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub rect: Rect,
    pub uid: u32,
    pub cursor: CursorType,
}

/// A box whose content is larger than it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroller {
    pub uid: u32,
    /// The part of it that can be seen.
    pub rect: Rect,
    pub at: (f32, f32),
    pub max: (f32, f32),
}

/// The text field being edited, and the position in its value, in characters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caret {
    pub uid: u32,
    pub at: usize,
    /// Other end of the selected text; the same as `at` if there is none.
    pub anchor: usize,
}

/// One surface of the page. Everything is in paint order: last is on top.
#[derive(Debug, Default, PartialEq)]
pub struct Painted {
    pub commands: Vec<PaintCommand>,
    pub hits: Vec<Hit>,
    pub scrollers: Vec<Scroller>,
}

/// Paint the page itself, and the boxes fixed to the window (in coordinates
/// of the window).
pub fn paint_page(root: &LayoutBox, caret: Option<Caret>) -> (Painted, Painted) {
    let mut p = Painter {
        out: Painted::default(),
        clip: None,
        fixed: Vec::new(),
        caret,
        in_window: false,
    };
    if let Some(color) = canvas_background(root) {
        // Larger than any page: the area below a short one has it too.
        p.out.commands.push(PaintCommand::Rect {
            x: 0.0,
            y: 0.0,
            w: 1e8,
            h: 1e8,
            color,
        });
    }
    p.context(root);
    let page = std::mem::take(&mut p.out);
    p.in_window = true;
    p.fixed.sort_by_key(|b| b.style.z_index.unwrap_or(0));
    for b in std::mem::take(&mut p.fixed) {
        p.context(b);
    }
    (page, p.out)
}

/// The background of `<html>`, or else of `<body>`, covers the whole window.
fn canvas_background(root: &LayoutBox) -> Option<Color> {
    let color = |b: &LayoutBox| Some(b.style.background_color).filter(|c| c.a > 0);
    let find = |b: &LayoutBox, tag: &str| -> Option<Color> {
        let mut found = None;
        b.for_each_child(&mut |c| {
            if c.tag.as_deref() == Some(tag) {
                found = found.or(color(c));
            }
        });
        found
    };
    let mut body = find(root, "body");
    root.for_each_child(&mut |c| {
        if c.tag.as_deref() == Some("html") {
            body = body.or(find(c, "body"));
        }
    });
    find(root, "html").or(body)
}

/// Boxes that are painted later than the text and boxes around them.
#[derive(Default)]
struct Deferred<'a> {
    floats: Vec<&'a LayoutBox>,
    positioned: Vec<&'a LayoutBox>,
    /// Fixed boxes inside another one, which does not clip them.
    fixed: Vec<&'a LayoutBox>,
}

struct Painter<'a> {
    out: Painted,
    clip: Option<Rect>,
    fixed: Vec<&'a LayoutBox>,
    caret: Option<Caret>,
    /// The fixed boxes are being painted, not the page.
    in_window: bool,
}

/// Painted as a whole, above the boxes around it.
fn is_layer(b: &LayoutBox) -> bool {
    b.style.position != Position::Static || b.style.opacity < 1.0 || b.style.translate.is_some()
}

impl<'a> Painter<'a> {
    fn push(&mut self, command: PaintCommand) {
        self.out.commands.push(command);
    }

    fn hit(&mut self, rect: Rect, uid: u32, cursor: CursorType) {
        let rect = self.clip.map_or(rect, |c| c.intersect(&rect));
        if uid != 0 && rect.width > 0.0 && rect.height > 0.0 {
            self.out.hits.push(Hit { rect, uid, cursor });
        }
    }

    /// Paint a box and its descendants as one layer.
    fn context(&mut self, root: &'a LayoutBox) {
        let opacity = root.style.opacity;
        if opacity <= 0.0 {
            return;
        }
        if opacity < 1.0 {
            self.push(PaintCommand::PushLayer {
                rect: None,
                radius: BorderRadius::default(),
                opacity,
            });
        }
        let mut later = Deferred::default();
        let mut start = (self.out.commands.len(), self.out.hits.len());
        self.decorations(root);
        if root.style.z_index.is_some() || opacity < 1.0 || root.style.translate.is_some() {
            // Boxes with a negative z-index stay above its background.
            start = (self.out.commands.len(), self.out.hits.len());
        }
        let below = start;
        let outer = self.clip;
        let clips = root.clips();
        if clips {
            self.start_clip(root);
            start = (self.out.commands.len(), self.out.hits.len());
        }
        self.content(root, &mut later);
        for b in std::mem::take(&mut later.floats) {
            self.context(b);
        }
        let z = |b: &LayoutBox| b.style.z_index.unwrap_or(0);
        // Stable: the same z-index keeps the order of the document.
        later.positioned.sort_by_key(|b| z(b));
        let behind = later.positioned.iter().filter(|b| z(b) < 0).count();
        let behind: Vec<_> = later.positioned.drain(..behind).collect();
        self.insert(start, &behind);
        for b in later.positioned {
            self.context(b);
        }
        if clips {
            self.push(PaintCommand::PopLayer);
            self.scrollbar(root);
            self.clip = outer;
        }
        later.fixed.sort_by_key(|b| z(b));
        let behind = later.fixed.iter().filter(|b| z(b) < 0).count();
        let above = later.fixed.split_off(behind);
        self.insert(below, &later.fixed);
        for b in above {
            self.context(b);
        }
        if opacity < 1.0 {
            self.push(PaintCommand::PopLayer);
        }
    }

    /// Paint boxes below what was painted since `start`.
    fn insert(&mut self, start: (usize, usize), boxes: &[&'a LayoutBox]) {
        if boxes.is_empty() {
            return;
        }
        let commands = self.out.commands.split_off(start.0);
        let hits = self.out.hits.split_off(start.1);
        for b in boxes {
            self.context(b);
        }
        self.out.commands.extend(commands);
        self.out.hits.extend(hits);
    }

    fn start_clip(&mut self, b: &LayoutBox) {
        let r = snap(b.bounds);
        let w = border_widths(&b.style.border);
        let inner = Rect::new(
            r.x + w.left,
            r.y + w.top,
            (r.width - w.left - w.right).max(0.0),
            (r.height - w.top - w.bottom).max(0.0),
        );
        let reduce = |v: f32, by: f32| (v - by).max(0.0);
        let radius = b.style.border_radius;
        self.push(PaintCommand::PushLayer {
            rect: Some(inner),
            radius: BorderRadius {
                top_left: reduce(radius.top_left, w.left.max(w.top)),
                top_right: reduce(radius.top_right, w.right.max(w.top)),
                bottom_left: reduce(radius.bottom_left, w.left.max(w.bottom)),
                bottom_right: reduce(radius.bottom_right, w.right.max(w.bottom)),
            },
            opacity: 1.0,
        });
        self.clip = Some(self.clip.map_or(inner, |c| c.intersect(&inner)));
    }

    /// Position marks of a box that scrolls.
    fn scrollbar(&mut self, b: &LayoutBox) {
        if !matches!(b.style.overflow, Overflow::Auto | Overflow::Scroll) {
            return;
        }
        // The content was already moved: what was scrolled is not in the room.
        let (x, y) = b.scroll;
        let room = b.scroll_room();
        let max = (room.0 + x, room.1 + y);
        let Some(rect) = self.clip.filter(|c| c.width > 0.0 && c.height > 0.0) else {
            return;
        };
        if max.0 < 1.0 && max.1 < 1.0 {
            return;
        }
        self.out.scrollers.push(Scroller {
            uid: b.uid,
            rect,
            at: (x, y),
            max,
        });
        let r = b.bounds;
        let color = Color::rgba(110, 110, 110, 150);
        let radius = SCROLLBAR / 2.0;
        let radius = BorderRadius {
            top_left: radius,
            top_right: radius,
            bottom_left: radius,
            bottom_right: radius,
        };
        if max.1 >= 1.0 {
            let size = (r.height * r.height / (r.height + max.1))
                .max(20.0)
                .min(r.height);
            self.push(PaintCommand::RoundedRect {
                x: r.right() - SCROLLBAR - 2.0,
                y: r.y + (r.height - size) * y / max.1,
                w: SCROLLBAR,
                h: size,
                color,
                radius,
            });
        }
        if max.0 >= 1.0 {
            let size = (r.width * r.width / (r.width + max.0))
                .max(20.0)
                .min(r.width);
            self.push(PaintCommand::RoundedRect {
                x: r.x + (r.width - size) * x / max.0,
                y: r.bottom() - SCROLLBAR - 2.0,
                w: size,
                h: SCROLLBAR,
                color,
                radius,
            });
        }
    }

    fn child(&mut self, b: &'a LayoutBox, later: &mut Deferred<'a>) {
        if b.style.position == Position::Fixed {
            let list = if self.in_window {
                &mut later.fixed
            } else {
                &mut self.fixed
            };
            list.push(b);
        } else if is_layer(b) {
            later.positioned.push(b);
        } else if b.is_floating() {
            later.floats.push(b);
        } else if b.clips() {
            self.context(b);
        } else {
            self.decorations(b);
            self.content(b, later);
        }
    }

    /// The box itself.
    fn decorations(&mut self, b: &LayoutBox) {
        if b.style.visibility != Visibility::Visible {
            return;
        }
        if !b.style.click_through {
            self.hit(b.bounds, b.uid, b.style.cursor);
        }
        paint_decorations(b, &mut self.out.commands);
        paint_marker(b, &mut self.out.commands);
    }

    /// What is inside the box.
    fn content(&mut self, b: &'a LayoutBox, later: &mut Deferred<'a>) {
        let visible = b.style.visibility == Visibility::Visible;
        let out = &mut self.out.commands;
        match (b.tag.as_deref(), &b.content) {
            (Some("img"), _) if visible => return paint_image(b, out),
            (_, BoxContent::Svg(xml)) if visible => return paint_inline_svg(b, xml, out),
            (Some("audio"), _) if visible => {
                return out.extend(crate::media::render_audio_player(&b.bounds, &b.attrs));
            }
            (Some("video"), _) if visible => {
                let base = paint::image::get_base_url();
                return out.extend(crate::media::render_video_player(
                    &b.bounds, &b.attrs, &base,
                ));
            }
            (Some("img" | "svg" | "audio" | "video"), _) => return,
            (Some("input"), _) if visible => {
                let caret = self.caret.filter(|c| c.uid == b.uid);
                paint_input(b, caret, out);
            }
            _ => {}
        }
        if let BoxContent::Inline(c) = &b.content {
            paint_frames(c, out);
            let ellipsis = b.clips()
                && b.style
                    .property_store
                    .get("text-overflow")
                    .is_some_and(|v| v.starts_with("ellipsis"));
            let area = content_area(b);
            paint_text(c, ellipsis.then_some(area.right()), out);
            if b.tag.as_deref() == Some("textarea") {
                if let Some(caret) = self.caret.filter(|c| c.uid == b.uid) {
                    out.push(caret_line(textarea_caret(b, c, caret.at), &b.style));
                }
                if let (true, Some(p)) = (c.items.is_empty(), b.attrs.get("placeholder")) {
                    out.push(PaintCommand::Text {
                        x: area.x,
                        y: area.y,
                        text: p.clone(),
                        color: PLACEHOLDER,
                        font_size: b.style.font_size,
                        font_weight: 400,
                        italic: false,
                        family: FontChoice::from_family(&b.style.font_family),
                        spacing: (0.0, 0.0),
                    });
                }
            }
            for f in &c.fragments {
                let InlineItem::Text { style, .. } = &c.items[f.item as usize] else {
                    continue;
                };
                if style.uid != b.uid && style.visible && !style.click_through {
                    let height = style.font_size * 1.2;
                    let rect = Rect::new(f.x, f.y, f.width, height);
                    self.hit(rect, style.uid, style.cursor);
                }
            }
        }
        b.for_each_child(&mut |c| self.child(c, later));
    }
}

/// Behind selected text.
pub const SELECTED: Color = Color::rgb(170, 205, 255);
const PLACEHOLDER: Color = Color::rgb(120, 120, 120);

fn fade(color: Color, opacity: f32) -> Color {
    if opacity >= 1.0 {
        return color;
    }
    Color {
        a: (f32::from(color.a) * opacity) as u8,
        ..color
    }
}

/// Bounds without border and padding.
fn content_area(b: &LayoutBox) -> Rect {
    let e = b.edges();
    Rect::new(
        b.bounds.x + e.left,
        b.bounds.y + e.top,
        (b.bounds.width - e.left - e.right).max(0.0),
        (b.bounds.height - e.top - e.bottom).max(0.0),
    )
}

fn paint_decorations(b: &LayoutBox, out: &mut Vec<PaintCommand>) {
    let (r, style) = (snap(b.bounds), &b.style);
    let radius = style.border_radius;
    for s in style.box_shadow.iter().filter(|s| !s.inset) {
        out.push(PaintCommand::Shadow {
            x: r.x + s.offset_x - s.spread,
            y: r.y + s.offset_y - s.spread,
            w: r.width + s.spread * 2.0,
            h: r.height + s.spread * 2.0,
            blur: s.blur,
            color: s.color,
            radius,
            hole: r,
            inset: false,
        });
    }
    let masked = match style.mask.as_deref() {
        // Other shapes, mostly fading edges, are shown whole.
        Some(Mask {
            image: Some(BackgroundImage::Url(url)),
            size,
            position,
            repeat,
        }) => {
            let gradient = match &style.background_image {
                Some(BackgroundImage::LinearGradient { stops, .. }) => stops.first().map(|s| s.1),
                _ => None,
            };
            let layer = Layer {
                size: *size,
                position: *position,
                repeat: *repeat,
                tint: Some(gradient.unwrap_or(style.background_color)),
            };
            paint_background(b, r, url, &layer, out);
            true
        }
        _ => false,
    };
    if style.background_color.a > 0 && !masked {
        out.push(PaintCommand::RoundedRect {
            x: r.x,
            y: r.y,
            w: r.width,
            h: r.height,
            color: style.background_color,
            radius,
        });
    }
    if !masked {
        for m in style.lower_backgrounds.iter().rev() {
            paint_layer(b, r, m.image.as_ref(), (m.size, m.position, m.repeat), out);
        }
        let parts = (
            style.background_size,
            style.background_position,
            style.background_repeat,
        );
        paint_layer(b, r, style.background_image.as_ref(), parts, out);
    }
    let w = border_widths(&style.border);
    for s in style.box_shadow.iter().filter(|s| s.inset) {
        let hole = Rect::new(
            r.x + w.left,
            r.y + w.top,
            r.width - w.left - w.right,
            r.height - w.top - w.bottom,
        );
        out.push(PaintCommand::Shadow {
            x: hole.x + s.offset_x + s.spread,
            y: hole.y + s.offset_y + s.spread,
            w: hole.width - s.spread * 2.0,
            h: hole.height - s.spread * 2.0,
            blur: s.blur,
            color: s.color,
            radius,
            hole,
            inset: true,
        });
    }
    paint_borders(r, &style.border, radius, 1.0, out);
    if style.outline_style != BorderStyle::None && style.outline_width > 0.0 {
        let w = style.outline_width;
        let edge = BorderEdge {
            width: w,
            color: style.outline_color,
            style: style.outline_style,
        };
        let grow = |v: f32| if v > 0.0 { v + w } else { 0.0 };
        paint_borders(
            Rect::new(r.x - w, r.y - w, r.width + 2.0 * w, r.height + 2.0 * w),
            &BorderEdges {
                left: edge,
                right: edge,
                top: edge,
                bottom: edge,
            },
            BorderRadius {
                top_left: grow(radius.top_left),
                top_right: grow(radius.top_right),
                bottom_left: grow(radius.bottom_left),
                bottom_right: grow(radius.bottom_right),
            },
            1.0,
            out,
        );
    }
}

/// How an image fills the background of a box.
struct Layer {
    size: BackgroundSize,
    position: (Linear, Linear),
    repeat: (bool, bool),
    tint: Option<css_style::css::Color>,
}

/// Most copies of one gradient in a box.
const MAX_TILES: usize = 400;

fn paint_layer(
    b: &LayoutBox,
    r: Rect,
    image: Option<&BackgroundImage>,
    (size, position, repeat): (BackgroundSize, (Linear, Linear), (bool, bool)),
    out: &mut Vec<PaintCommand>,
) {
    match image {
        Some(BackgroundImage::LinearGradient {
            angle,
            stops,
            radial,
        }) => {
            // Without a size, a gradient is as large as the box.
            let (w, h) = match size {
                BackgroundSize::Size(w, h) => (
                    w.map_or(r.width, |w| w.at(r.width)),
                    h.map_or(r.height, |h| h.at(r.height)),
                ),
                _ => (r.width, r.height),
            };
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let x = r.x + position.0.at(r.width - w);
            let y = r.y + position.1.at(r.height - h);
            // Where the copies start, how many there are.
            let along = |at: f32, step: f32, from: f32, to: f32, repeat: bool| {
                if !repeat {
                    return (at, 1);
                }
                let first = at - ((at - from) / step).ceil() * step;
                (first, ((to - first) / step).ceil().max(0.0) as usize)
            };
            let (x, columns) = along(x, w, r.x, r.right(), repeat.0);
            let (y, rows) = along(y, h, r.y, r.bottom(), repeat.1);
            if columns.saturating_mul(rows) > MAX_TILES {
                return;
            }
            for i in 0..rows * columns {
                let (x, y) = (x + (i % columns) as f32 * w, y + (i / columns) as f32 * h);
                // The part of it that is over the box.
                let (left, top) = (x.max(r.x), y.max(r.y));
                let (right, bottom) = ((x + w).min(r.right()), (y + h).min(r.bottom()));
                if right <= left || bottom <= top {
                    continue;
                }
                let whole = left == r.x && top == r.y && right == r.right() && bottom == r.bottom();
                out.push(PaintCommand::Gradient {
                    x: left,
                    y: top,
                    w: right - left,
                    h: bottom - top,
                    radius: if whole {
                        b.style.border_radius
                    } else {
                        Default::default()
                    },
                    angle: *angle,
                    radial: *radial,
                    stops: stops.clone(),
                });
            }
        }
        Some(BackgroundImage::Url(url)) => {
            let layer = Layer {
                size,
                position,
                repeat,
                tint: None,
            };
            paint_background(b, r, url, &layer, out);
        }
        None => {}
    }
}

/// `background-image: url(...)`, or a mask.
fn paint_background(b: &LayoutBox, r: Rect, url: &str, layer: &Layer, out: &mut Vec<PaintCommand>) {
    let base = paint::image::get_base_url();
    let svg = is_svg_source(url).then(|| load_svg(url));
    let natural = match &svg {
        Some(xml) => paint::svg::natural_size(xml),
        None => paint::image::natural_size(url, &base).map(|(w, h)| (w as f32, h as f32)),
    };
    // Unknown for now: the page is laid out again when the image arrives.
    let Some((nw, nh)) = natural.filter(|(w, h)| *w > 0.0 && *h > 0.0) else {
        return;
    };
    let s = &b.style;
    let fit = |scale: f32| (nw * scale, nh * scale);
    let (w, h) = match layer.size {
        BackgroundSize::Auto => (nw, nh),
        BackgroundSize::Cover => fit((r.width / nw).max(r.height / nh)),
        BackgroundSize::Contain => fit((r.width / nw).min(r.height / nh)),
        BackgroundSize::Size(w, h) => {
            let (w, h) = (w.map(|w| w.at(r.width)), h.map(|h| h.at(r.height)));
            match (w, h) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => fit(w / nw),
                (None, Some(h)) => fit(h / nh),
                (None, None) => (nw, nh),
            }
        }
    };
    if !(w >= 0.5 && h >= 0.5) {
        return;
    }
    let source = match svg {
        Some(xml) => paint::svg::render(&xml, w, h).map(ImageSource::Inline),
        None => paint::image::reference(url, &base),
    };
    let Some(source) = source else {
        return;
    };
    // Percentages align the same point of the image and of the box.
    let (px, py) = layer.position;
    let tile = Rect::new(r.x + px.at(r.width - w), r.y + py.at(r.height - h), w, h);
    let repeat = layer.repeat;
    let mut area = r;
    if !repeat.0 {
        let part = area.intersect(&Rect::new(tile.x, r.y, w, r.height));
        (area.x, area.width) = (part.x, part.width);
    }
    if !repeat.1 {
        let part = area.intersect(&Rect::new(area.x, tile.y, area.width, h));
        (area.y, area.height) = (part.y, part.height);
    }
    let round = has_radius(s.border_radius);
    if round {
        out.push(PaintCommand::PushLayer {
            rect: Some(r),
            radius: s.border_radius,
            opacity: 1.0,
        });
    }
    out.push(PaintCommand::Image {
        x: area.x,
        y: area.y,
        w: area.width,
        h: area.height,
        tile,
        repeat,
        source,
        tint: layer.tint,
        fallback: Vec::new(),
    });
    if round {
        out.push(PaintCommand::PopLayer);
    }
}

fn has_radius(r: BorderRadius) -> bool {
    r.top_left.max(r.top_right) > 0.0 || r.bottom_left.max(r.bottom_right) > 0.0
}

/// Edges on whole pixels: a 1px border is one pixel wide wherever it is.
fn snap(r: Rect) -> Rect {
    let (x, y) = (r.x.round(), r.y.round());
    Rect::new(x, y, r.right().round() - x, r.bottom().round() - y)
}

fn paint_borders(
    r: Rect,
    border: &BorderEdges,
    radius: BorderRadius,
    opacity: f32,
    out: &mut Vec<PaintCommand>,
) {
    let mut w = border_widths(border);
    for side in [&mut w.left, &mut w.right, &mut w.top, &mut w.bottom] {
        if *side > 0.0 {
            *side = side.floor().max(1.0);
        }
    }
    let solid = |e: &BorderEdge| !matches!(e.style, BorderStyle::Dashed | BorderStyle::Dotted);
    let color = border.top.color;
    let same = [border.left, border.right, border.bottom]
        .iter()
        .all(|e| e.color == color && solid(e));
    if has_radius(radius)
        && same
        && solid(&border.top)
        && w.left.min(w.right).min(w.top).min(w.bottom) > 0.0
    {
        out.push(PaintCommand::RoundedBorder {
            x: r.x,
            y: r.y,
            w: r.width,
            h: r.height,
            widths: w,
            color: fade(color, opacity),
            radius,
        });
        return;
    }
    let EdgeSizes {
        left,
        right,
        top,
        bottom,
    } = w;
    let mut side = |width: f32, x, y, w, h, edge: &BorderEdge| {
        let color = fade(edge.color, opacity);
        if width <= 0.0 || color.a == 0 {
            return;
        }
        out.push(if solid(edge) {
            PaintCommand::Rect { x, y, w, h, color }
        } else {
            PaintCommand::Dashes {
                x,
                y,
                w,
                h,
                color,
                dotted: edge.style == BorderStyle::Dotted,
            }
        });
    };
    side(top, r.x, r.y, r.width, top, &border.top);
    let y = r.bottom() - bottom;
    side(bottom, r.x, y, r.width, bottom, &border.bottom);
    side(left, r.x, r.y, left, r.height, &border.left);
    let x = r.right() - right;
    side(right, x, r.y, right, r.height, &border.right);
}

fn paint_marker(b: &LayoutBox, out: &mut Vec<PaintCommand>) {
    let (Some(marker), Some(font)) = (&b.marker, FontRasterizer::shared()) else {
        return;
    };
    let s = InlineStyle::for_block(&b.style, 0);
    let area = content_area(b);
    let baseline = b.baseline(false).unwrap_or(area.y + ASCENT * s.font_size);
    let width = font.text_width(marker, s.font_size, s.font, s.is_bold(), s.italic);
    out.push(PaintCommand::Text {
        x: area.x - MARKER_GAP - width,
        y: baseline - ASCENT * s.font_size,
        text: marker.clone(),
        color: s.color,
        font_size: s.font_size,
        font_weight: s.font_weight,
        italic: s.italic,
        family: s.font,
        spacing: (0.0, 0.0),
    });
}

/// Background and border of the inline elements, one box per line.
fn paint_frames(c: &InlineContent, out: &mut Vec<PaintCommand>) {
    let mut fragments = c.fragments.iter().peekable();
    while let Some(first) = fragments.next() {
        let Some(style) = item_style(&c.items[first.item as usize]) else {
            continue;
        };
        let (Some(frame), true) = (&style.frame, style.visible) else {
            continue;
        };
        let (mut right, mut top, mut size) = (first.x + first.width, first.y, style.font_size);
        while let Some(next) = fragments.next_if(|f| {
            f.line == first.line
                && item_style(&c.items[f.item as usize])
                    .and_then(|s| s.frame.as_ref())
                    .is_some_and(|f| Rc::ptr_eq(f, frame))
        }) {
            right = next.x + next.width;
            if let Some(s) = item_style(&c.items[next.item as usize]) {
                if s.font_size > size {
                    (top, size) = (next.y, s.font_size);
                }
            }
        }
        // Around the glyphs, which reach a little outside the font size.
        let height = size * 1.15;
        let r = snap(Rect::new(
            first.x,
            top - size * 0.08 - frame.above,
            right - first.x,
            height + frame.above + frame.below,
        ));
        if frame.background.a > 0 {
            out.push(PaintCommand::RoundedRect {
                x: r.x,
                y: r.y,
                w: r.width,
                h: r.height,
                color: fade(frame.background, style.opacity),
                radius: frame.radius,
            });
        }
        paint_borders(r, &frame.border, frame.radius, style.opacity, out);
    }
}

fn item_style(item: &InlineItem) -> Option<&InlineStyle> {
    match item {
        InlineItem::Text { style, .. } | InlineItem::Edge { style, .. } => Some(style),
        InlineItem::Atom(_) | InlineItem::Break => None,
    }
}

/// `limit`: right edge past which text is replaced by an ellipsis.
fn paint_text(c: &InlineContent, limit: Option<f32>, out: &mut Vec<PaintCommand>) {
    for f in &c.fragments {
        let InlineItem::Text { text, style } = &c.items[f.item as usize] else {
            continue;
        };
        if !style.visible || style.opacity <= 0.0 || f.start == f.end {
            continue;
        }
        let mut text = text[f.start as usize..f.end as usize].to_string();
        let mut width = f.width;
        if let Some(limit) = limit.filter(|l| f.x + f.width > l + 0.5) {
            if f.x >= limit {
                continue;
            }
            let font = FontRasterizer::shared();
            width = style.advance(font, '\u{2026}');
            let fits = text
                .char_indices()
                .take_while(|(_, c)| {
                    width += style.advance(font, *c);
                    f.x + width <= limit
                })
                .last()
                .map_or(0, |(i, c)| i + c.len_utf8());
            text.truncate(fits);
            text.push('\u{2026}');
            width = limit - f.x;
        }
        let color = fade(style.color, style.opacity);
        out.push(PaintCommand::Text {
            x: f.x,
            y: f.y,
            text,
            color,
            font_size: style.font_size,
            font_weight: style.font_weight,
            italic: style.italic,
            family: style.font,
            spacing: style.spacing,
        });
        let baseline = (f.y + ASCENT * style.font_size).round();
        let thickness = (style.font_size / 14.0).round().max(1.0);
        let mut line = |y: f32| {
            out.push(PaintCommand::Rect {
                x: f.x,
                y,
                w: width,
                h: thickness,
                color,
            });
        };
        if style.underline {
            line(baseline + thickness);
        }
        if style.strike {
            line(baseline - (style.font_size * 0.28).round());
        }
        if style.overline {
            line(f.y.round());
        }
    }
}

fn caret_line((x, y): (f32, f32), style: &css_style::style::ComputedStyle) -> PaintCommand {
    PaintCommand::Rect {
        x: x.round(),
        y: (y - style.font_size * 0.05).round(),
        w: 1.0,
        h: (style.font_size * 1.15).round(),
        color: style.color,
    }
}

/// Top of the text at the `at`th character of a text area.
fn textarea_caret(b: &LayoutBox, c: &InlineContent, at: usize) -> (f32, f32) {
    let area = content_area(b);
    let step = b.style.line_px();
    let lead = (step - b.style.font_size) / 2.0;
    let Some(InlineItem::Text { text, style }) = c.items.first() else {
        return (area.x, area.y + lead);
    };
    let byte = text.char_indices().nth(at).map_or(text.len(), |(i, _)| i) as u32;
    let font = FontRasterizer::shared();
    let top = c
        .first_baseline
        .map_or(area.y + lead, |b| b - ASCENT * style.font_size);
    // On the last line that starts at or before it.
    match c.fragments.iter().rev().find(|f| f.start <= byte) {
        Some(f) if byte <= f.end => {
            let before = &text[f.start as usize..byte as usize];
            let width: f32 = before.chars().map(|c| style.advance(font, c)).sum();
            (f.x + width, f.y)
        }
        // After line breaks, which are in no fragment.
        Some(f) => {
            let breaks = text[f.end as usize..byte as usize].matches('\n').count();
            (area.x, f.y + step * breaks as f32)
        }
        None => {
            let breaks = text[..byte as usize].matches('\n').count();
            (area.x, top + step * breaks as f32)
        }
    }
}

/// Which character of a text field is at a point of the page.
pub fn char_at(root: &LayoutBox, field: Caret, x: f32, y: f32) -> Option<usize> {
    if root.uid == field.uid {
        return Some(char_in(root, field.at, x, y));
    }
    let mut found = None;
    root.for_each_child(&mut |c| found = found.or_else(|| char_at(c, field, x, y)));
    found
}

fn char_in(b: &LayoutBox, at: usize, x: f32, y: f32) -> usize {
    let font = FontRasterizer::shared();
    // Characters before the one whose middle is after the point.
    let nearest = |chars: &mut dyn Iterator<Item = char>, style: &InlineStyle, mut x: f32| {
        let mut n = 0;
        for c in chars {
            let width = style.advance(font, c);
            if x < width / 2.0 {
                break;
            }
            x -= width;
            n += 1;
        }
        n
    };
    let area = content_area(b);
    if b.tag.as_deref() != Some("textarea") {
        let s = InlineStyle::for_block(&b.style, 0);
        let value = b.attrs.get("value").map_or("", String::as_str);
        let dots = b.attrs.get("type").is_some_and(|t| t == "password");
        let shown = || value.chars().map(|c| if dots { '\u{2022}' } else { c });
        let to_caret: f32 = shown().take(at).map(|c| s.advance(font, c)).sum();
        let shift = (to_caret - area.width + 1.0).max(0.0);
        return nearest(&mut shown(), &s, x - area.x + shift);
    }
    let BoxContent::Inline(c) = &b.content else {
        return 0;
    };
    let Some(InlineItem::Text { text, style }) = c.items.first() else {
        return 0;
    };
    let step = b.style.line_px();
    let line = |f: &&crate::Fragment| y < f.y + step;
    let Some(f) = c.fragments.iter().find(line).or(c.fragments.last()) else {
        return 0;
    };
    let before = text[..f.start as usize].chars().count();
    let own = &text[f.start as usize..f.end as usize];
    before + nearest(&mut own.chars(), style, x - f.x)
}

/// What is inside the frame of a text field, checkbox or radio button.
fn paint_input(b: &LayoutBox, caret: Option<Caret>, out: &mut Vec<PaintCommand>) {
    let kind = b.attrs.get("type").map_or("text", String::as_str);
    let area = content_area(b);
    let style = &b.style;
    let accent = Color::rgb(50, 120, 220);
    let shape = |x, y, w, h, r: f32, color| PaintCommand::RoundedRect {
        x,
        y,
        w,
        h,
        color,
        radius: BorderRadius {
            top_left: r,
            top_right: r,
            bottom_left: r,
            bottom_right: r,
        },
    };
    let kind = kind.to_ascii_lowercase();
    let value = b.attrs.get("value").map_or("", String::as_str);
    let number = |name: &str, default: f32| {
        let v = b.attrs.get(name).and_then(|v| v.parse::<f32>().ok());
        v.filter(|v| v.is_finite()).unwrap_or(default)
    };
    let (mut text, mut color) = match kind.as_str() {
        "submit" | "button" | "reset" | "image" | "hidden" => return,
        "checkbox" => {
            if b.attrs.contains_key("checked") {
                let (w, h) = (area.width - 4.0, area.height - 4.0);
                out.push(shape(area.x + 2.0, area.y + 2.0, w, h, 0.0, accent));
            }
            return;
        }
        "radio" => {
            let r = snap(b.bounds);
            let round = r.width / 2.0;
            // The square frame of the box, made round.
            out.push(shape(r.x, r.y, r.width, r.height, 0.0, Color::WHITE));
            out.push(shape(
                r.x,
                r.y,
                r.width,
                r.height,
                round,
                Color::rgb(120, 120, 120),
            ));
            let (w, h) = (r.width - 2.0, r.height - 2.0);
            out.push(shape(r.x + 1.0, r.y + 1.0, w, h, round - 1.0, Color::WHITE));
            if b.attrs.contains_key("checked") {
                let (w, h) = (r.width - 8.0, r.height - 8.0);
                out.push(shape(r.x + 4.0, r.y + 4.0, w, h, w / 2.0, accent));
            }
            return;
        }
        "range" => {
            let (min, max) = (number("min", 0.0), number("max", 100.0));
            let v = number("value", (min + max) / 2.0);
            let at = ((v - min) / (max - min).max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
            let y = area.y + area.height / 2.0;
            let grey = Color::rgb(200, 200, 200);
            out.push(shape(area.x, y - 2.0, area.width, 4.0, 2.0, grey));
            let x = area.x + at * (area.width - 14.0);
            out.push(shape(x, y - 7.0, 14.0, 14.0, 7.0, accent));
            return;
        }
        "color" => {
            let color = css_style::css::parse_color(value).unwrap_or(Color::BLACK);
            out.push(shape(area.x, area.y, area.width, area.height, 0.0, color));
            return;
        }
        "file" => ("Escolher arquivo…".to_string(), style.color),
        "password" => ("\u{2022}".repeat(value.chars().count()), style.color),
        _ => (value.to_string(), style.color),
    };
    if text.is_empty() {
        if let Some(p) = b.attrs.get("placeholder") {
            (text, color) = (p.clone(), PLACEHOLDER);
        }
    }
    let s = InlineStyle::for_block(style, 0);
    let font = FontRasterizer::shared();
    let width = |n: usize| -> f32 { text.chars().take(n).map(|c| s.advance(font, c)).sum() };
    // Keep the caret in sight.
    let place = |n: usize| if value.is_empty() { 0.0 } else { width(n) };
    let at = caret.map_or(0.0, |c| place(c.at));
    let shift = (at - area.width + 1.0).max(0.0);
    let y = b.bounds.y + (b.bounds.height - style.font_size) / 2.0;
    out.push(PaintCommand::PushLayer {
        rect: Some(Rect::new(area.x, b.bounds.y, area.width, b.bounds.height)),
        radius: BorderRadius::default(),
        opacity: 1.0,
    });
    if let Some(c) = caret.filter(|c| c.at != c.anchor) {
        let (a, b) = (place(c.at.min(c.anchor)), place(c.at.max(c.anchor)));
        out.push(PaintCommand::Rect {
            x: (area.x - shift + a).round(),
            y: (y - 2.0).round(),
            w: (b - a).round(),
            h: (style.font_size + 5.0).round(),
            color: SELECTED,
        });
    }
    if !text.is_empty() {
        out.push(PaintCommand::Text {
            x: area.x - shift,
            y,
            text: text.clone(),
            color,
            font_size: s.font_size,
            font_weight: s.font_weight,
            italic: s.italic,
            family: s.font,
            spacing: s.spacing,
        });
    }
    if caret.is_some() {
        out.push(caret_line((area.x + at - shift, y), style));
    }
    out.push(PaintCommand::PopLayer);
}

fn is_svg_source(src: &str) -> bool {
    src.starts_with("data:image/svg")
        || src
            .split(['?', '#'])
            .next()
            .is_some_and(|path| path.ends_with(".svg"))
}

/// XML of an SVG image; empty if it cannot be loaded.
fn load_svg(src: &str) -> String {
    let resolved = paint::image::resolve_url_pub(src, &paint::image::get_base_url());
    if resolved.starts_with("data:") {
        paint::image::data_url(&resolved)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    } else if resolved.starts_with("http") {
        net::fetch_text(&resolved, &paint::image::get_base_url()).unwrap_or_default()
    } else {
        std::fs::read_to_string(&resolved).unwrap_or_default()
    }
}

/// Size of the file of an `<img>`, if known now.
pub(crate) fn natural_image_size(b: &LayoutBox) -> Option<(f32, f32)> {
    if let Some(known) = b.natural.get() {
        return known;
    }
    let src = b.attrs.get("src").map_or("", String::as_str);
    let size = if src.is_empty() {
        None
    } else if is_svg_source(src) {
        paint::svg::natural_size(&load_svg(src))
    } else {
        paint::image::natural_size(src, &paint::image::get_base_url())
            .map(|(w, h)| (w as f32, h as f32))
    };
    b.natural.set(Some(size));
    size
}

/// Room for an image of unknown size: its alternative text.
pub(crate) fn placeholder_size(b: &LayoutBox) -> (f32, f32) {
    let alt = b.attrs.get("alt").map_or("", |a| a.trim());
    if alt.is_empty() {
        return (0.0, 0.0);
    }
    let text = FontRasterizer::shared().map_or(0.0, |f| {
        f.text_width(alt, ALT_SIZE, FontChoice::SANS, false, false)
    });
    ((text + 8.0).min(300.0), 20.0)
}

/// Paint an `<img>`: a reference to the image cache, with the alternative text
/// as the fallback.
fn paint_image(b: &LayoutBox, out: &mut Vec<PaintCommand>) {
    let area = content_area(b);
    let src = b.attrs.get("src").map_or("", String::as_str);
    if src.is_empty() {
        return draw_alt_text(b, out);
    }
    let fit = |by: f32, (w, h): (f32, f32)| {
        let (w, h) = (w * by, h * by);
        let x = area.x + (area.width - w) / 2.0;
        Rect::new(x, area.y + (area.height - h) / 2.0, w, h)
    };
    let tile = match (b.style.object_fit, natural_image_size(b)) {
        (ObjectFit::Fill, _) | (_, None) => area,
        (kind, Some(size)) => {
            let (x, y) = (area.width / size.0, area.height / size.1);
            let by = match kind {
                ObjectFit::Cover => x.max(y),
                ObjectFit::Contain => x.min(y),
                ObjectFit::ScaleDown => x.min(y).min(1.0),
                _ => 1.0,
            };
            fit(by, size)
        }
    };
    let mut fallback = Vec::new();
    let source = if is_svg_source(src) {
        paint::svg::render(&load_svg(src), tile.width, tile.height).map(ImageSource::Inline)
    } else {
        draw_alt_text(b, &mut fallback);
        paint::image::reference(src, &paint::image::get_base_url())
    };
    let Some(source) = source else {
        return draw_alt_text(b, out);
    };
    let radius = b.style.border_radius;
    if has_radius(radius) {
        out.push(PaintCommand::PushLayer {
            rect: Some(snap(area)),
            radius,
            opacity: 1.0,
        });
    }
    out.push(PaintCommand::Image {
        x: area.x,
        y: area.y,
        w: area.width,
        h: area.height,
        tile,
        repeat: (false, false),
        source,
        tint: None,
        fallback,
    });
    if has_radius(radius) {
        out.push(PaintCommand::PopLayer);
    }
}

/// Draw alt text for a broken image (grey box + alt text).
fn draw_alt_text(b: &LayoutBox, out: &mut Vec<PaintCommand>) {
    let alt = b.attrs.get("alt").map_or("", |a| a.trim());
    let r = snap(content_area(b));
    if r.width < 3.0 || r.height < 3.0 {
        return;
    }
    out.push(PaintCommand::Rect {
        x: r.x,
        y: r.y,
        w: r.width,
        h: r.height,
        color: Color::rgb(238, 238, 238),
    });
    let edge = BorderEdge {
        width: 1.0,
        color: Color::rgb(200, 200, 200),
        style: BorderStyle::Solid,
    };
    let border = BorderEdges {
        left: edge,
        right: edge,
        top: edge,
        bottom: edge,
    };
    paint_borders(r, &border, BorderRadius::default(), 1.0, out);
    if !alt.is_empty() {
        out.push(PaintCommand::Text {
            x: r.x + 4.0,
            y: r.y + 4.0,
            text: alt.to_string(),
            color: Color::rgb(150, 150, 150),
            font_size: ALT_SIZE,
            font_weight: 400,
            italic: false,
            family: FontChoice::SANS,
            spacing: (0.0, 0.0),
        });
    }
}

fn paint_inline_svg(b: &LayoutBox, xml: &str, out: &mut Vec<PaintCommand>) {
    let r = content_area(b);
    let Some(rest) = xml.strip_prefix("<svg") else {
        return;
    };
    let sized = format!("<svg width=\"{}\" height=\"{}\"{rest}", r.width, r.height);
    if let Some(image) = paint::svg::render(&sized, r.width, r.height) {
        out.push(PaintCommand::Image {
            x: r.x,
            y: r.y,
            w: r.width,
            h: r.height,
            tile: r,
            repeat: (false, false),
            source: ImageSource::Inline(image),
            tint: None,
            fallback: Vec::new(),
        });
    }
}
