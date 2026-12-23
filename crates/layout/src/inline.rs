//! Inline layout: text and inline-level boxes flowed into lines.
//!
//! Text is never copied while flowing: a [`Fragment`] is a byte range of an
//! item placed on a line.

use crate::float::Floats;
use crate::{content_widths, layout_box, LayoutBox, Rect, Sizing};
use css_style::css::Color;
use css_style::style::{
    BorderEdges, BorderRadius, CursorType, TextAlign, TextTransform, VerticalAlign, WhiteSpace,
};
use paint::paint::{FontChoice, FontRasterizer};
use std::rc::Rc;

/// Distance from the top of a run of text to its baseline, in font sizes. The
/// painter uses the same number.
pub(crate) const ASCENT: f32 = 0.8;

/// Tolerance for sums of widths done in different orders.
const EPSILON: f32 = 0.1;

/// What a run of text looks like. Shared by all text of an element.
#[derive(Debug, Clone)]
pub struct InlineStyle {
    pub color: Color,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub font: FontChoice,
    /// In pixels.
    pub line_height: f32,
    pub white_space: WhiteSpace,
    pub underline: bool,
    pub strike: bool,
    pub overline: bool,
    /// Vertical offset of the baseline (`sub`, `sup`).
    pub shift: f32,
    pub opacity: f32,
    pub visible: bool,
    /// The element the text is directly inside of.
    pub uid: u32,
    pub cursor: CursorType,
    pub click_through: bool,
    pub break_words: bool,
    pub transform: TextTransform,
    /// After every character, and after every space.
    pub spacing: (f32, f32),
    /// Background and border of the innermost inline element that has them.
    pub frame: Option<Rc<InlineBox>>,
}

/// Decoration of an inline element, painted around each of its line pieces.
#[derive(Debug, Clone)]
pub struct InlineBox {
    pub background: Color,
    pub radius: BorderRadius,
    pub border: BorderEdges,
    /// Padding + border above and below the text.
    pub above: f32,
    pub below: f32,
}

#[derive(Debug, Clone)]
pub enum InlineItem {
    Text {
        text: Rc<str>,
        style: Rc<InlineStyle>,
    },
    /// Horizontal margin, border or padding of an inline element.
    Edge { width: f32, style: Rc<InlineStyle> },
    /// Image, control, inline-block; also floats and absolute boxes.
    Atom(Box<LayoutBox>),
    /// `<br>`
    Break,
}

/// Part of a text or edge item on one line.
#[derive(Debug, Clone, Copy)]
pub struct Fragment {
    pub item: u32,
    /// Byte range of the text (empty for edges).
    pub start: u32,
    pub end: u32,
    pub line: u32,
    pub x: f32,
    /// Top of the text.
    pub y: f32,
    pub width: f32,
}

#[derive(Debug, Clone)]
pub struct InlineContent {
    pub items: Vec<InlineItem>,
    pub fragments: Vec<Fragment>,
    pub first_baseline: Option<f32>,
    pub last_baseline: Option<f32>,
    /// Bottom of the last line.
    pub bottom: f32,
    /// Style of the container: every line is at least this tall.
    pub base: Rc<InlineStyle>,
}

impl InlineStyle {
    pub(crate) fn advance(&self, font: Option<&FontRasterizer>, c: char) -> f32 {
        let own = match font {
            Some(f) => f.advance(c, self.font_size, self.font, self.is_bold(), self.italic),
            None => self.font_size * 0.55,
        };
        own + self.spacing.0 + if c == ' ' { self.spacing.1 } else { 0.0 }
    }

    pub(crate) fn is_bold(&self) -> bool {
        self.font_weight >= 600
    }

    /// Space above and below the baseline, half-leading included.
    fn extent(&self) -> (f32, f32) {
        let lead = (self.line_height - self.font_size) / 2.0;
        (
            ASCENT * self.font_size + lead - self.shift,
            (1.0 - ASCENT) * self.font_size + lead + self.shift,
        )
    }
}

