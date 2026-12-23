//! Tabs and toolbar: back, forward, reload and the address field.

use css::Color;
use lite_engine::css_style::css;
use paint::paint::{FontChoice, FontRasterizer, PaintCommand};

const TABS: i32 = 30;
pub const HEIGHT: i32 = TABS + 36;
const BUTTON: f64 = 36.0;
const MAX_TAB: f64 = 210.0;
/// Text size of the address.
const SIZE: f32 = 15.0;
const FIELD: f32 = 3.0 * BUTTON as f32;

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
}

pub struct TabLabel {
    pub title: String,
    pub loading: bool,
}

#[derive(Default)]
pub struct AddressBar {
    pub text: String,
    pub focused: bool,
    /// All of it is selected: the next typed character replaces it.
    replace: bool,
    /// In characters.
    caret: usize,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    /// Before the text, if it is not an address.
    pub label: &'static str,
    /// Something to tell the user, on the right.
    pub notice: String,
}

fn tab_width(width: u32, tabs: usize) -> f64 {
    ((f64::from(width) - 34.0) / tabs.max(1) as f64).clamp(24.0, MAX_TAB)
}

fn advance(c: char, size: f32) -> f32 {
    let font = FontRasterizer::shared();
    font.map_or(size * 0.55, |f| {
        f.advance(c, size, FontChoice::SANS, false, false)
    })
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

impl AddressBar {
    /// What is under a window position, if it is inside the bar.
    pub fn hit(&self, x: f64, y: f64, width: u32, tabs: usize) -> Option<Hit> {
        if y >= f64::from(HEIGHT) {
            return None;
        }
        if y < f64::from(TABS) {
            let w = tab_width(width, tabs);
            let i = (x / w) as usize;
            return Some(if i >= tabs {
                Hit::NewTab
            } else if w > 60.0 && x - i as f64 * w > w - 24.0 {
                Hit::CloseTab(i)
            } else {
                Hit::Tab(i)
            });
        }
        Some(match (x / BUTTON) as usize {
            0 => Hit::Back,
            1 => Hit::Forward,
            2 => Hit::Reload,
            _ => {
                let mut left = x as f32 - FIELD - 8.0;
                let skip = self.skipped(width);
                let mut at = skip;
                for c in self.text.chars().skip(skip) {
                    let w = advance(c, SIZE);
                    if left < w / 2.0 {
                        break;
                    }
                    left -= w;
                    at += 1;
                }
                Hit::Address(at)
            }
        })
    }

    pub fn focus(&mut self) {
        self.focused = true;
        self.replace = true;
        self.caret = self.text.chars().count();
    }

    pub fn put_caret(&mut self, at: usize) {
        self.replace = false;
        self.caret = at.min(self.text.chars().count());
    }

    pub fn show(&mut self, url: &str) {
        self.text = if url == "about:blank" {
            String::new()
        } else {
            url.to_string()
        };
        self.caret = self.text.chars().count();
        self.focused = false;
    }

    fn byte(&self, at: usize) -> usize {
        let place = self.text.char_indices().nth(at);
        place.map_or(self.text.len(), |(i, _)| i)
    }

    pub fn type_text(&mut self, text: &str) {
        if std::mem::take(&mut self.replace) {
            self.text.clear();
            self.caret = 0;
        }
        let new: String = text.chars().filter(|c| !c.is_control()).collect();
        self.text.insert_str(self.byte(self.caret), &new);
        self.caret += new.chars().count();
    }

    pub fn erase(&mut self, forward: bool) {
        if std::mem::take(&mut self.replace) {
            self.text.clear();
            self.caret = 0;
            return;
        }
        if !forward {
            if self.caret == 0 {
                return;
            }
            self.caret -= 1;
        }
        let at = self.byte(self.caret);
        if at < self.text.len() {
            self.text.remove(at);
        }
    }

    pub fn step(&mut self, forward: bool) {
        let to = if forward {
            self.caret + 1
        } else {
            self.caret.saturating_sub(1)
        };
        self.put_caret(to);
    }

    pub fn select_all(&mut self) {
        self.replace = true;
    }

    /// Characters out of sight on the left, so that the caret is not.
    fn skipped(&self, width: u32) -> usize {
        if !self.focused {
            return 0;
        }
        let room = width as f32 - FIELD - 30.0;
        let before: Vec<char> = self.text.chars().take(self.caret).collect();
        let mut used = 0.0;
        let fits = before.iter().rev().take_while(|c| {
            used += advance(**c, SIZE);
            used < room
        });
        before.len() - fits.count()
    }

    pub fn commands(&self, width: u32, tabs: &[TabLabel], active: usize) -> Vec<PaintCommand> {
        let w = width as f32;
        let rect = |x, y, w: f32, h, color| PaintCommand::Rect {
            x,
            y,
            w: w.max(0.0),
            h,
            color,
        };
        let text = |x, y, text: String, font_size, color| PaintCommand::Text {
            x,
            y,
            text,
            color,
            font_size,
            font_weight: 400,
            italic: false,
            family: FontChoice::SANS,
            spacing: (0.0, 0.0),
        };
        let (ink, faint) = (Color::rgb(40, 40, 40), Color::rgb(170, 172, 176));
        let light = Color::rgb(244, 245, 247);
        let (top, h) = (TABS as f32, HEIGHT as f32);
        let mut out = vec![
            rect(0.0, 0.0, w, top, Color::rgb(214, 217, 222)),
            rect(0.0, top, w, h - top, light),
            rect(0.0, h - 1.0, w, 1.0, Color::rgb(200, 203, 208)),
        ];
        let each = tab_width(width, tabs.len()) as f32;
        for (i, t) in tabs.iter().enumerate() {
            let x = i as f32 * each;
            if i == active {
                out.push(rect(x, 3.0, each - 1.0, top - 3.0, light));
            } else {
                out.push(rect(x + each - 1.0, 8.0, 1.0, top - 14.0, faint));
            }
            let title = if t.loading {
                format!("… {}", t.title)
            } else {
                t.title.clone()
            };
            let close = each > 60.0;
            let room = each - if close { 36.0 } else { 12.0 };
            out.push(text(x + 8.0, 9.0, fit(&title, 13.0, room), 13.0, ink));
            if close {
                out.push(text(x + each - 19.0, 8.0, "×".into(), 15.0, ink));
            }
        }
        out.push(text(
            tabs.len() as f32 * each + 10.0,
            6.0,
            "+".into(),
            18.0,
            ink,
        ));

        let y = top + 9.0;
        let color = |on| if on { ink } else { faint };
        out.push(text(12.0, y, "‹".into(), 20.0, color(self.back)));
        out.push(text(48.0, y, "›".into(), 20.0, color(self.forward)));
        let reload = if self.loading { "…" } else { "R" };
        out.push(text(83.0, y + 2.0, reload.into(), SIZE, ink));

        out.push(rect(
            FIELD,
            top + 5.0,
            w - FIELD - 6.0,
            25.0,
            Color::rgb(255, 255, 255),
        ));
        let skip = self.skipped(width);
        let rest: String = self.text.chars().skip(skip).collect();
        let shown = fit(&rest, SIZE, w - FIELD - 24.0);
        let size = |t: &str| t.chars().map(|c| advance(c, SIZE)).sum::<f32>();
        if self.focused && self.replace {
            let blue = Color::rgb(190, 215, 255);
            out.push(rect(FIELD + 8.0, top + 8.0, size(&shown), 19.0, blue));
        }
        if self.focused {
            let before: String = self.text.chars().take(self.caret).skip(skip).collect();
            let x = (FIELD + 8.0 + size(&before)).round();
            out.push(rect(x, top + 8.0, 1.0, 19.0, ink));
        }
        out.push(text(FIELD + 8.0, y + 1.0, shown, SIZE, ink));
        let notice = [self.label, &self.notice].join(" ");
        let notice = fit(notice.trim(), 13.0, (w - FIELD) / 2.0);
        if !notice.is_empty() {
            let wide = notice.chars().map(|c| advance(c, 13.0)).sum::<f32>();
            let x = w - wide - 14.0;
            out.push(rect(
                x - 6.0,
                top + 7.0,
                wide + 12.0,
                21.0,
                Color::rgb(255, 244, 205),
            ));
            out.push(text(x, y + 2.0, notice, 13.0, ink));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_replaces_after_focus() {
        let mut bar = AddressBar::default();
        bar.show("https://a.com");
        bar.focus();
        bar.type_text("b");
        bar.type_text(".ç\r");
        assert_eq!(bar.text, "b.ç");
        bar.erase(false);
        bar.step(false);
        bar.type_text("é");
        assert_eq!(bar.text, "bé.");
        bar.erase(true);
        assert_eq!(bar.text, "bé");
    }

    #[test]
    fn places() {
        let bar = AddressBar::default();
        let hit = |x, y| bar.hit(x, y, 800, 2);
        assert_eq!(hit(5.0, 5.0), Some(Hit::Tab(0)));
        assert_eq!(hit(MAX_TAB * 2.0 - 5.0, 5.0), Some(Hit::CloseTab(1)));
        assert_eq!(hit(MAX_TAB * 2.0 + 5.0, 5.0), Some(Hit::NewTab));
        assert_eq!(hit(5.0, 40.0), Some(Hit::Back));
        assert_eq!(hit(200.0, 40.0), Some(Hit::Address(0)));
        assert_eq!(hit(5.0, 66.0), None);
    }
}
