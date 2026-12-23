//! RGBA pixel buffer and the drawing primitives.

use super::font::Glyph;
use crate::image::Image;
use css_style::css::Color;
use css_style::style::{BorderRadius, EdgeSizes};
use lite_common::{IntRect, Rect};

fn buffer_len(width: u32, height: u32) -> usize {
    width as usize * height as usize * 4
}

/// RGBA pixel buffer.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// Page coordinate of the canvas' top-left pixel. Draw routines work in
    /// page coordinates and subtract this when indexing `pixels`, so a canvas
    /// covering only a region of the page produces exactly the same pixels as
    /// the same region of a full-page canvas. Zero for ordinary canvases.
    pub origin_x: i32,
    pub origin_y: i32,
    /// Page area outside which nothing is drawn. `None`: the whole canvas.
    clip: Option<IntRect>,
    layers: Vec<Layer>,
}

/// What is needed to finish a layer; see [`Canvas::push_layer`].
struct Layer {
    outer_clip: Option<IntRect>,
    shape: Option<Rounded>,
    opacity: f32,
    /// Pixels from before the layer, of these areas.
    saved: Vec<(IntRect, Vec<u8>)>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0xFF; buffer_len(width, height)],
            origin_x: 0,
            origin_y: 0,
            clip: None,
            layers: Vec::new(),
        }
    }

    /// White canvas of `width`x`height` whose top-left pixel sits at page
    /// position (`origin_x`, `origin_y`).
    pub fn with_origin(width: u32, height: u32, origin_x: i32, origin_y: i32) -> Self {
        Self {
            origin_x,
            origin_y,
            ..Self::new(width, height)
        }
    }

    /// Drawable page area as `(left, top, right, bottom)` (right/bottom
    /// exclusive): the canvas, reduced to the current clip if there is one.
    #[inline]
    pub fn page_bounds(&self) -> (i32, i32, i32, i32) {
        let r = self.clip.unwrap_or_else(|| self.area());
        (r.x, r.y, r.right(), r.bottom())
    }

    fn area(&self) -> IntRect {
        IntRect::new(
            self.origin_x,
            self.origin_y,
            self.width as i32,
            self.height as i32,
        )
    }

    /// Index of the page pixel (`px`, `py`) in `pixels`. The caller has
    /// already checked it lies inside [`Canvas::page_bounds`].
    #[inline]
    pub fn pixel_index(&self, px: i32, py: i32) -> usize {
        ((py - self.origin_y) as usize * self.width as usize + (px - self.origin_x) as usize) * 4
    }

    /// Until the matching [`Canvas::pop_layer`], draw only inside `rect`
    /// with these corners, and then show the result with this opacity.
    pub fn push_layer(&mut self, rect: Option<Rect>, radius: BorderRadius, opacity: f32) {
        let outer = self.clip.unwrap_or_else(|| self.area());
        let clip = match rect {
            Some(r) => outer
                .intersect(&snapped(r))
                .unwrap_or(IntRect::new(outer.x, outer.y, 0, 0)),
            None => outer,
        };
        let shape = rect
            .filter(|_| has_radius(radius))
            .map(|r| Rounded::new(r.x, r.y, r.width, r.height, radius));
        // Only what may have to be mixed back: everything, or the corners.
        let mut areas = Vec::new();
        if opacity < 1.0 {
            areas.push(clip);
        } else if let Some(s) = &shape {
            let r = s.radius;
            let (top, bottom) = (
                r.top_left.max(r.top_right).ceil() as i32,
                r.bottom_left.max(r.bottom_right).ceil() as i32,
            );
            let (y0, y1) = (s.top as i32, s.bottom as i32);
            let split = (y0 + top).min(y1);
            areas.push(IntRect::new(clip.x, y0, clip.width, split - y0));
            let split = (y1 - bottom).max(split);
            areas.push(IntRect::new(clip.x, split, clip.width, y1 - split));
        }
        let saved = areas
            .iter()
            .filter_map(|a| a.intersect(&clip))
            .map(|a| (a, self.copy(&a)))
            .collect();
        self.layers.push(Layer {
            outer_clip: self.clip,
            shape,
            opacity,
            saved,
        });
        self.clip = Some(clip);
    }

    pub fn pop_layer(&mut self) {
        let Some(layer) = self.layers.pop() else {
            return;
        };
        self.clip = layer.outer_clip;
        for (area, before) in layer.saved {
            let mut old = before.as_chunks::<4>().0.iter();
            for y in area.y..area.bottom() {
                for x in area.x..area.right() {
                    let Some(old) = old.next() else { return };
                    let inside = layer
                        .shape
                        .as_ref()
                        .map_or(1.0, |s| s.coverage(x as f32 + 0.5, y as f32 + 0.5));
                    let share = (inside * layer.opacity * 256.0) as i32;
                    if share >= 256 {
                        continue;
                    }
                    let i = self.pixel_index(x, y);
                    for (new, old) in self.pixels[i..i + 4].iter_mut().zip(old) {
                        let (n, o) = (i32::from(*new), i32::from(*old));
                        *new = (o + (n - o) * share / 256) as u8;
                    }
                }
            }
        }
    }

    fn copy(&self, area: &IntRect) -> Vec<u8> {
        let row = area.width as usize * 4;
        let mut out = Vec::with_capacity(row * area.height as usize);
        for y in area.y..area.bottom() {
            let start = self.pixel_index(area.x, y);
            out.extend_from_slice(&self.pixels[start..start + row]);
        }
        out
    }

    /// Blend a filled rect onto the canvas (alpha-composited).
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if w <= 0.0 || h <= 0.0 || w.is_nan() || h.is_nan() || x.is_nan() || y.is_nan() {
            return;
        }
        let (bl, bt, br, bb) = self.page_bounds();
        let x0 = x.max(bl as f32).floor() as i32;
        let y0 = y.max(bt as f32).floor() as i32;
        let x1 = ((x + w).min(br as f32)).ceil() as i32;
        let y1 = ((y + h).min(bb as f32)).ceil() as i32;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // `x0`/`y0` are already inside; ceil() of an integer bound keeps x1/y1 in.
        let (x0, x1) = (x0.max(bl), x1.min(br));
        let (y0, y1) = (y0.max(bt), y1.min(bb));
        if x1 <= x0 || color.a == 0 {
            return;
        }
        let row_len = (x1 - x0) as usize * 4;
        for py in y0..y1 {
            let start = self.pixel_index(x0, py);
            let row = &mut self.pixels[start..start + row_len];
            if color.a == 255 {
                let px = [color.r, color.g, color.b, 255];
                for dst in row.as_chunks_mut::<4>().0 {
                    dst.copy_from_slice(&px);
                }
            } else {
                for dst in row.as_chunks_mut::<4>().0 {
                    blend(dst, color);
                }
            }
        }
    }

    /// Fill a rounded rect. Simple approach: fill the bounding rect, then
    /// carve out corners by drawing transparent circles. For small radii
    /// this looks good enough.
    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        radius: BorderRadius,
    ) {
        // Guard against NaN/negative dimensions.
        if w <= 0.0 || h <= 0.0 || w.is_nan() || h.is_nan() || x.is_nan() || y.is_nan() {
            return;
        }
        if !has_radius(radius) {
            self.fill_rect(x, y, w, h, color);
            return;
        }
        let shape = Rounded::new(x, y, w, h, radius);
        // Rows between the corners are plain spans.
        let top = shape.top + shape.radius.top_left.max(shape.radius.top_right);
        let bottom = shape.bottom - shape.radius.bottom_left.max(shape.radius.bottom_right);
        let (x, w) = (shape.left, shape.right - shape.left);
        let (_, y0, _, y1) = self.visible(shape.left, shape.top, shape.right, shape.bottom);
        for py in y0..y1 {
            let row = py as f32;
            if row >= top && row + 1.0 <= bottom {
                self.fill_rect(x, row, w, 1.0, color);
            } else {
                self.shade(x, row, x + w, row + 1.0, color, |px, py| {
                    shape.coverage(px, py)
                });
            }
        }
    }

    /// Draw a single glyph (alpha mask) at (x, y), filled with `color`.
    pub fn draw_glyph(&mut self, x: i32, y: i32, glyph: &Glyph, color: Color) {
        let w = glyph.width;
        let h = glyph.height;
        let (bl, bt, br, bb) = self.page_bounds();
        for gy in 0..h {
            for gx in 0..w {
                let alpha = glyph.mask[(gy * w + gx) as usize];
                if alpha == 0 {
                    continue;
                }
                let px = x + gx + glyph.offset_x;
                let py = y + gy + glyph.offset_y;
                if !(bl..br).contains(&px) || !(bt..bb).contains(&py) {
                    continue;
                }
                let idx = self.pixel_index(px, py);
                let a = (alpha as u32 * color.a as u32) / 255;
                let c = Color {
                    a: a as u8,
                    ..color
                };
                blend(&mut self.pixels[idx..idx + 4], c);
            }
        }
    }

    /// Border of one colour with rounded corners.
    #[allow(clippy::too_many_arguments)] // plain geometry
    pub fn draw_rounded_border(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        widths: EdgeSizes,
        color: Color,
        radius: BorderRadius,
    ) {
        let outer = Rounded::new(x, y, w, h, radius);
        let (r, e) = (outer.radius, widths);
        let inner = Rounded {
            left: outer.left + e.left,
            top: outer.top + e.top,
            right: outer.right - e.right,
            bottom: outer.bottom - e.bottom,
            radius: BorderRadius {
                top_left: (r.top_left - e.top.max(e.left)).max(0.0),
                top_right: (r.top_right - e.top.max(e.right)).max(0.0),
                bottom_left: (r.bottom_left - e.bottom.max(e.left)).max(0.0),
                bottom_right: (r.bottom_right - e.bottom.max(e.right)).max(0.0),
            },
        };
        let ring = |px: f32, py: f32| outer.coverage(px, py) * (1.0 - inner.coverage(px, py));
        // The four sides, corners included; the middle is never visited.
        let top = outer.top + e.top.max(r.top_left).max(r.top_right);
        let bottom = (outer.bottom - e.bottom.max(r.bottom_left).max(r.bottom_right))
            .max(top)
            .min(outer.bottom);
        let top = top.min(bottom).ceil();
        let bottom = bottom.ceil();
        let (l, r) = (outer.left, outer.right);
        self.shade(l, outer.top, r, top, color, ring);
        self.shade(l, bottom, r, outer.bottom, color, ring);
        self.shade(l, top, (l + e.left).min(r), bottom, color, ring);
        self.shade((r - e.right).max(l + e.left), top, r, bottom, color, ring);
    }

    /// Soft shadow of a box. `hole` is the box itself: the shadow is not
    /// painted under it, where a translucent box would show it. An `inset`
    /// shadow is only painted there, around the shape.
    #[allow(clippy::too_many_arguments)] // plain geometry
    pub fn draw_shadow(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        blur: f32,
        color: Color,
        radius: BorderRadius,
        hole: Rect,
        inset: bool,
    ) {
        if !inset && (w <= 0.0 || h <= 0.0) {
            return;
        }
        let shape = Rounded::new(x, y, w.max(0.0), h.max(0.0), radius);
        let area = hole;
        let hole = Rounded::new(hole.x, hole.y, hole.width, hole.height, radius);
        let b = blur.max(0.0);
        let strength = |px: f32, py: f32| {
            if b > 0.0 {
                // Fades from `blur` inside the edge to `blur` outside it.
                let t = (0.5 - shape.distance(px, py) / (2.0 * b)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            } else {
                shape.coverage(px, py)
            }
        };
        if inset {
            let (r, d) = (area.x + area.width, area.y + area.height);
            return self.shade(area.x, area.y, r, d, color, |px, py| {
                hole.coverage(px, py) * (1.0 - strength(px, py))
            });
        }
        self.shade(x - b, y - b, x + w + b, y + h + b, color, |px, py| {
            let outside = 1.0 - hole.coverage(px, py);
            if outside <= 0.0 {
                return 0.0;
            }
            outside * strength(px, py)
        });
    }

    /// Whole pixels of an area that are on the canvas.
    fn visible(&self, left: f32, top: f32, right: f32, bottom: f32) -> (i32, i32, i32, i32) {
        let (bl, bt, br, bb) = self.page_bounds();
        (
            (left.floor() as i32).max(bl),
            (top.floor() as i32).max(bt),
            (right.ceil() as i32).min(br),
            (bottom.ceil() as i32).min(bb),
        )
    }

    /// Blend `color` into an area, as strongly as `coverage` (0 to 1) says for
    /// the centre of each pixel.
    fn shade(
        &mut self,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        color: Color,
        coverage: impl Fn(f32, f32) -> f32,
    ) {
        let (x0, y0, x1, y1) = self.visible(left, top, right, bottom);
        for py in y0..y1 {
            for px in x0..x1 {
                let c = coverage(px as f32 + 0.5, py as f32 + 0.5);
                let a = (f32::from(color.a) * c).round() as u8;
                if a > 0 {
                    let i = self.pixel_index(px, py);
                    blend(&mut self.pixels[i..i + 4], Color { a, ..color });
                }
            }
        }
    }

    /// Fill a rounded box with a gradient, along `angle` or, if `radial`,
    /// from the centre to the corners.
    pub fn draw_gradient(
        &mut self,
        r: Rect,
        radius: BorderRadius,
        angle: f32,
        radial: bool,
        stops: &[(f32, Color)],
    ) {
        if stops.is_empty() || r.width <= 0.0 || r.height <= 0.0 {
            return;
        }
        let (dx, dy) = {
            let a = (angle - 90.0).to_radians();
            (a.cos(), a.sin())
        };
        let len = (r.width * dx.abs() + r.height * dy.abs()).max(1.0);
        let (mx, my) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let shape = has_radius(radius).then(|| Rounded::new(r.x, r.y, r.width, r.height, radius));
        let (x0, y0, x1, y1) = self.visible(r.x, r.y, r.x + r.width, r.y + r.height);
        for py in y0..y1 {
            for px in x0..x1 {
                let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
                let t = if radial {
                    ((cx - mx) / r.width).hypot((cy - my) / r.height) / half
                } else {
                    ((cx - mx) * dx + (cy - my) * dy) / len + 0.5
                };
                let mut color = gradient_color(stops, t);
                if let Some(s) = &shape {
                    color.a = (f32::from(color.a) * s.coverage(cx, cy)).round() as u8;
                }
                let i = self.pixel_index(px, py);
                blend(&mut self.pixels[i..i + 4], color);
            }
        }
    }

    /// Draw `area` of an image laid out in `tile`, `repeat`ed or not.
    /// Shrinking averages the pixels; enlarging interpolates.
    pub fn draw_image(
        &mut self,
        img: &Image,
        area: Rect,
        tile: Rect,
        repeat: (bool, bool),
        tint: Option<Color>,
    ) {
        let (iw, ih) = (img.width as i32, img.height as i32);
        let usable = tile.width > 0.0 && tile.height > 0.0 && iw > 0 && ih > 0;
        if !usable || img.pixels.len() < buffer_len(img.width, img.height) {
            return;
        }
        let (sx, sy) = (iw as f32 / tile.width, ih as f32 / tile.height);
        let (x0, y0, x1, y1) =
            self.visible(area.x, area.y, area.x + area.width, area.y + area.height);
        // First and last pixel of the image under a pixel of the page, and
        // how much of the last one, if it is only interpolated.
        let source = |p: i32, start: f32, size: f32, scale: f32, n: i32, repeat: bool| {
            let mut at = p as f32 + 0.5 - start;
            if repeat {
                at = at.rem_euclid(size);
            } else if at < 0.0 || at >= size {
                return None;
            }
            let at = at * scale;
            Some(if scale > 1.0 {
                let first = ((at - scale / 2.0).round() as i32).clamp(0, n - 1);
                let last = ((at + scale / 2.0).round() as i32 - 1).clamp(first, n - 1);
                (first, last, 0.0)
            } else {
                let at = (at - 0.5).clamp(0.0, (n - 1) as f32);
                let first = at as i32;
                (first, (first + 1).min(n - 1), at - first as f32)
            })
        };
        let columns: Vec<_> = (x0..x1)
            .map(|x| source(x, tile.x, tile.width, sx, iw, repeat.0))
            .collect();
        for py in y0..y1 {
            let Some((top, bottom, fy)) = source(py, tile.y, tile.height, sy, ih, repeat.1) else {
                continue;
            };
            for (px, column) in (x0..x1).zip(&columns) {
                let Some((left, right, fx)) = *column else {
                    continue;
                };
                let mut sum = [0.0f32; 4];
                let mut total = 0.0;
                for y in top..=bottom {
                    let wy = if sy > 1.0 {
                        1.0
                    } else if y == top {
                        1.0 - fy
                    } else {
                        fy
                    };
                    for x in left..=right {
                        let wx = if sx > 1.0 {
                            1.0
                        } else if x == left {
                            1.0 - fx
                        } else {
                            fx
                        };
                        let w = wx * wy;
                        if w <= 0.0 {
                            continue;
                        }
                        let i = ((y * iw + x) * 4) as usize;
                        let p = &img.pixels[i..i + 4];
                        let a = f32::from(p[3]) * w;
                        for (s, v) in sum.iter_mut().zip(&p[..3]) {
                            *s += f32::from(*v) * a;
                        }
                        sum[3] += a;
                        total += w;
                    }
                }
                if sum[3] <= 0.0 {
                    continue;
                }
                let part = |i: usize| (sum[i] / sum[3]).round() as u8;
                let a = (sum[3] / total).round() as u8;
                let i = self.pixel_index(px, py);
                let color = match tint {
                    Some(t) => {
                        Color::rgba(t.r, t.g, t.b, (u32::from(t.a) * u32::from(a) / 255) as u8)
                    }
                    None => Color::rgba(part(0), part(1), part(2), a),
                };
                blend(&mut self.pixels[i..i + 4], color);
            }
        }
    }

    /// One side of a dashed or dotted border.
    pub fn draw_dashes(&mut self, r: Rect, color: Color, dotted: bool) {
        let (length, thick) = (r.width.max(r.height), r.width.min(r.height));
        if thick <= 0.0 {
            return;
        }
        let across = r.width >= r.height;
        let dash = if dotted { thick } else { thick.max(1.0) * 2.0 };
        // Starts and ends with a dash; the spaces take up the difference.
        let count = ((length / dash + 1.0) / 2.0).floor().max(1.0);
        let step = if count > 1.0 {
            (length - dash) / (count - 1.0)
        } else {
            length
        };
        let (bl, bt, br, bb) = self.page_bounds();
        let (start, from, to) = if across {
            (r.x, bl as f32, br as f32)
        } else {
            (r.y, bt as f32, bb as f32)
        };
        // Only the ones that can be seen: a border may be very long.
        let first = ((from - start - dash) / step).floor().max(0.0);
        let last = ((to - start) / step).ceil().min(count - 1.0);
        let round = BorderRadius {
            top_left: thick / 2.0,
            top_right: thick / 2.0,
            bottom_left: thick / 2.0,
            bottom_right: thick / 2.0,
        };
        let round = if dotted && thick > 2.0 {
            round
        } else {
            BorderRadius::default()
        };
        let mut n = first;
        while n <= last {
            let at = (start + n * step).round();
            if across {
                self.fill_rounded_rect(at, r.y, dash.min(length), thick, color, round);
            } else {
                self.fill_rounded_rect(r.x, at, thick, dash.min(length), color, round);
            }
            n += 1.0;
        }
    }
}