/// How a character behaves for line breaking.
enum Class {
    /// Forced line end.
    Newline,
    /// White space that collapses and allows a break.
    Space,
    /// White space that collapses but keeps the line together.
    Joined,
    Visible {
        break_after: bool,
    },
}

fn classify(c: char, next: Option<char>, ws: WhiteSpace) -> Class {
    let space = matches!(c, ' ' | '\n' | '\r');
    match ws {
        WhiteSpace::Pre | WhiteSpace::PreWrap if c == '\n' => Class::Newline,
        WhiteSpace::Normal if space => Class::Space,
        WhiteSpace::Nowrap if space => Class::Joined,
        WhiteSpace::Pre | WhiteSpace::Nowrap => Class::Visible { break_after: false },
        WhiteSpace::PreWrap if space => Class::Visible { break_after: true },
        _ => Class::Visible {
            // After a hyphen inside a word, and around ideographs.
            break_after: (c == '-' && next.is_some_and(char::is_alphabetic))
                || ('\u{2E80}'..'\u{E000}').contains(&c),
        },
    }
}

impl InlineContent {
    pub(crate) fn new(base: &Rc<InlineStyle>) -> Self {
        Self {
            items: Vec::new(),
            fragments: Vec::new(),
            first_baseline: None,
            last_baseline: None,
            bottom: f32::MIN,
            base: Rc::clone(base),
        }
    }

    /// Nothing that needs a box: only collapsible white space.
    pub(crate) fn is_blank(&self) -> bool {
        self.items.iter().all(|i| match i {
            InlineItem::Text { .. } => !is_flow(i),
            _ => false,
        })
    }

    /// Has something that makes a line.
    pub(crate) fn has_flow_content(&self) -> bool {
        self.items.iter().any(is_flow)
    }

    pub(crate) fn translate(&mut self, dx: f32, dy: f32) {
        for f in &mut self.fragments {
            f.x += dx;
            f.y += dy;
        }
        self.first_baseline = self.first_baseline.map(|b| b + dy);
        self.last_baseline = self.last_baseline.map(|b| b + dy);
        self.bottom += dy;
    }

    /// Longest unbreakable piece, and longest line without wrapping.
    pub(crate) fn widths(&self) -> (f32, f32) {
        let font = FontRasterizer::shared();
        let (mut min, mut max) = (0.0f32, 0.0f32);
        let (mut word, mut line, mut trailing) = (0.0f32, 0.0f32, 0.0f32);
        for item in &self.items {
            match item {
                InlineItem::Text { text, style } => {
                    let mut chars = text.chars().peekable();
                    while let Some(c) = chars.next() {
                        let a = style.advance(font, c);
                        match classify(c, chars.peek().copied(), style.white_space) {
                            Class::Newline => {
                                min = min.max(word);
                                max = max.max(line - trailing);
                                (word, line, trailing) = (0.0, 0.0, 0.0);
                            }
                            Class::Space => {
                                min = min.max(word);
                                word = 0.0;
                                if trailing == 0.0 && line > 0.0 {
                                    line += a;
                                    trailing = a;
                                }
                            }
                            Class::Joined => {
                                if trailing == 0.0 && line > 0.0 {
                                    word += a;
                                    line += a;
                                    trailing = a;
                                }
                            }
                            Class::Visible { break_after } => {
                                word += a;
                                line += a;
                                trailing = 0.0;
                                if break_after {
                                    min = min.max(word);
                                    word = 0.0;
                                }
                            }
                        }
                    }
                }
                InlineItem::Edge { width, .. } => {
                    word += width;
                    line += width;
                }
                InlineItem::Atom(b) if b.is_absolute() => {}
                InlineItem::Atom(b) => {
                    let m = b.style.margin.left + b.style.margin.right;
                    let (lo, hi) = content_widths(b);
                    min = min.max(word).max(lo + m);
                    word = 0.0;
                    line += hi + m;
                    trailing = 0.0;
                }
                InlineItem::Break => {
                    min = min.max(word);
                    max = max.max(line - trailing);
                    (word, line, trailing) = (0.0, 0.0, 0.0);
                }
            }
        }
        (min.max(word), max.max(line - trailing))
    }

