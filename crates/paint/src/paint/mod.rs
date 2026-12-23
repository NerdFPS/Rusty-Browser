// Started from Falco (MIT, github.com/poxk/Falco), file: src/paint/mod.rs
//! Paint — render paint commands to an RGBA canvas.

mod canvas;
mod font;

pub use canvas::Canvas;
pub use font::{default_font_data, FontChoice, FontRasterizer, Glyph, DEFAULT_GLYPH_CACHE_BUDGET};

use css_style::css::Color;
use css_style::style::{BorderRadius, EdgeSizes};
use lite_common::{IntRect, Rect, ResourceKey};
use std::sync::Arc;

/// Where the pixels of a [`PaintCommand::Image`] come from.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageSource {
    /// In the bounded image cache; reloaded from `url` if it was evicted.
    Cached { key: ResourceKey, url: Arc<str> },
    /// Rasterized by layout (SVG) and owned by the display list.
    Inline(Arc<crate::image::Image>),
}

/// A paint command emitted by the layout engine.
#[derive(Debug, Clone, PartialEq)]
pub enum PaintCommand {
    /// Filled rectangle.
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
    },
    /// Filled rectangle with optional rounded corners.
    RoundedRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        radius: BorderRadius,
    },
    /// Border of one colour around a box with rounded corners.
    RoundedBorder {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        widths: EdgeSizes,
        color: Color,
        radius: BorderRadius,
    },
    /// One side of a dashed or dotted border.
    Dashes {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Color,
        dotted: bool,
    },
    /// Box shadow (blurred rect behind element).
    Shadow {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        blur: f32,
        color: Color,
        radius: BorderRadius,
        /// The box: the shadow is only painted around it.
        hole: Rect,
        /// Painted inside the box instead, around the shape.
        inset: bool,
    },
    /// Gradient fill.
    Gradient {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: BorderRadius,
        angle: f32,
        /// From the centre outwards; `angle` is ignored.
        radial: bool,
        stops: Vec<(f32, Color)>,
    },
    /// Image. Refers to the image cache instead of holding pixels, so the
    /// display list never keeps evicted images alive.
    Image {
        /// Area that is painted.
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        /// Where the image goes, perhaps partly outside of the area.
        tile: Rect,
        /// Fill the area with copies, horizontally and vertically.
        repeat: (bool, bool),
        source: ImageSource,
        /// Only its shape, in this colour.
        tint: Option<Color>,
        /// Painted instead while the image is not available (alt text).
        fallback: Vec<PaintCommand>,
    },
    /// Text (single line). x/y is the baseline-adjacent top-left.
    Text {
        x: f32,
        y: f32,
        text: String,
        color: Color,
        font_size: f32,
        font_weight: u16,
        italic: bool,
        family: FontChoice,
        /// Extra space after every character, and after every space.
        spacing: (f32, f32),
    },
    /// Commands up to the matching `PopLayer` are only painted inside `rect`
    /// (anywhere if `None`) and are as opaque as `opacity`.
    PushLayer {
        rect: Option<Rect>,
        radius: BorderRadius,
        opacity: f32,
    },
    PopLayer,
}

impl PaintCommand {
    /// Area the command may draw in, rather too large than too small. `None`:
    /// anywhere.
    pub fn bounds(&self) -> Option<Rect> {
        let (x0, y0, x1, y1) = match self {
            Self::Rect { x, y, w, h, .. }
            | Self::RoundedRect { x, y, w, h, .. }
            | Self::RoundedBorder { x, y, w, h, .. }
            | Self::Dashes { x, y, w, h, .. }
            | Self::Gradient { x, y, w, h, .. }
            | Self::Image { x, y, w, h, .. } => (*x, *y, *x + w.max(0.0), *y + h.max(0.0)),
            Self::Shadow {
                hole, inset: true, ..
            } => (hole.x, hole.y, hole.x + hole.width, hole.y + hole.height),
            Self::Shadow {
                x, y, w, h, blur, ..
            } => {
                // It fades out over `blur` on every side.
                let b = blur.max(0.0);
                (*x - b, *y - b, *x + w.max(0.0) + b, *y + h.max(0.0) + b)
            }
            Self::Text {
                x,
                y,
                text,
                font_size,
                spacing,
                ..
            } => {
                // Glyphs sit around the baseline (y + 0.8 * size) and are at
                // most ~1.5 * size tall; advances are at most ~size wide.
                let s = font_size.abs();
                let n = text.len() as f32; // bytes >= chars: O(1) upper bound
                let wide = 1.5 * s + 2.0 + spacing.0.abs() + spacing.1.abs();
                (*x - 2.0 * s, *y - s, *x + n * wide + 2.0 * s, *y + 2.5 * s)
            }
            Self::PushLayer { rect, .. } => {
                let r = (*rect)?;
                (r.x, r.y, r.x + r.width, r.y + r.height)
            }
            Self::PopLayer => return None,
        };
        // Fractional edges are rounded outward by the draw routines.
        const SLACK: f32 = 2.0;
        Some(Rect::new(
            x0 - SLACK,
            y0 - SLACK,
            x1 - x0 + 2.0 * SLACK,
            y1 - y0 + 2.0 * SLACK,
        ))
    }
}

