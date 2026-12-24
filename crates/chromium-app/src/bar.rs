//! Tabs, toolbar, bookmarks and the page of a new tab, drawn here: they need
//! no process of Chromium.

use std::sync::Arc;

use css_style::css::Color;
use css_style::style::BorderRadius;
use lite_common::Rect;
use paint::image::Image;
use paint::paint::{FontChoice, FontRasterizer, ImageSource, PaintCommand};

use crate::field::Field;

const STRIP: f32 = 41.0;
const TOOLS: f32 = 44.0;
const MARKS: f32 = 34.0;
const LEFT: f32 = 8.0;
const CAPTION: f32 = 46.0;
const MAX_TAB: f32 = 240.0;
const MARK: f32 = 150.0;
const FIELD: f32 = 128.0;
const TEXT: f32 = 14.0;
const TILE: (f32, f32) = (116.0, 104.0);
const TILES: usize = 4;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Hit {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Back,
    Forward,
    Reload,
    /// Which character is there.
    Address(usize),
    Star,
    Downloads,
    Menu,
    Bookmark(usize),
    Minimize,
    Maximize,
    Close,
    Search,
    Tile(usize),
    Nothing,
}

#[derive(Default)]
pub struct Label {
    pub title: String,
    pub icon: Option<Arc<Image>>,
    pub loading: bool,
    /// Resting: it uses little or no memory.
    pub asleep: bool,
}

#[derive(Default)]
pub struct Bar {
    /// Size of the window, in units of the design.
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub dark: bool,
    pub maximized: bool,
    pub tabs: Vec<Label>,
    pub active: usize,
    pub field: Field,
    pub focused: bool,
    pub back: bool,
    pub forward: bool,
    pub loading: bool,
    pub starred: bool,
    pub bookmarks: Vec<String>,
    /// Of the page of a new tab; `None` if a page of the web is open.
    pub tiles: Option<Vec<String>>,
    /// What the pointer is over.
    pub over: Option<Hit>,
}

struct Colors {
    strip: Color,
    tool: Color,
    field: Color,
    ink: Color,
    faint: Color,
    hover: Color,
    blue: Color,
    select: Color,
    page: Color,
}

const LIGHT: Colors = Colors {
    strip: Color::rgb(211, 227, 253),
    tool: Color::rgb(255, 255, 255),
    field: Color::rgb(237, 242, 250),
    ink: Color::rgb(31, 31, 31),
    faint: Color::rgb(150, 154, 160),
    hover: Color::rgba(31, 31, 31, 24),
    blue: Color::rgb(11, 87, 208),
    select: Color::rgb(180, 208, 255),
    page: Color::rgb(255, 255, 255),
};

const DARK: Colors = Colors {
    strip: Color::rgb(31, 32, 32),
    tool: Color::rgb(60, 60, 60),
    field: Color::rgb(40, 40, 40),
    ink: Color::rgb(227, 227, 227),
    faint: Color::rgb(130, 132, 136),
    hover: Color::rgba(255, 255, 255, 28),
    blue: Color::rgb(168, 199, 250),
    select: Color::rgb(0, 74, 119),
    page: Color::rgb(32, 33, 36),
};

const BACK: &str = "M20 12H5M11 5.5L4.5 12L11 18.5";
const FORWARD: &str = "M4 12H19M13 5.5L19.5 12L13 18.5";
const RELOAD: &str = "M18.5 9A7.5 7.5 0 1 0 19.5 12M19.5 4.5V9.5H14.5";
const CROSS: &str = "M6 6L18 18M18 6L6 18";
const PLUS: &str = "M12 5V19M5 12H19";
const STAR: &str =
    "M12 3.8L14.5 9.2L20.4 9.9L16 13.9L17.2 19.8L12 16.8L6.8 19.8L8 13.9L3.6 9.9L9.5 9.2Z";