    /// Flow the content into `area` (its height is ignored). Returns the
    /// height of the lines.
    pub(crate) fn layout(
        &mut self,
        align: TextAlign,
        indent: f32,
        area: Rect,
        floats: &mut Floats,
    ) -> f32 {
        self.fragments.clear();
        self.first_baseline = None;
        self.last_baseline = None;
        let font = FontRasterizer::shared();
        let mut flow = Flow {
            content: self,
            floats,
            align,
            area,
            y: area.y,
            left: 0.0,
            right: 0.0,
            line: 0,
            first: 0,
            atoms: Vec::new(),
            used: 0.0,
            empty: true,
            word: Vec::new(),
            word_width: 0.0,
            space: None,
            waiting: Vec::new(),
        };
        flow.start_line();
        flow.left += indent;
        for i in 0..flow.content.items.len() {
            match &mut flow.content.items[i] {
                InlineItem::Text { text, style } => {
                    let (text, style) = (Rc::clone(text), Rc::clone(style));
                    flow.text(i as u32, &text, &style, font);
                }
                InlineItem::Edge { width, .. } => {
                    let width = *width;
                    flow.push_piece(i as u32, 0, 0, width);
                }
                InlineItem::Atom(b) if b.is_absolute() => {
                    // Only its static position; see `absolute`.
                    let x = flow.left + flow.used + flow.word_width;
                    b.bounds = Rect::new(x, flow.y, 0.0, 0.0);
                }
                InlineItem::Atom(b) if b.is_floating() => {
                    if flow.empty && flow.word.is_empty() {
                        flow.floats.place(b, flow.y, area);
                        flow.start_line();
                    } else {
                        flow.waiting.push(i);
                    }
                }
                InlineItem::Atom(b) => {
                    let m = b.style.margin;
                    layout_box(
                        b,
                        0.0,
                        0.0,
                        area.width,
                        Sizing::Shrink,
                        &mut Floats::default(),
                    );
                    let width = b.bounds.width + m.left + m.right;
                    flow.flush();
                    flow.word_width = width;
                    flow.word.push(Piece {
                        item: i as u32,
                        start: 0,
                        end: 0,
                        width,
                        atom: true,
                    });
                    flow.flush();
                }
                InlineItem::Break => {
                    flow.flush();
                    flow.end_line(true);
                }
            }
        }
        flow.flush();
        flow.end_line(false);
        let bottom = flow.y;
        self.bottom = bottom;
        bottom - area.y
    }
}

/// Takes part in a line (unlike floats, absolute boxes and lone white space).
fn is_flow(item: &InlineItem) -> bool {
    match item {
        InlineItem::Text { text, style } => match style.white_space {
            WhiteSpace::Pre | WhiteSpace::PreWrap => !text.is_empty(),
            _ => text.contains(|c: char| !c.is_ascii_whitespace()),
        },
        InlineItem::Atom(b) => !b.is_absolute() && !b.is_floating(),
        InlineItem::Edge { width, .. } => *width != 0.0,
        InlineItem::Break => true,
    }
}

#[derive(Clone, Copy)]
struct Piece {
    item: u32,
    start: u32,
    end: u32,
    width: f32,
    atom: bool,
}

/// State of the line being filled.
struct Flow<'a> {
    content: &'a mut InlineContent,
    floats: &'a mut Floats,
    align: TextAlign,
    area: Rect,
    /// Top of the current line, and its free range between floats.
    y: f32,
    left: f32,
    right: f32,
    line: u32,
    /// First fragment of the line.
    first: usize,
    /// `(item, x)` of the boxes on the line.
    atoms: Vec<(u32, f32)>,
    used: f32,
    empty: bool,
    /// Pieces that must stay together, not yet on a line.
    word: Vec<Piece>,
    word_width: f32,
    /// White space before `word`: dropped if the line breaks there.
    space: Option<Piece>,
    /// Floats found in the middle of a line: placed below it.
    waiting: Vec<usize>,
}

