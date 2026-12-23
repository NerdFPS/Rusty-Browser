//! Renders every `tests/golden/pages/*.html` and requires pixel-exact equality
//! with the PNGs in `tests/golden/expected`, so no change to the output goes
//! unnoticed.
//!
//! The references were rendered by this engine and checked by eye after the
//! layout was rewritten; what the original Falco rendered is kept in
//! `tests/golden/falco`. To accept an intended change, look at the new images
//! in `target/golden-actual` and copy them over.

use std::fs;
use std::path::{Path, PathBuf};

use lite_engine::paint::paint::FontRasterizer;

const WIDTH: u32 = 800;

fn golden_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden")
}

#[test]
fn golden_pages_are_pixel_identical() {
    let root = golden_root();
    let rasterizer = FontRasterizer::new().expect("system font");

    let mut pages: Vec<PathBuf> = fs::read_dir(root.join("pages"))
        .expect("pages dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "html"))
        .collect();
    pages.sort();
    assert!(!pages.is_empty(), "no golden pages found");

    let actual_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/golden-actual");
    let mut failures: Vec<String> = Vec::new();

    for page in &pages {
        let name = page.file_stem().unwrap().to_string_lossy().into_owned();
        let html = fs::read_to_string(page).expect("read page");
        let canvas = lite_engine::render_html(&html, WIDTH, &rasterizer);

        let expected = image::open(root.join("expected").join(format!("{name}.png")))
            .expect("decode expected png")
            .to_rgba8();

        let dims_match = expected.width() == canvas.width && expected.height() == canvas.height;
        let diff = if dims_match {
            expected
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .zip(canvas.pixels.as_chunks::<4>().0)
                .filter(|(a, b)| a != b)
                .count()
        } else {
            0
        };

        if !dims_match || diff != 0 {
            fs::create_dir_all(&actual_dir).expect("create golden-actual");
            image::save_buffer(
                actual_dir.join(format!("{name}.png")),
                &canvas.pixels,
                canvas.width,
                canvas.height,
                image::ColorType::Rgba8,
            )
            .expect("write actual png");
            if dims_match {
                failures.push(format!("{name}: {diff} differing pixels"));
            } else {
                failures.push(format!(
                    "{name}: size mismatch (expected {}x{}, got {}x{})",
                    expected.width(),
                    expected.height(),
                    canvas.width,
                    canvas.height
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "golden mismatches ({} of {} pages):\n{}",
        failures.len(),
        pages.len(),
        failures.join("\n")
    );
}