const DOWNLOAD: &str = "M12 4V15M7 10.5L12 15.5L17 10.5M5 19.5H19";
const DOTS: &str = "M12 5V5.1M12 12V12.1M12 19V19.1";
const LINE: &str = "M6 12H18";
const SQUARE: &str = "M6.5 6.5H17.5V17.5H6.5Z";
const SQUARES: &str = "M6 9H15V18H6ZM9 9V6H18V15H15";
const LENS: &str = "M10.5 4.5A6 6 0 1 0 10.5 16.5A6 6 0 1 0 10.5 4.5M15 15L20 20";
const GLOBE: &str = "M12 3.5A8.5 8.5 0 1 0 12 20.5A8.5 8.5 0 1 0 12 3.5M3.5 12H20.5\
    M12 3.5C8 8 8 16 12 20.5M12 3.5C16 8 16 16 12 20.5";
const MOON: &str = "M19 14.5A8 8 0 1 1 9.5 5A6.5 6.5 0 0 0 19 14.5Z";
const WAIT: &str = "M12 4A8 8 0 1 0 20 12";

fn sans() -> FontChoice {
    FontChoice::from_family("Segoe UI, Arial")
}

fn advance(c: char, size: f32) -> f32 {
    let font = FontRasterizer::shared();
    font.map_or(size * 0.55, |f| f.advance(c, size, sans(), false, false))
}

fn measure(text: &str, size: f32) -> f32 {
    text.chars().map(|c| advance(c, size)).sum()
}

/// The start of a text that fits, with "…" if it is not all.
fn fit(text: &str, size: f32, room: f32) -> String {
    let mut used = 0.0;
    for (i, c) in text.char_indices() {
        used += advance(c, size);
        if used > room {
            let cut = text[..i].chars().next_back().map_or(0, char::len_utf8);
            return format!("{}…", &text[..i - cut]);
        }
    }
    text.to_string()
}

fn inside(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

/// Draws in units of the design, on pixels of the screen.
struct Pen {
    out: Vec<PaintCommand>,
    scale: f32,
}

impl Pen {
    fn round(&mut self, r: Rect, radius: [f32; 4], color: Color) {
        let s = self.scale;
        let left = (r.x * s).round();
        let top = (r.y * s).round();
        self.out.push(PaintCommand::RoundedRect {
            x: left,
            y: top,
            w: ((r.x + r.width) * s).round() - left,
            h: ((r.y + r.height) * s).round() - top,
            color,
            radius: BorderRadius {
                top_left: radius[0] * s,
                top_right: radius[1] * s,
                bottom_left: radius[2] * s,
                bottom_right: radius[3] * s,
            },
        });
    }

    fn rect(&mut self, r: Rect, color: Color) {
        self.round(r, [0.0; 4], color);
    }

    /// Text in the middle of the height of a box, from its left edge.
    fn text(&mut self, r: Rect, text: String, size: f32, color: Color) {
        let s = self.scale;
        self.out.push(PaintCommand::Text {
            x: (r.x * s).round(),
            y: ((r.y + (r.height - size * 1.2) / 2.0) * s).round(),
            text,
            color,
            font_size: size * s,
            font_weight: 400,
            italic: false,
            family: sans(),
            spacing: (0.0, 0.0),
        });
    }

    fn centered(&mut self, r: Rect, text: &str, size: f32, color: Color) {
        let text = fit(text, size, r.width);
        let x = r.x + (r.width - measure(&text, size)) / 2.0;
        self.text(Rect::new(x, r.y, r.width, r.height), text, size, color);
    }

    fn image(&mut self, r: Rect, image: Arc<Image>) {
        let s = self.scale;
        let tile = Rect::new(
            (r.x * s).round(),
            (r.y * s).round(),
            (r.width * s).round(),
            (r.height * s).round(),
        );
        self.out.push(PaintCommand::Image {
            x: tile.x,
            y: tile.y,
            w: tile.width,
            h: tile.height,
            tile,
            repeat: (false, false),
            source: ImageSource::Inline(image),
            tint: None,
            fallback: Vec::new(),
        });
    }

    /// A drawing in the middle of a box.
    fn icon(&mut self, r: Rect, path: &str, size: f32, color: Color, filled: bool) {
        let Color { r: red, g, b, .. } = color;
        let ink = format!("rgb({red},{g},{b})");
        let fill = if filled { &ink } else { "none" };
        let wide = if path == DOTS { 3.4 } else { 1.8 };
        let xml = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path d='{path}' \
             fill='{fill}' stroke='{ink}' stroke-width='{wide}' stroke-linecap='round' \
             stroke-linejoin='round'/></svg>"
        );
        let pixels = (size * self.scale).round();
        if let Some(image) = paint::svg::render(&xml, pixels, pixels) {
            let place = Rect::new(
                r.x + (r.width - size) / 2.0,
                r.y + (r.height - size) / 2.0,
                size,
                size,
            );
            self.image(place, image);
        }
    }
}