impl Flow<'_> {
    fn start_line(&mut self) {
        (self.left, self.right) = self.floats.interval(self.y, self.area.x, self.area.right());
    }

    fn text(&mut self, item: u32, text: &str, style: &InlineStyle, font: Option<&FontRasterizer>) {
        let mut chars = text.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            let next = chars.peek().map(|(_, c)| *c);
            let (start, end) = (i as u32, (i + c.len_utf8()) as u32);
            match classify(c, next, style.white_space) {
                Class::Newline => {
                    self.flush();
                    self.end_line(true);
                }
                Class::Space => {
                    self.flush();
                    if self.space.is_none() && !self.empty {
                        self.space = Some(Piece {
                            item,
                            start,
                            end,
                            width: style.advance(font, c),
                            atom: false,
                        });
                    }
                }
                Class::Joined => {
                    // Collapse with the white space before it, on any item.
                    let after_space = match self.word.last() {
                        Some(p) => self.ends_with_space(*p),
                        None => self.empty || self.space.is_some(),
                    };
                    if !after_space {
                        self.push_piece(item, start, end, style.advance(font, c));
                    }
                }
                Class::Visible { break_after } => {
                    let width = style.advance(font, c);
                    let line = self.right - self.left;
                    if style.break_words
                        && matches!(style.white_space, WhiteSpace::Normal | WhiteSpace::PreWrap)
                        && self.word_width + width > line
                    {
                        // Fills a line by itself: it may be cut here.
                        self.flush();
                    }
                    self.push_piece(item, start, end, width);
                    if break_after {
                        self.flush();
                    }
                }
            }
        }
    }

    fn ends_with_space(&self, p: Piece) -> bool {
        match &self.content.items[p.item as usize] {
            InlineItem::Text { text, .. } => text[..p.end as usize].ends_with([' ', '\n', '\r']),
            _ => false,
        }
    }

    fn push_piece(&mut self, item: u32, start: u32, end: u32, width: f32) {
        self.word_width += width;
        match self.word.last_mut() {
            Some(p) if p.item == item && p.end == start && !p.atom => {
                p.end = end;
                p.width += width;
            }
            _ => self.word.push(Piece {
                item,
                start,
                end,
                width,
                atom: false,
            }),
        }
    }

    /// Put the pending word on this line, or on the next one if it is full.
    fn flush(&mut self) {
        if self.word.is_empty() {
            return;
        }
        let space = self.space.map_or(0.0, |s| s.width);
        if !self.empty && self.used + space + self.word_width > self.right - self.left + EPSILON {
            self.end_line(false);
        }
        if self.empty && self.word_width > self.right - self.left + EPSILON {
            // Too narrow between floats: go down until it fits.
            self.y = self
                .floats
                .fit(self.y, self.area.x, self.area.right(), self.word_width);
            self.start_line();
        }
        if let Some(space) = self.space.take() {
            if !self.empty {
                self.put(space);
            }
        }
        let mut word = std::mem::take(&mut self.word);
        for p in &word {
            self.put(*p);
        }
        word.clear();
        self.word = word; // Keep the allocation.
        self.word_width = 0.0;
        self.empty = false;
    }

    fn put(&mut self, p: Piece) {
        let x = self.used;
        self.used += p.width;
        if p.atom {
            self.atoms.push((p.item, x));
            return;
        }
        if let Some(last) = self.content.fragments[self.first..].last_mut() {
            if last.item == p.item && last.end == p.start && p.end > p.start {
                last.end = p.end;
                last.width += p.width;
                return;
            }
        }
        self.content.fragments.push(Fragment {
            item: p.item,
            start: p.start,
            end: p.end,
            line: self.line,
            x,
            y: 0.0,
            width: p.width,
        });
    }

    /// Give everything on the line its final position and go to the next one.
    /// An empty line only takes room if `forced`.
    fn end_line(&mut self, forced: bool) {
        self.space = None;
        if !self.empty || forced {
            self.position_line();
        }
        self.first = self.content.fragments.len();
        self.used = 0.0;
        self.empty = true;
        for i in std::mem::take(&mut self.waiting) {
            if let InlineItem::Atom(b) = &mut self.content.items[i] {
                self.floats.place(b, self.y, self.area);
            }
        }
        self.start_line();
    }

    fn position_line(&mut self) {
        let free = (self.right - self.left - self.used).max(0.0);
        let x = self.left
            + match self.align {
                TextAlign::Left | TextAlign::Justify => 0.0,
                TextAlign::Right => free,
                TextAlign::Center => free / 2.0,
            };

        let items = &mut self.content.items;
        let fragments = &mut self.content.fragments[self.first..];
        let (mut above, mut below) = self.content.base.extent();
        for f in fragments.iter() {
            if let InlineItem::Text { style, .. } = &items[f.item as usize] {
                let (a, b) = style.extent();
                above = above.max(a);
                below = below.max(b);
            }
        }
        // Boxes that only need the line to be tall enough.
        let mut tallest = 0.0f32;
        for (i, _) in &self.atoms {
            let InlineItem::Atom(b) = &items[*i as usize] else {
                continue;
            };
            let height = outer_height(b);
            match baseline_offset(b, &self.content.base) {
                Some(a) => {
                    above = above.max(a);
                    below = below.max(height - a);
                }
                None => tallest = tallest.max(height),
            }
        }
        let height = (above + below).max(tallest);
        let baseline = self.y + above;
        for f in fragments {
            f.x += x;
            if let InlineItem::Text { style, .. } | InlineItem::Edge { style, .. } =
                &items[f.item as usize]
            {
                f.y = baseline + style.shift - ASCENT * style.font_size;
            }
        }
        for (i, dx) in self.atoms.drain(..) {
            let InlineItem::Atom(b) = &mut items[i as usize] else {
                continue;
            };
            let top = match baseline_offset(b, &self.content.base) {
                Some(a) => baseline - a,
                None if b.style.vertical_align == VerticalAlign::Bottom => {
                    self.y + height - outer_height(b)
                }
                None => self.y,
            };
            let m = b.style.margin;
            b.translate(x + dx + m.left - b.bounds.x, top + m.top - b.bounds.y);
        }
        self.content.first_baseline.get_or_insert(baseline);
        self.content.last_baseline = Some(baseline);
        self.y += height;
        self.line += 1;
    }
}

