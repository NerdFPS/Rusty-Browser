//! Compositor: turns page + damage into pixels of the window buffer.
//!
//! There is no page-sized or even viewport-sized backing store here. The
//! window buffer itself keeps the previous frame, so a frame costs only the
//! damaged rectangles (plus a move of the kept rows when scrolling).

use bounded_cache::{InvalidationEvent, InvalidationReason, InvalidationSink};
use incremental_render::{
    DamageConfig, DamageStats, DamageTracker, EvictionDamage, InvalidationBridge,
    ResourceUsageIndex,
};
use lite_common::{IntRect, NodeId, Rect, ResourceKey, ResourceKind};
use lite_engine::css_style::css::Color;
use lite_engine::css_style::style::CursorType;
use lite_engine::RenderedPage;
use paint::paint::{paint, paint_region, Canvas, FontRasterizer, ImageSource, PaintCommand};

/// What changed in the window buffer, in window pixels.
#[derive(Debug, PartialEq, Eq)]
pub struct Presented {
    pub rects: Vec<IntRect>,
}

/// A character of a text of the page: command and position in it.
type TextPoint = (usize, usize);

pub struct View {
    width: i32,
    height: i32,
    /// Height of the toolbar above the page.
    bar_height: i32,
    bar: Vec<PaintCommand>,
    bar_dirty: bool,
    page: Option<RenderedPage>,
    usage: ResourceUsageIndex,
    damage: DamageTracker,
    touched: Vec<NodeId>,
    /// Scroll position of the pixels now in the window buffer.
    painted_scroll: i32,
    /// Where the selection of text began and where it is now.
    selection: Option<(TextPoint, TextPoint)>,
    /// Drawn over the selected text.
    marks: Vec<PaintCommand>,
    /// Images in the part that does not scroll.
    fixed_images: Vec<ResourceKey>,
}

impl View {
    pub fn new(width: u32, height: u32, bar_height: i32) -> Self {
        let (width, height) = (width as i32, height as i32);
        let content = IntRect::new(0, 0, width, (height - bar_height).max(0));
        Self {
            width,
            height,
            bar_height,
            bar: Vec::new(),
            bar_dirty: true,
            page: None,
            usage: ResourceUsageIndex::new(),
            damage: DamageTracker::new(content, DamageConfig::default()),
            touched: Vec::new(),
            painted_scroll: 0,
            selection: None,
            marks: Vec::new(),
            fixed_images: Vec::new(),
        }
    }

    pub fn title(&self) -> Option<&str> {
        self.page.as_ref()?.title.as_deref()
    }

    /// Paint all of it again.
    pub fn mark_full(&mut self) {
        self.damage.mark_full();
        self.bar_dirty = true;
    }

    pub fn scroll(&self) -> i32 {
        self.damage.viewport().y
    }

    pub fn content_height(&self) -> i32 {
        self.damage.viewport().height
    }

    pub fn damage_stats(&self) -> DamageStats {
        self.damage.stats()
    }

    pub fn is_dirty(&self) -> bool {
        self.bar_dirty || !self.damage.is_empty()
    }

    pub fn set_bar(&mut self, commands: Vec<PaintCommand>) {
        self.bar = commands;
        self.bar_dirty = true;
    }

    /// Show `page`. `same`: the document of the page before, changed or laid
    /// out again. Then only what is different becomes dirty.
    pub fn set_page(&mut self, page: RenderedPage, same: bool) {
        self.usage.clear();
        self.fixed_images.clear();
        for (i, cmd) in page.commands.iter().chain(&page.fixed.commands).enumerate() {
            if let PaintCommand::Image {
                x,
                y,
                w,
                h,
                source: ImageSource::Cached { key, .. },
                ..
            } = cmd
            {
                if i < page.commands.len() {
                    self.usage
                        .record(*key, NodeId(i as u32), Rect::new(*x, *y, *w, *h));
                } else {
                    self.fixed_images.push(*key);
                }
            }
        }
        let old = self.page.take().filter(|o| same && o.width == page.width);
        if old.as_ref().is_none_or(|o| o.commands != page.commands) {
            self.select(None);
        }
        match &old {
            Some(old) => {
                let scroll = self.scroll();
                self.damage_changes(&old.commands, &page.commands, 0);
                self.damage_changes(&old.fixed.commands, &page.fixed.commands, scroll);
            }
            None => self.damage.mark_full(),
        }
        self.page = Some(page);
        self.scroll_to(if same { self.scroll() } else { 0 });
    }