impl Bar {
    /// How much of the window is above the page.
    pub fn bottom(&self) -> f32 {
        let marks = if self.bookmarks.is_empty() {
            0.0
        } else {
            MARKS
        };
        STRIP + TOOLS + marks
    }

    fn tab(&self, i: usize) -> Rect {
        let room = self.width - LEFT - 3.0 * CAPTION - 80.0;
        let w = (room / self.tabs.len().max(1) as f32).clamp(20.0, MAX_TAB);
        Rect::new(LEFT + i as f32 * w, 6.0, w, STRIP - 6.0)
    }

    fn new_tab(&self) -> Rect {
        let last = self.tab(self.tabs.len());
        Rect::new(last.x + 4.0, 7.0, 28.0, 28.0)
    }

    /// Part of the strip that moves the window: its two sides.
    pub fn grip(&self) -> (f32, f32, f32) {
        let new = self.new_tab();
        (new.x + new.width + 2.0, self.width - 3.0 * CAPTION, STRIP)
    }

    /// Which place a tab that is dragged to `x` should have.
    pub fn place_of(&self, x: f32) -> usize {
        let i = ((x - LEFT) / self.tab(0).width).max(0.0) as usize;
        i.min(self.tabs.len().saturating_sub(1))
    }

    fn closes(&self, i: usize) -> Option<Rect> {
        let t = self.tab(i);
        let room = t.width > 64.0 || (i == self.active && t.width > 44.0);
        room.then(|| Rect::new(t.x + t.width - 27.0, t.y + 8.0, 19.0, 19.0))
    }

    fn address(&self) -> Rect {
        Rect::new(FIELD, STRIP + 5.0, self.width - FIELD - 88.0, 34.0)
    }

    fn mark(&self, i: usize) -> Option<Rect> {
        let r = Rect::new(
            LEFT + i as f32 * MARK,
            STRIP + TOOLS + 1.0,
            MARK - 4.0,
            28.0,
        );
        (i < self.bookmarks.len() && r.x + r.width < self.width).then_some(r)
    }

    fn tile(&self, i: usize) -> Rect {
        let count = self.tiles.as_ref().map_or(0, Vec::len);
        let across = count.clamp(1, TILES) as f32;
        let left = (self.width - across * TILE.0) / 2.0;
        let (x, y) = ((i % TILES) as f32, (i / TILES) as f32);
        let top = self.search().y + 80.0;
        Rect::new(left + x * TILE.0, top + y * TILE.1, TILE.0, TILE.1)
    }

    fn search(&self) -> Rect {
        let w = (self.width - 40.0).min(560.0);
        let top = self.bottom() + ((self.height - self.bottom()) * 0.22).max(60.0) + 60.0;
        Rect::new((self.width - w) / 2.0, top, w, 46.0)
    }

    /// The buttons that do not depend on what is open.
    fn buttons(&self) -> [(Hit, Rect); 8] {
        let tool = |x| Rect::new(x, STRIP + 5.0, 34.0, 34.0);
        let caption = |n: f32| Rect::new(self.width - n * CAPTION, 0.0, CAPTION, STRIP - 1.0);
        let field = self.address();
        let star = Rect::new(field.x + field.width - 34.0, field.y + 2.0, 30.0, 30.0);
        [
            (Hit::Back, tool(6.0)),
            (Hit::Forward, tool(44.0)),
            (Hit::Reload, tool(82.0)),
            (Hit::Star, star),
            (Hit::Downloads, tool(self.width - 80.0)),
            (Hit::Menu, tool(self.width - 42.0)),
            (Hit::Minimize, caption(3.0)),
            (Hit::Close, caption(1.0)),
        ]
    }