/// Whole pixels of a box, as the box itself is painted.
fn snapped(r: Rect) -> IntRect {
    let (x, y) = (r.x.round(), r.y.round());
    IntRect::new(
        x as i32,
        y as i32,
        ((r.x + r.width).round() - x) as i32,
        ((r.y + r.height).round() - y) as i32,
    )
}

fn gradient_color(stops: &[(f32, Color)], t: f32) -> Color {
    let next = stops.partition_point(|(p, _)| *p <= t);
    match (next.checked_sub(1).map(|i| stops[i]), stops.get(next)) {
        (Some((p0, c0)), Some((p1, c1))) => {
            lerp_color(c0, *c1, ((t - p0) / (p1 - p0)).clamp(0.0, 1.0))
        }
        (Some((_, c)), None) => c,
        (None, _) => stops[0].1,
    }
}

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: (a.r as f32 + (b.r as f32 - a.r as f32) * t) as u8,
        g: (a.g as f32 + (b.g as f32 - a.g as f32) * t) as u8,
        b: (a.b as f32 + (b.b as f32 - a.b as f32) * t) as u8,
        a: (a.a as f32 + (b.a as f32 - a.a as f32) * t) as u8,
    }
}

fn has_radius(r: BorderRadius) -> bool {
    r.top_left > 0.0 || r.top_right > 0.0 || r.bottom_left > 0.0 || r.bottom_right > 0.0
}