/// Render all paint commands onto the canvas.
pub fn paint(commands: &[PaintCommand], canvas: &mut Canvas, rasterizer: &FontRasterizer) {
    let mut commands = commands.iter();
    while let Some(cmd) = commands.next() {
        if command_may_touch(cmd, canvas) {
            paint_command(cmd, canvas, rasterizer);
        } else if matches!(cmd, PaintCommand::PushLayer { .. }) {
            // Nothing of the layer can be seen.
            let mut depth = 1;
            while depth > 0 {
                match commands.next() {
                    Some(PaintCommand::PushLayer { .. }) => depth += 1,
                    Some(PaintCommand::PopLayer) => depth -= 1,
                    Some(_) => {}
                    None => return,
                }
            }
        }
    }
}

/// Paint only `clip` (page coordinates). The returned canvas is
/// `clip.width`x`clip.height` and its pixels are exactly the ones a full-page
/// [`paint`] produces in that region (parts of `clip` outside the page are
/// painted as if the page were bigger, i.e. white plus whatever the commands draw).
pub fn paint_region(
    commands: &[PaintCommand],
    rasterizer: &FontRasterizer,
    clip: IntRect,
) -> Canvas {
    let mut canvas = Canvas::with_origin(
        clip.width.max(0) as u32,
        clip.height.max(0) as u32,
        clip.x,
        clip.y,
    );
    if !clip.is_empty() {
        paint(commands, &mut canvas, rasterizer);
    }
    canvas
}

/// Conservative test: `false` only if the command certainly draws nothing on
/// the canvas. NaN or odd values never cause a skip.
fn command_may_touch(cmd: &PaintCommand, canvas: &Canvas) -> bool {
    let Some(b) = cmd.bounds() else {
        return true;
    };
    let (left, top, right, bottom) = canvas.page_bounds();
    let outside = b.x + b.width < left as f32
        || b.x > right as f32
        || b.y + b.height < top as f32
        || b.y > bottom as f32;
    !outside
}