    pub fn hit(&self, x: f32, y: f32) -> Hit {
        if y >= self.bottom() {
            let Some(tiles) = &self.tiles else {
                return Hit::Nothing;
            };
            if inside(self.search(), x, y) {
                return Hit::Search;
            }
            let over = (0..tiles.len()).find(|i| inside(self.tile(*i), x, y));
            return over.map_or(Hit::Nothing, Hit::Tile);
        }
        for (hit, r) in self.buttons() {
            if inside(r, x, y) {
                return hit;
            }
        }
        if y < STRIP {
            if x >= self.width - 3.0 * CAPTION {
                return Hit::Maximize;
            }
            if inside(self.new_tab(), x, y) {
                return Hit::NewTab;
            }
            let i = (0..self.tabs.len()).find(|i| {
                let t = self.tab(*i);
                x >= t.x && x < t.x + t.width
            });
            return match i {
                Some(i) if self.closes(i).is_some_and(|r| inside(r, x, y)) => Hit::CloseTab(i),
                Some(i) => Hit::Tab(i),
                None => Hit::Nothing,
            };
        }
        if inside(self.address(), x, y) {
            return Hit::Address(self.character(x));
        }
        let mark =
            (0..self.bookmarks.len()).find(|i| self.mark(*i).is_some_and(|r| inside(r, x, y)));
        mark.map_or(Hit::Nothing, Hit::Bookmark)
    }

    /// Which character of the address is at this place.
    pub fn character(&self, x: f32) -> usize {
        let mut left = x - self.address().x - 16.0;
        let mut at = self.skipped();
        for c in self.field.text().chars().skip(at) {
            let w = advance(c, TEXT);
            if left < w / 2.0 {
                break;
            }
            left -= w;
            at += 1;
        }
        at
    }

    /// Characters out of sight on the left, so that the caret is not.
    fn skipped(&self) -> usize {
        if !self.focused {
            return 0;
        }
        let room = self.address().width - 66.0;
        let before: Vec<char> = self.field.text().chars().take(self.field.caret).collect();
        let mut used = 0.0;
        let fits = before.iter().rev().take_while(|c| {
            used += advance(**c, TEXT);
            used < room
        });
        before.len() - fits.count()
    }

    /// Everything, or only the bar if a page is open below it.
    pub fn draw(&self) -> Vec<PaintCommand> {
        let c = if self.dark { &DARK } else { &LIGHT };
        let mut p = Pen {
            out: Vec::new(),
            scale: self.scale,
        };
        p.rect(Rect::new(0.0, 0.0, self.width, STRIP), c.strip);
        let below = Rect::new(0.0, STRIP, self.width, self.bottom() - STRIP);
        p.rect(below, c.tool);
        self.draw_tabs(&mut p, c);
        self.draw_tools(&mut p, c);
        for (i, name) in self.bookmarks.iter().enumerate() {
            let Some(r) = self.mark(i) else { break };
            if self.over == Some(Hit::Bookmark(i)) {
                p.round(r, [14.0; 4], c.hover);
            }
            p.icon(
                Rect::new(r.x + 6.0, r.y, 18.0, r.height),
                GLOBE,
                16.0,
                c.faint,
                false,
            );
            let text = Rect::new(r.x + 30.0, r.y, r.width - 40.0, r.height);
            p.text(text, fit(name, 12.5, text.width), 12.5, c.ink);
        }
        if let Some(tiles) = &self.tiles {
            self.draw_start(&mut p, c, tiles);
        } else {
            let line = Rect::new(0.0, self.bottom() - 1.0, self.width, 1.0);
            p.rect(line, c.hover);
        }
        p.out
    }