    /// Mark what is not the same in two lists of commands, `down` pixels
    /// below where they say.
    fn damage_changes(&mut self, old: &[PaintCommand], new: &[PaintCommand], down: i32) {
        let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let (old, new) = (&old[start..], &new[start..]);
        let backwards = old.iter().rev().zip(new.iter().rev());
        let end = backwards.take_while(|(a, b)| a == b).count();
        let (old, new) = (&old[..old.len() - end], &new[..new.len() - end]);
        let layer =
            |c: &PaintCommand| matches!(c, PaintCommand::PushLayer { .. } | PaintCommand::PopLayer);
        let pairs = old.len() == new.len();
        // A layer changes everything in it.
        let whole = |list: &[PaintCommand], other: &[PaintCommand]| {
            list.iter()
                .zip(other)
                .position(|(a, b)| a != b && (layer(a) || layer(b)))
                .unwrap_or(list.len())
        };
        let safe = if pairs { whole(old, new) } else { 0 };
        for (list, other) in [(old, new), (new, old)] {
            for (i, c) in list.iter().enumerate() {
                if i < safe && *c == other[i] {
                    continue;
                }
                match c.bounds() {
                    Some(b) => {
                        self.damage.mark(b.to_covering_int().translate(0, down));
                    }
                    None if matches!(c, PaintCommand::PopLayer) => {}
                    None => return self.damage.mark_full(),
                }
            }
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width as i32;
        self.height = height as i32;
        self.damage
            .resize(self.width, (self.height - self.bar_height).max(0));
        self.bar_dirty = true;
        self.scroll_to(self.scroll());
    }

    pub fn scroll_to(&mut self, y: i32) {
        let page_height = self.page.as_ref().map_or(0, |p| p.height as i32);
        let max = (page_height - self.content_height()).max(0);
        let (old, new) = (self.scroll(), y.clamp(0, max));
        if old == new {
            return;
        }
        // What does not scroll is moved away with the rest: paint it where it
        // went and where it should be.
        self.mark_fixed(0);
        self.damage.scroll_to(new);
        self.mark_fixed(old - self.painted_scroll);
        if new != self.painted_scroll {
            self.mark_fixed(self.painted_scroll - new);
        }
        self.mark_fixed(0);
    }

    /// Damage the places of the fixed boxes, moved down by `dy`.
    fn mark_fixed(&mut self, dy: i32) {
        let Some(page) = &self.page else {
            return;
        };
        let down = self.damage.viewport().y + dy;
        for c in &page.fixed.commands {
            if let Some(b) = c.bounds() {
                self.damage.mark(b.to_covering_int().translate(0, down));
            }
        }
    }

    pub fn scroll_by(&mut self, dy: i32) {
        self.scroll_to(self.scroll().saturating_add(dy));
    }

    /// A background image load finished: only its own bounds become dirty.
    pub fn image_loaded(&mut self, key: ResourceKey) {
        if self.fixed_images.contains(&key) {
            self.mark_fixed(0);
        }
        self.bridge().resource_invalidated(InvalidationEvent {
            key,
            kind: ResourceKind::Image,
            reason: InvalidationReason::Loaded,
        });
    }

    /// Cache to renderer contract: forward evictions and reloads.
    pub fn apply_cache_events(&mut self) {
        paint::image::flush_image_events(&mut self.bridge());
        // Network events never affect pixels: only decoded images are painted.
        net::cache::drain_events();
    }

    fn bridge(&mut self) -> InvalidationBridge<'_> {
        self.touched.clear();
        InvalidationBridge {
            usage: &self.usage,
            damage: &mut self.damage,
            on_evict: EvictionDamage::Lazy,
            touched: &mut self.touched,
        }
    }

