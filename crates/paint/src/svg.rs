//! SVG images, drawn by `resvg`.

use crate::image::Image;
use lite_common::ResourceKey;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use std::sync::{Arc, LazyLock};

/// Largest side of a drawing, in pixels: page-controlled.
const MAX_SIDE: f32 = 4096.0;

fn parse(xml: &str) -> Option<usvg::Tree> {
    // Read from disk only when a drawing has text.
    static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
        usvg::FontdbResolver::new(|| {
            let mut db = usvg::fontdb::Database::new();
            if let Some(data) = crate::paint::default_font_data() {
                db.load_font_data(data);
            }
            let name = db.faces().next().map(|f| f.families[0].0.clone());
            if let Some(name) = name {
                db.set_sans_serif_family(name.clone());
                db.set_serif_family(name.clone());
                db.set_monospace_family(name);
            }
            db
        })
    });
    let options = usvg::Options {
        font_family: "sans-serif".into(),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            // The default one reads local files.
            resolve_string: Box::new(|_, _, _| None),
            ..usvg::ImageHrefResolver::default()
        },
        font: &*FONTS,
    };
    usvg::Tree::from_str(xml, &options, &resolvers).ok()
}

/// Size a drawing asks for.
pub fn natural_size(xml: &str) -> Option<(f32, f32)> {
    let size = parse(xml)?.size();
    Some((size.width(), size.height()))
}

/// Draw at this size in pixels. Recent results come from the image cache.
pub fn render(xml: &str, width: f32, height: f32) -> Option<Arc<Image>> {
    if !(width > 0.0 && height > 0.0) {
        return None;
    }
    let shrink = (MAX_SIDE / width.max(height)).min(1.0);
    let (w, h) = (
        (width * shrink).ceil() as u32,
        (height * shrink).ceil() as u32,
    );
    let key = ResourceKey::from_url(&format!("svg:{w}x{h}:{xml}"));
    crate::image::cached(key, || {
        let tree = parse(xml)?;
        let mut pixmap = Pixmap::new(w, h)?;
        let size = tree.size();
        let scale = Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
        resvg::render(&tree, scale, &mut pixmap.as_mut());
        let mut pixels = Vec::with_capacity(pixmap.data().len());
        for p in pixmap.pixels() {
            let c = p.demultiply();
            pixels.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        Some(Image {
            width: w,
            height: h,
            pixels,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_shapes_and_text() {
        let xml = "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'>\
                   <rect width='10' height='10' fill='red'/><text x='10' y='9'>M</text></svg>";
        assert_eq!(natural_size(xml), Some((20.0, 10.0)));
        let image = render(xml, 40.0, 20.0).unwrap();
        assert_eq!((image.width, image.height), (40, 20));
        assert_eq!(image.pixels[..4], [255, 0, 0, 255]);
        let row = |y: usize| &image.pixels[y * 160 + 80..(y + 1) * 160];
        assert!((0..20).any(|y| row(y).chunks(4).any(|p| p[3] > 128)));
        assert!(render("<svg", 10.0, 10.0).is_none());
    }
}