    fn draw_tabs(&self, p: &mut Pen, c: &Colors) {
        for (i, t) in self.tabs.iter().enumerate() {
            let r = self.tab(i);
            if i == self.active {
                p.round(r, [10.0, 10.0, 0.0, 0.0], c.tool);
            } else if matches!(self.over, Some(Hit::Tab(n) | Hit::CloseTab(n)) if n == i) {
                let r = Rect::new(r.x + 2.0, r.y, r.width - 4.0, r.height - 4.0);
                p.round(r, [10.0; 4], c.hover);
            } else if i + 1 != self.active {
                p.rect(
                    Rect::new(r.x + r.width - 1.0, r.y + 9.0, 1.0, 17.0),
                    c.faint,
                );
            }
            let close = self.closes(i);
            let icon = Rect::new(r.x + 10.0, r.y + 9.0, 16.0, 16.0);
            if r.width > 30.0 && (r.width > 60.0 || close.is_none()) {
                match &t.icon {
                    _ if t.loading => p.icon(icon, WAIT, 16.0, c.blue, false),
                    _ if t.asleep => p.icon(icon, MOON, 16.0, c.faint, false),
                    Some(image) => p.image(icon, Arc::clone(image)),
                    None => p.icon(icon, GLOBE, 16.0, c.faint, false),
                }
            }
            let end = close.map_or(r.x + r.width - 6.0, |r| r.x - 2.0);
            let text = Rect::new(r.x + 33.0, r.y, end - r.x - 33.0, r.height);
            if text.width > 12.0 {
                let ink = if t.asleep { c.faint } else { c.ink };
                p.text(text, fit(&t.title, 12.5, text.width - 6.0), 12.5, ink);
            }
            if let Some(r) = close {
                if self.over == Some(Hit::CloseTab(i)) {
                    p.round(r, [9.5; 4], c.hover);
                }
                p.icon(r, CROSS, 14.0, c.ink, false);
            }
        }
        let new = self.new_tab();
        if self.over == Some(Hit::NewTab) {
            p.round(new, [14.0; 4], c.hover);
        }
        p.icon(new, PLUS, 18.0, c.ink, false);
    }

    fn draw_tools(&self, p: &mut Pen, c: &Colors) {
        let field = self.address();
        if self.focused {
            let ring = Rect::new(field.x - 2.0, field.y - 2.0, field.width + 4.0, 38.0);
            p.round(ring, [19.0; 4], c.blue);
        }
        p.round(
            field,
            [17.0; 4],
            if self.focused { c.tool } else { c.field },
        );
        let maximize = Rect::new(self.width - 2.0 * CAPTION, 0.0, CAPTION, STRIP - 1.0);
        for (hit, r) in self
            .buttons()
            .into_iter()
            .chain([(Hit::Maximize, maximize)])
        {
            let caption = matches!(hit, Hit::Minimize | Hit::Maximize | Hit::Close);
            let over = self.over == Some(hit);
            let mut ink = c.ink;
            if over && hit == Hit::Close {
                p.rect(r, Color::rgb(196, 43, 28));
                ink = Color::rgb(255, 255, 255);
            } else if over {
                p.round(r, [if caption { 0.0 } else { r.height / 2.0 }; 4], c.hover);
            }
            let (path, size) = match hit {
                Hit::Back => (BACK, 20.0),
                Hit::Forward => (FORWARD, 20.0),
                Hit::Reload if self.loading => (CROSS, 20.0),
                Hit::Reload => (RELOAD, 20.0),
                Hit::Star => (STAR, 18.0),
                Hit::Downloads => (DOWNLOAD, 19.0),
                Hit::Menu => (DOTS, 18.0),
                Hit::Minimize => (LINE, 16.0),
                Hit::Maximize if self.maximized => (SQUARES, 16.0),
                Hit::Maximize => (SQUARE, 16.0),
                _ => (CROSS, 16.0),
            };
            let off = (hit == Hit::Back && !self.back) || (hit == Hit::Forward && !self.forward);
            let star = hit == Hit::Star && self.starred;
            let ink = if off {
                c.faint
            } else if star {
                c.blue
            } else {
                ink
            };
            p.icon(r, path, size, ink, star);
        }

        let text = Rect::new(field.x + 16.0, field.y, field.width - 58.0, field.height);
        let skip = self.skipped();
        let all = self.field.text();
        if all.is_empty() && !self.focused {
            let hint = "Pesquise no Google ou digite um endereço".to_string();
            return p.text(text, hint, TEXT, c.faint);
        }
        let rest: String = all.chars().skip(skip).collect();
        let shown = if self.focused {
            let mut used = 0.0;
            let fits = rest.chars().take_while(|c| {
                used += advance(*c, TEXT);
                used <= text.width
            });
            fits.collect()
        } else {
            let plain = rest.strip_prefix("https://").unwrap_or(&rest);
            fit(
                plain.strip_prefix("www.").unwrap_or(plain),
                TEXT,
                text.width,
            )
        };
        if self.focused {
            let to = |at: usize| {
                let part = shown.chars().take(at.saturating_sub(skip));
                text.x + part.map(|c| advance(c, TEXT)).sum::<f32>()
            };
            let r = self.field.range();
            if r.is_empty() {
                let caret = Rect::new(to(r.start), text.y + 8.0, 1.0, 18.0);
                p.rect(caret, c.ink);
            } else {
                let (from, end) = (to(r.start), to(r.end));
                p.rect(Rect::new(from, text.y + 7.0, end - from, 20.0), c.select);
            }
        }
        p.text(text, shown, TEXT, c.ink);
    }