fn paint_command(cmd: &PaintCommand, canvas: &mut Canvas, rasterizer: &FontRasterizer) {
    match cmd {
        PaintCommand::Rect { x, y, w, h, color } => {
            canvas.fill_rect(*x, *y, *w, *h, *color);
        }
        PaintCommand::RoundedRect {
            x,
            y,
            w,
            h,
            color,
            radius,
        } => {
            canvas.fill_rounded_rect(*x, *y, *w, *h, *color, *radius);
        }
        PaintCommand::Shadow {
            x,
            y,
            w,
            h,
            blur,
            color,
            radius,
            hole,
            inset,
        } => {
            canvas.draw_shadow(*x, *y, *w, *h, *blur, *color, *radius, *hole, *inset);
        }
        PaintCommand::RoundedBorder {
            x,
            y,
            w,
            h,
            widths,
            color,
            radius,
        } => {
            canvas.draw_rounded_border(*x, *y, *w, *h, *widths, *color, *radius);
        }
        PaintCommand::Dashes {
            x,
            y,
            w,
            h,
            color,
            dotted,
        } => canvas.draw_dashes(Rect::new(*x, *y, *w, *h), *color, *dotted),
        PaintCommand::Gradient {
            x,
            y,
            w,
            h,
            radius,
            angle,
            radial,
            stops,
        } => {
            let r = Rect::new(*x, *y, *w, *h);
            canvas.draw_gradient(r, *radius, *angle, *radial, stops);
        }
        PaintCommand::Image {
            x,
            y,
            w,
            h,
            tile,
            repeat,
            source,
            tint,
            fallback,
        } => {
            let image = match source {
                ImageSource::Inline(image) => Some(Arc::clone(image)),
                ImageSource::Cached { key, url } => crate::image::for_paint(*key, url),
            };
            let area = Rect::new(*x, *y, *w, *h);
            match image {
                Some(image) => canvas.draw_image(&image, area, *tile, *repeat, *tint),
                None if fallback.is_empty() => {}
                None => {
                    // Kept inside the image's own rect: that is all that is
                    // repainted when the image arrives.
                    let r = area.to_covering_int();
                    let r = Rect::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32);
                    canvas.push_layer(Some(r), BorderRadius::default(), 1.0);
                    paint(fallback, canvas, rasterizer);
                    canvas.pop_layer();
                }
            }
        }
        PaintCommand::Text {
            x,
            y,
            text,
            color,
            font_size,
            font_weight,
            italic,
            family,
            spacing,
        } => {
            let mut cx = *x;
            let baseline = (*y + *font_size * 0.8).round() as i32;
            let bold = *font_weight >= 600;
            for c in text.chars() {
                if let Some(glyph) =
                    rasterizer.rasterize_cached(c, *font_size, *family, bold, *italic)
                {
                    canvas.draw_glyph(cx.round() as i32, baseline, &glyph, *color);
                }
                cx += rasterizer.advance(c, *font_size, *family, bold, *italic) + spacing.0;
                if c == ' ' {
                    cx += spacing.1;
                }
            }
        }
        PaintCommand::PushLayer {
            rect,
            radius,
            opacity,
        } => canvas.push_layer(*rect, *radius, *opacity),
        PaintCommand::PopLayer => canvas.pop_layer(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(rect: Option<Rect>, radius: f32, opacity: f32) -> PaintCommand {
        PaintCommand::PushLayer {
            rect,
            radius: BorderRadius {
                top_left: radius,
                top_right: radius,
                bottom_left: radius,
                bottom_right: radius,
            },
            opacity,
        }
    }

    fn red(x: f32, y: f32, w: f32, h: f32) -> PaintCommand {
        let color = Color::rgb(255, 0, 0);
        PaintCommand::Rect { x, y, w, h, color }
    }

    /// Green component: 255 is the white of the page, 0 is full red.
    fn green(c: &Canvas, x: i32, y: i32) -> u8 {
        c.pixels[c.pixel_index(x, y) + 1]
    }

    #[test]
    fn layers_clip_and_fade() {
        let r = FontRasterizer::shared().unwrap();
        let commands = [
            push(Some(Rect::new(10.0, 10.0, 20.0, 20.0)), 10.0, 1.0),
            push(None, 0.0, 0.5),
            red(0.0, 0.0, 50.0, 15.0),
            red(0.0, 5.0, 50.0, 15.0),
            PaintCommand::PopLayer,
            red(0.0, 25.0, 50.0, 25.0),
            PaintCommand::PopLayer,
            red(45.0, 45.0, 5.0, 5.0),
        ];
        let all = IntRect::new(0, 0, 50, 50);
        let full = paint_region(&commands, r, all);
        assert_eq!(green(&full, 5, 15), 255);
        assert_eq!(green(&full, 10, 10), 255); // The corner is round.
        assert!((126..=129).contains(&green(&full, 20, 14))); // Faded once.
        assert_eq!(green(&full, 20, 27), 0);
        assert_eq!(green(&full, 20, 35), 255);
        assert_eq!(green(&full, 47, 47), 0);
        // Any part of it alone gives the same pixels.
        for x in (0..45).step_by(5) {
            let part = paint_region(&commands, r, IntRect::new(x, 3, 5, 40));
            for (px, py) in (x..x + 5).flat_map(|x| (3..43).map(move |y| (x, y))) {
                assert_eq!(green(&part, px, py), green(&full, px, py), "{px} {py}");
            }
        }
    }

    #[test]
    fn dashes_reach_both_ends() {
        let r = FontRasterizer::shared().unwrap();
        let line = PaintCommand::Dashes {
            x: 2.0,
            y: 2.0,
            w: 40.0,
            h: 1.0,
            color: Color::rgb(255, 0, 0),
            dotted: false,
        };
        let c = paint_region(&[line], r, IntRect::new(0, 0, 50, 5));
        let row: Vec<bool> = (0..50).map(|x| green(&c, x, 2) == 0).collect();
        assert!(row[2] && row[41] && !row[1] && !row[42]);
        let changes = row.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes >= 16, "{changes}");
    }
}