    /// Position in the window, in the part where the page is.
    fn inside(&self, x: f64, y: f64) -> Option<(f32, f32)> {
        let y = y - f64::from(self.bar_height);
        (y >= 0.0).then_some((x as f32, y as f32))
    }

    /// Element under a window position, and the pointer that it wants.
    pub fn hit(&self, x: f64, y: f64) -> Option<(u32, CursorType)> {
        let (x, y) = self.inside(x, y)?;
        let page = self.page.as_ref()?;
        let up = self.scroll() as f32;
        // Last painted is on top.
        let fixed = page.fixed.hits.iter().rev();
        let mut all = fixed
            .map(|h| (h, y))
            .chain(page.hits.iter().rev().map(|h| (h, y + up)));
        let (h, _) = all.find(|(h, y)| h.rect.contains(x, *y))?;
        Some((h.uid, h.cursor))
    }

    /// Box under a position that can scroll in a direction by itself.
    pub fn scroller_at(&self, x: f64, y: f64, dx: f32, dy: f32) -> Option<u32> {
        let (x, y) = self.inside(x, y)?;
        let page = self.page.as_ref()?;
        let up = self.scroll() as f32;
        let fixed = page.fixed.scrollers.iter().rev();
        let all = fixed
            .map(|s| (s, y))
            .chain(page.scrollers.iter().rev().map(|s| (s, y + up)));
        let room = |by: f32, at: f32, max: f32| (by > 0.0 && at < max) || (by < 0.0 && at > 0.0);
        all.filter(|(s, y)| s.rect.contains(x, *y))
            .find(|(s, _)| room(dx, s.at.0, s.max.0) || room(dy, s.at.1, s.max.1))
            .map(|(s, _)| s.uid)
    }

    /// Character of a text at, or before, a window position.
    fn text_at(&self, x: f64, y: f64) -> Option<TextPoint> {
        let x = x as f32;
        let y = (y - f64::from(self.bar_height)) as f32 + self.scroll() as f32;
        let page = self.page.as_ref()?;
        let mut best: Option<(f32, f32, usize)> = None;
        for (i, c) in page.commands.iter().enumerate() {
            let PaintCommand::Text {
                x: left,
                y: top,
                font_size,
                ..
            } = c
            else {
                continue;
            };
            let away = |v: f32, a: f32, b: f32| (a - v).max(v - b).max(0.0);
            let down = away(y, *top - 2.0, top + font_size * 1.3);
            if best.is_some_and(|(dy, ..)| down > dy) {
                continue;
            }
            let right = left + width_of(c, usize::MAX);
            let far = (down, away(x, *left, right));
            if best.is_none_or(|(dy, dx, _)| far < (dy, dx)) {
                best = Some((far.0, far.1, i));
            }
        }
        let (_, _, i) = best?;
        let PaintCommand::Text { x: left, text, .. } = &page.commands[i] else {
            return None;
        };
        let count = text.chars().count();
        let n = (0..count).find(|n| {
            let middle =
                (width_of(&page.commands[i], *n) + width_of(&page.commands[i], n + 1)) / 2.0;
            x < left + middle
        });
        Some((i, n.unwrap_or(count)))
    }

    /// Select the text between two window positions.
    pub fn select_between(&mut self, from: (f64, f64), to: (f64, f64)) {
        let ends = self.text_at(from.0, from.1).zip(self.text_at(to.0, to.1));
        self.select(ends);
    }

    /// Select the word at a window position, or all of the piece of text.
    pub fn select_word(&mut self, at: (f64, f64), all: bool) {
        let Some((i, n)) = self.text_at(at.0, at.1) else {
            return;
        };
        let Some(PaintCommand::Text { text, .. }) = self.page.as_ref().map(|p| &p.commands[i])
        else {
            return;
        };
        let text: Vec<char> = text.chars().collect();
        let part = |c: &char| all || c.is_alphanumeric() || *c == '_';
        let start = n - text[..n].iter().rev().take_while(|c| part(c)).count();
        let end = n + text[n..].iter().take_while(|c| part(c)).count();
        self.select((start < end).then_some(((i, start), (i, end))));
    }