    fn draw_start(&self, p: &mut Pen, c: &Colors, tiles: &[String]) {
        let top = self.bottom();
        p.rect(Rect::new(0.0, top, self.width, self.height - top), c.page);
        let search = self.search();
        let name = Rect::new(0.0, search.y - 84.0, self.width, 60.0);
        p.centered(name, "Rusty Browser", 40.0, c.ink);
        p.round(search, [23.0; 4], c.field);
        let lens = Rect::new(search.x + 12.0, search.y, 28.0, search.height);
        p.icon(lens, LENS, 20.0, c.faint, false);
        let hint = Rect::new(search.x + 50.0, search.y, search.width, search.height);
        p.text(
            hint,
            "Pesquise no Google ou digite um endereço".into(),
            15.0,
            c.faint,
        );
        for (i, name) in tiles.iter().enumerate() {
            let r = self.tile(i);
            if self.over == Some(Hit::Tile(i)) {
                p.round(r, [12.0; 4], c.hover);
            }
            let disc = Rect::new(r.x + (r.width - 48.0) / 2.0, r.y + 14.0, 48.0, 48.0);
            p.round(disc, [24.0; 4], c.field);
            let letter = name
                .chars()
                .next()
                .unwrap_or(' ')
                .to_uppercase()
                .to_string();
            p.centered(disc, &letter, 20.0, c.blue);
            let label = Rect::new(r.x + 6.0, r.y + 68.0, r.width - 12.0, 22.0);
            p.centered(label, name, 12.5, c.ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(tabs: usize) -> Bar {
        Bar {
            width: 1000.0,
            height: 700.0,
            scale: 1.25,
            tabs: (0..tabs).map(|_| Label::default()).collect(),
            ..Bar::default()
        }
    }

    #[test]
    fn places() {
        let mut b = bar(2);
        assert_eq!(b.hit(20.0, 20.0), Hit::Tab(0));
        assert_eq!(b.hit(LEFT + 2.0 * MAX_TAB - 18.0, 24.0), Hit::CloseTab(1));
        assert_eq!(b.hit(LEFT + 2.0 * MAX_TAB + 15.0, 20.0), Hit::NewTab);
        assert_eq!(b.hit(999.0, 0.0), Hit::Close);
        assert_eq!(b.hit(930.0, 10.0), Hit::Maximize);
        assert_eq!(b.hit(20.0, 60.0), Hit::Back);
        assert_eq!(b.hit(300.0, 60.0), Hit::Address(0));
        assert_eq!(b.hit(300.0, 300.0), Hit::Nothing);
        assert_eq!(b.place_of(-50.0), 0);
        assert_eq!(b.place_of(9999.0), 1);
        b.bookmarks.push("a".into());
        assert_eq!(b.hit(20.0, STRIP + TOOLS + 9.0), Hit::Bookmark(0));
        b.tiles = Some(vec!["x".into()]);
        let t = b.tile(0);
        assert_eq!(b.hit(t.x + 5.0, t.y + 5.0), Hit::Tile(0));
    }

    /// With any number of tabs, they stay clear of the window's buttons.
    #[test]
    fn many_tabs() {
        for n in [1, 5, 20, 37] {
            let b = bar(n);
            let new = b.new_tab();
            assert!(new.x + new.width <= 1000.0 - 3.0 * CAPTION, "{n}");
            assert_eq!(b.hit(b.tab(n - 1).x + 3.0, 20.0), Hit::Tab(n - 1));
        }
        assert!(!bar(3).draw().is_empty());
    }
}