/// Rectangle with rounded corners, on whole pixels.
#[derive(Debug)]
struct Rounded {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: BorderRadius,
}

impl Rounded {
    fn new(x: f32, y: f32, w: f32, h: f32, r: BorderRadius) -> Self {
        let (left, top) = (x.round(), y.round());
        let (right, bottom) = ((x + w).round(), (y + h).round());
        let (w, h) = (right - left, bottom - top);
        // Corners that do not fit are all reduced by the same factor.
        let fit = [
            w / (r.top_left + r.top_right),
            w / (r.bottom_left + r.bottom_right),
            h / (r.top_left + r.bottom_left),
            h / (r.top_right + r.bottom_right),
        ]
        .into_iter()
        .fold(1.0, f32::min);
        Self {
            left,
            top,
            right,
            bottom,
            radius: BorderRadius {
                top_left: r.top_left * fit,
                top_right: r.top_right * fit,
                bottom_left: r.bottom_left * fit,
                bottom_right: r.bottom_right * fit,
            },
        }
    }

    /// Distance from a point to the outline; negative inside.
    fn distance(&self, x: f32, y: f32) -> f32 {
        let dx = x - (self.left + self.right) / 2.0;
        let dy = y - (self.top + self.bottom) / 2.0;
        let r = match (dx < 0.0, dy < 0.0) {
            (true, true) => self.radius.top_left,
            (false, true) => self.radius.top_right,
            (true, false) => self.radius.bottom_left,
            (false, false) => self.radius.bottom_right,
        };
        let qx = dx.abs() - (self.right - self.left) / 2.0 + r;
        let qy = dy.abs() - (self.bottom - self.top) / 2.0 + r;
        qx.max(qy).min(0.0) + qx.max(0.0).hypot(qy.max(0.0)) - r
    }

    /// How much of the pixel centred here is inside, from 0 to 1.
    fn coverage(&self, x: f32, y: f32) -> f32 {
        (0.5 - self.distance(x, y)).clamp(0.0, 1.0)
    }
}

fn blend(dst: &mut [u8], src: Color) {
    if src.a == 0 {
        return;
    }
    if src.a == 255 {
        dst[0] = src.r;
        dst[1] = src.g;
        dst[2] = src.b;
        dst[3] = 255;
        return;
    }
    let sa = src.a as f32 / 255.0;
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a == 0.0 {
        return;
    }
    let out_r = (src.r as f32 * sa + dst[0] as f32 * da * (1.0 - sa)) / out_a;
    let out_g = (src.g as f32 * sa + dst[1] as f32 * da * (1.0 - sa)) / out_a;
    let out_b = (src.b as f32 * sa + dst[2] as f32 * da * (1.0 - sa)) / out_a;
    dst[0] = out_r as u8;
    dst[1] = out_g as u8;
    dst[2] = out_b as u8;
    dst[3] = (out_a * 255.0) as u8;
}