fn outer_height(b: &LayoutBox) -> f32 {
    b.bounds.height + b.style.margin.top + b.style.margin.bottom
}

/// Distance from the top of the margin box to the point that sits on the
/// baseline of the line; `None` if the box is aligned with the line itself.
fn baseline_offset(b: &LayoutBox, line: &InlineStyle) -> Option<f32> {
    let height = outer_height(b);
    match b.style.vertical_align {
        VerticalAlign::Top | VerticalAlign::TextTop => return None,
        VerticalAlign::Bottom => return None,
        // Middle of the box at half the height of a lowercase letter.
        VerticalAlign::Middle => return Some(height / 2.0 + 0.25 * line.font_size),
        _ => {}
    }
    let shift = match b.style.vertical_align {
        VerticalAlign::Super => 0.4 * line.font_size,
        VerticalAlign::Sub => -0.2 * line.font_size,
        _ => 0.0,
    };
    let own = if b.tag.as_deref() == Some("input") && b.baseline(true).is_none() {
        // Where the text of the field is painted.
        Some(b.bounds.y + b.bounds.height / 2.0 + (ASCENT - 0.5) * b.style.font_size)
    } else if b.style.overflow == css_style::style::Overflow::Visible {
        b.baseline(true)
    } else {
        None
    };
    Some(own.map_or(height, |y| y - b.bounds.y + b.style.margin.top) + shift)
}