    /// Select the next place (or the one before) with this text and bring it
    /// into view. Which one it is, and of how many.
    pub fn find(&mut self, needle: &str, back: bool) -> Option<(usize, usize)> {
        let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
        let needle: Vec<char> = needle.trim().chars().map(lower).collect();
        let page = self.page.as_ref().filter(|_| !needle.is_empty())?;
        let mut all: Vec<(char, TextPoint)> = Vec::new();
        for (i, c) in page.commands.iter().enumerate() {
            if let PaintCommand::Text { text, .. } = c {
                // Pieces of a line may or may not have a space between them.
                if all.last().is_some_and(|l| l.0 != ' ') && !text.starts_with(' ') {
                    all.push((' ', (i, 0)));
                }
                all.extend(text.chars().enumerate().map(|(n, c)| (lower(c), (i, n))));
            }
        }
        let places: Vec<(TextPoint, TextPoint)> = all
            .windows(needle.len())
            .filter(|w| w.iter().map(|c| c.0).eq(needle.iter().copied()))
            .map(|w| {
                let (i, n) = w[w.len() - 1].1;
                (w[0].1, (i, n + 1))
            })
            .collect();
        let now = self.selection.map(|(a, b)| a.min(b));
        let at = if back {
            let before = places.iter().rposition(|p| now.is_some_and(|n| p.0 < n));
            before.unwrap_or(places.len().checked_sub(1)?)
        } else {
            let after = places.iter().position(|p| now.is_none_or(|n| p.0 > n));
            after.unwrap_or(0)
        };
        let place = *places.get(at)?;
        if let PaintCommand::Text { y, .. } = &page.commands[place.0 .0] {
            let (y, height) = (*y as i32, self.damage.viewport().height);
            if y < self.scroll() || y + 40 > self.scroll() + height {
                self.scroll_to(y - height / 3);
            }
        }
        self.select(Some(place));
        Some((at + 1, places.len()))
    }

    pub fn select_all(&mut self) {
        let commands = self.page.as_ref().map_or(&[][..], |p| &p.commands);
        let is_text = |c: &PaintCommand| matches!(c, PaintCommand::Text { .. });
        let first = commands.iter().position(is_text);
        let last = commands.iter().rposition(is_text);
        self.select(first.zip(last).map(|(a, b)| ((a, 0), (b, usize::MAX))));
    }

    pub fn select(&mut self, selection: Option<(TextPoint, TextPoint)>) {
        if self.selection == selection {
            return;
        }
        self.selection = selection;
        let old = std::mem::take(&mut self.marks);
        self.marks = self
            .selected()
            .filter_map(|(c, a, b)| {
                let PaintCommand::Text {
                    x, y, font_size, ..
                } = c
                else {
                    return None;
                };
                let start = width_of(c, a);
                Some(PaintCommand::Rect {
                    x: x + start,
                    y: y - 2.0,
                    w: width_of(c, b) - start,
                    h: font_size * 1.3,
                    color: Color {
                        a: 80,
                        ..Color::rgb(30, 110, 255)
                    },
                })
            })
            .collect();
        for c in old.iter().chain(&self.marks) {
            if let Some(b) = c.bounds() {
                self.damage.mark(b.to_covering_int());
            }
        }
    }

    /// Selected texts, from which to which character.
    fn selected(&self) -> impl Iterator<Item = (&PaintCommand, usize, usize)> {
        let ends = self.page.as_ref().zip(self.selection);
        ends.into_iter().flat_map(|(page, (a, b))| {
            let (a, b) = (a.min(b), a.max(b));
            let all = page.commands.iter().enumerate();
            all.skip(a.0).take(b.0 + 1 - a.0).filter_map(move |(i, c)| {
                let PaintCommand::Text { text, .. } = c else {
                    return None;
                };
                let end = text.chars().count();
                let from = if i == a.0 { a.1 } else { 0 };
                let to = if i == b.0 { b.1.min(end) } else { end };
                (from < to).then_some((c, from, to))
            })
        })
    }

    pub fn selected_text(&self) -> String {
        let mut out = String::new();
        // Right end and top of the text before.
        let mut last: Option<(f32, f32, f32)> = None;
        for (c, a, b) in self.selected() {
            let PaintCommand::Text {
                x,
                y,
                text,
                font_size,
                ..
            } = c
            else {
                continue;
            };
            if let Some((right, top, size)) = last {
                if (y - top).abs() > size * 0.7 {
                    out.push('\n');
                } else if x - right > size * 0.15 && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            out.extend(text.chars().skip(a).take(b - a));
            last = Some((x + width_of(c, usize::MAX), *y, *font_size));
        }
        out
    }

    /// Bring `buf` (0RGB, `width * height`) up to date. `buf_is_previous`:
    /// it still holds the last frame; otherwise everything is repainted.
    /// Returns `None` if nothing had to change.
    pub fn render(
        &mut self,
        buf: &mut [u32],
        buf_is_previous: bool,
        rasterizer: &FontRasterizer,
    ) -> Option<Presented> {
        debug_assert_eq!(buf.len(), self.width as usize * self.height as usize);
        self.apply_cache_events();
        if !buf_is_previous {
            self.damage.mark_full();
            self.bar_dirty = true;
        }
        let mut rects = Vec::new();

        if self.bar_dirty {
            self.bar_dirty = false;
            let bar = IntRect::new(0, 0, self.width, self.bar_height.min(self.height));
            if !bar.is_empty() {
                blit(
                    buf,
                    self.width,
                    &paint_region(&self.bar, rasterizer, bar),
                    0,
                    0,
                );
                rects.push(bar);
            }
        }

        let viewport = self.damage.viewport();
        let moved = viewport.y - self.painted_scroll;
        self.painted_scroll = viewport.y;
        if let Some(frame) = self.damage.take_frame() {
            if !frame.full && moved != 0 {
                let content = &mut buf[self.bar_height as usize * self.width as usize..];
                shift_rows(content, self.width as usize, moved);
            }
            let commands = self.page.as_ref().map_or(&[][..], |p| &p.commands);
            let fixed = self.page.as_ref().map_or(&[][..], |p| &p.fixed.commands);
            for r in frame.rects {
                let mut canvas =
                    paint_region(commands, rasterizer, r.translate(viewport.x, viewport.y));
                paint(&self.marks, &mut canvas, rasterizer);
                // These are in the coordinates of the window.
                (canvas.origin_x, canvas.origin_y) = (r.x, r.y);
                paint(fixed, &mut canvas, rasterizer);
                blit(buf, self.width, &canvas, r.x, r.y + self.bar_height);
            }
            if frame.full || moved != 0 {
                // Few pixels were painted, but all of them moved on screen.
                rects.push(IntRect::new(
                    0,
                    self.bar_height,
                    self.width,
                    viewport.height,
                ));
            } else {
                rects.extend(frame.rects.iter().map(|r| r.translate(0, self.bar_height)));
            }
        }
        (!rects.is_empty()).then_some(Presented { rects })
    }
}

/// Width of the first `n` characters of a text.
fn width_of(c: &PaintCommand, n: usize) -> f32 {
    let PaintCommand::Text {
        text,
        font_size,
        font_weight,
        italic,
        family,
        spacing,
        ..
    } = c
    else {
        return 0.0;
    };
    let font = FontRasterizer::shared();
    let advance = |c: char| {
        let own = font.map_or(font_size * 0.55, |f| {
            f.advance(c, *font_size, *family, *font_weight >= 600, *italic)
        });
        own + spacing.0 + if c == ' ' { spacing.1 } else { 0.0 }
    };
    text.chars().take(n).map(advance).sum()
}

/// Move rows up by `dy` (down if negative), as a scroll does.
fn shift_rows(content: &mut [u32], width: usize, dy: i32) {
    let n = dy.unsigned_abs() as usize * width;
    if n >= content.len() {
        return;
    }
    let keep = content.len() - n;
    if dy > 0 {
        content.copy_within(n.., 0);
    } else {
        content.copy_within(..keep, n);
    }
}

fn blit(buf: &mut [u32], buf_width: i32, canvas: &Canvas, x: i32, y: i32) {
    if canvas.width == 0 {
        return;
    }
    let w = canvas.width as usize;
    let rows = canvas.pixels.chunks_exact(w * 4);
    for (i, src) in rows.enumerate() {
        let start = (y as usize + i) * buf_width as usize + x as usize;
        for (dst, p) in buf[start..start + w].iter_mut().zip(src.as_chunks::<4>().0) {
            *dst = u32::from_be_bytes([0, p[0], p[1], p[2]]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const W: u32 = 300;
    const H: u32 = 200;
    const BAR: i32 = 20;

    fn long_page() -> RenderedPage {
        let mut html = String::from("<body>");
        for i in 0..60 {
            html += &format!(
                "<p style='background:#{:03x}'>Linha {i}</p>",
                (i * 67) % 4096
            );
        }
        lite_engine::layout_page(&html, W)
    }

    /// Pixels a from-scratch render of the same state gives.
    fn from_scratch(view: &View, page: RenderedPage, r: &FontRasterizer) -> Vec<u32> {
        let mut fresh = View::new(W, H, BAR);
        fresh.set_page(page, false);
        fresh.scroll_to(view.scroll());
        let mut buf = vec![0; (W * H) as usize];
        fresh.render(&mut buf, false, r);
        buf
    }

    #[test]
    fn incremental_frames_equal_full_frames() {
        let r = FontRasterizer::new().unwrap();
        let mut view = View::new(W, H, BAR);
        view.set_page(long_page(), false);
        let mut buf = vec![0; (W * H) as usize];
        view.render(&mut buf, false, &r).unwrap();

        // Batches of scrolls between frames, including back-and-forth ones.
        for batch in [
            &[7][..],
            &[40, 13],
            &[-25],
            &[60, -60, 5],
            &[-31, 90],
            &[5000],
            &[-9],
        ] {
            for dy in batch {
                view.scroll_by(*dy);
            }
            view.render(&mut buf, true, &r);
            assert!(buf == from_scratch(&view, long_page(), &r), "{batch:?}");
        }
        let s = view.damage_stats();
        assert!(s.partial_frames >= 4, "{s:?}");
    }

    #[test]
    fn idle_view_does_nothing() {
        let r = FontRasterizer::new().unwrap();
        let mut view = View::new(W, H, BAR);
        view.set_page(long_page(), false);
        let mut buf = vec![0; (W * H) as usize];
        view.render(&mut buf, false, &r);
        assert!(!view.is_dirty());
        assert_eq!(view.render(&mut buf, true, &r), None);
        view.scroll_by(-10); // already at the top
        assert!(!view.is_dirty());
    }

    #[test]
    fn loaded_image_repaints_only_its_bounds() {
        let r = FontRasterizer::new().unwrap();
        let key = ResourceKey::from_url("test:image");
        let page = RenderedPage {
            commands: vec![PaintCommand::Image {
                x: 10.0,
                y: 30.0,
                w: 40.0,
                h: 20.0,
                source: ImageSource::Cached {
                    key,
                    url: Arc::from("test:image"),
                },
                tile: Rect::new(10.0, 30.0, 40.0, 20.0),
                repeat: (false, false),
                tint: None,
                fallback: Vec::new(),
            }],
            width: W,
            height: 400,
            ..RenderedPage::default()
        };
        let mut view = View::new(W, H, BAR);
        view.set_page(page, false);
        let mut buf = vec![0; (W * H) as usize];
        view.render(&mut buf, false, &r);

        view.image_loaded(key);
        let out = view.render(&mut buf, true, &r).unwrap();
        assert_eq!(out.rects, [IntRect::new(10, 30 + BAR, 40, 20)]);

        // Off-screen or unknown resources cost nothing.
        view.scroll_to(150);
        view.render(&mut buf, true, &r);
        view.image_loaded(key);
        view.image_loaded(ResourceKey::from_url("other"));
        assert!(!view.is_dirty());
    }

    #[test]
    fn placeholder_leaves_nothing_behind() {
        let r = FontRasterizer::new().unwrap();
        let file = std::env::temp_dir().join(format!("lite-view-{}.png", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let url: Arc<str> = file.to_string_lossy().into();
        let key = ResourceKey::from_url(&url);
        let page = || RenderedPage {
            commands: vec![PaintCommand::Image {
                x: 10.5,
                y: 30.0,
                w: 40.0,
                h: 20.0,
                source: ImageSource::Cached {
                    key,
                    url: Arc::clone(&url),
                },
                tile: Rect::new(10.5, 30.0, 40.0, 20.0),
                repeat: (false, false),
                tint: None,
                // Larger than the image, like a long alternative text.
                fallback: vec![PaintCommand::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 300.0,
                    h: 400.0,
                    color: lite_engine::css_style::css::Color::rgb(9, 9, 9),
                }],
            }],
            width: W,
            height: 400,
            ..RenderedPage::default()
        };
        let mut view = View::new(W, H, BAR);
        view.set_page(page(), false);
        let mut buf = vec![0; (W * H) as usize];
        view.render(&mut buf, false, &r);
        let dark = |buf: &[u32]| buf.iter().filter(|p| **p == 0x0009_0909).count();
        assert_eq!(dark(&buf), 41 * 20);

        std::fs::write(&file, paint::png::encode(1, 1, &[255, 0, 0, 255])).unwrap();
        view.image_loaded(key);
        view.render(&mut buf, true, &r);
        assert_eq!(dark(&buf), 0);
        assert!(buf == from_scratch(&view, page(), &r));
        std::fs::remove_file(&file).unwrap();
    }

    /// A page with a bar that does not scroll and a box that changes.
    fn mixed(word: &str, extra: bool) -> RenderedPage {
        let more = if extra { "<p>mais um</p>" } else { "" };
        let mut html = format!(
            "<div style='position:fixed;top:0;left:0;width:200px;height:30px;\
             background:#c00'>fixo</div><p>texto {word}</p>{more}<div style='opacity:.5'>\
             <p style='background:#0c0'>{word}</p></div>"
        );
        for i in 0..40 {
            html += &format!("<p>Linha {i}</p>");
        }
        lite_engine::layout_page(&html, W)
    }

    #[test]
    fn changed_pages_and_fixed_boxes_equal_full_frames() {
        let r = FontRasterizer::new().unwrap();
        let mut view = View::new(W, H, BAR);
        view.set_page(mixed("a", false), false);
        let mut buf = vec![0; (W * H) as usize];
        view.render(&mut buf, false, &r).unwrap();
        let steps = [
            ("a", false, 25),
            ("bc", false, 0),
            ("bc", true, 30),
            ("a", true, -20),
            ("a", false, 200),
            ("a", false, -30),
            ("z", false, 3),
        ];
        for (word, extra, dy) in steps {
            view.scroll_by(dy / 2);
            view.set_page(mixed(word, extra), true);
            view.scroll_by(dy - dy / 2);
            view.render(&mut buf, true, &r);
            let full = from_scratch(&view, mixed(word, extra), &r);
            assert!(buf == full, "{word} {extra} {dy}");
        }
        // The same page again costs nothing.
        view.set_page(mixed("z", false), true);
        assert!(!view.is_dirty());
        let s = view.damage_stats();
        assert!(s.partial_frames >= 5, "{s:?}");
    }

    #[test]
    fn selects_text() {
        let r = FontRasterizer::new().unwrap();
        let mut view = View::new(W, H, BAR);
        let html = "<body style='margin:0'><p style='margin:0'>um <b>dois</b></p><p>tr\u{ea}s</p>";
        let page = || lite_engine::layout_page(html, W);
        view.set_page(page(), false);
        let mut buf = vec![0; (W * H) as usize];
        view.render(&mut buf, false, &r);
        let before = buf.clone();
        view.select_all();
        assert_eq!(view.selected_text(), "um dois\ntr\u{ea}s");
        view.render(&mut buf, true, &r);
        assert!(buf != before);
        view.select_between((1.0, 25.0), (1.0, 60.0));
        assert_eq!(view.selected_text(), "um dois");
        view.select_word((2.0, 25.0), false);
        assert_eq!(view.selected_text(), "um");
        view.select(None);
        assert_eq!(view.find("M D", false), Some((1, 1)));
        assert_eq!(view.selected_text(), "m d");
        assert_eq!(view.find("nada", true), None);
        view.select(None);
        view.render(&mut buf, true, &r);
        assert!(buf == before);
    }
}
