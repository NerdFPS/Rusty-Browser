//! Renders every `tests/golden/pages/*.html` with the original Falco pipeline
//! (the one its `--window` mode uses: legacy HTML parser, no JS) and writes
//! `tests/golden/expected/<name>.png`.
//!
//! Usage (from the root of the project): cargo run --release --manifest-path tools/golden-gen/Cargo.toml

use std::fs;
use std::path::Path;

const WIDTH: u32 = 800;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden");
    let pages = root.join("pages");
    let out = root.join("expected");
    fs::create_dir_all(&out).expect("create expected/");

    let rasterizer = falco::paint::FontRasterizer::new().expect("system font");
    let mut entries: Vec<_> = fs::read_dir(&pages)
        .expect("pages/")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "html"))
        .collect();
    entries.sort();

    for path in entries {
        let src = fs::read_to_string(&path).expect("read page");
        let canvas = render(&src, &rasterizer);
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let png = out.join(format!("{name}.png"));
        image::save_buffer(&png, &canvas.pixels, canvas.width, canvas.height, image::ColorType::Rgba8)
            .expect("write png");
        println!("{name}: {}x{}", canvas.width, canvas.height);
    }
}

/// Mirrors `falco::window::BrowserWindow::load_page` (minus scripts/SVG
/// documents): this is the contract the migrated engine must reproduce.
fn render(html: &str, rasterizer: &falco::paint::FontRasterizer) -> falco::paint::Canvas {
    falco::image::set_base_url("file:///golden/");
    let html = inject_fallback_css(&strip_scripts(html));
    let css = extract_style_tags(&html);
    let dom = falco::html::parse(&html);
    let sheet = falco::css::parse_with_viewport(&css, WIDTH, 800);
    let style = falco::style::build_style_tree(&dom, &sheet, 0);
    let layout = falco::layout::build_layout_tree(&style, WIDTH as f32);
    let mut cmds = Vec::new();
    falco::layout::collect_paint_commands(&layout, &mut cmds);
    let h = ((layout.bounds.y + layout.bounds.height).ceil() as u32).max(400);
    let mut canvas = falco::paint::Canvas::new(WIDTH, h);
    falco::paint::paint(&cmds, &mut canvas, rasterizer);
    canvas
}

// The three helpers below are copied verbatim from falco/src/window/mod.rs
// (private there).

fn extract_style_tags(html: &str) -> String {
    let mut out = String::new();
    let lower = html.to_lowercase();
    let mut search_from = 0;
    while let Some(open) = lower[search_from..].find("<style") {
        let open_abs = search_from + open;
        let Some(close_rel) = lower[open_abs..].find('>') else { break };
        let content_start = open_abs + close_rel + 1;
        let Some(end_rel) = lower[content_start..].find("</style>") else { break };
        let content_end = content_start + end_rel;
        out.push_str(&html[content_start..content_end]);
        out.push('\n');
        search_from = content_end + 8;
    }
    out
}

fn strip_scripts(html: &str) -> String {
    let mut result = String::with_capacity(html.len());
    let lower = html.to_lowercase();
    let mut pos = 0;
    while pos < html.len() {
        if let Some(start) = lower[pos..].find("<script") {
            let abs_start = pos + start;
            result.push_str(&html[pos..abs_start]);
            if let Some(end) = lower[abs_start..].find("</script>") {
                pos = abs_start + end + 9;
            } else if let Some(close) = lower[abs_start..].find("/>") {
                pos = abs_start + close + 2;
            } else {
                pos = html.len();
            }
        } else {
            result.push_str(&html[pos..]);
            break;
        }
    }
    result
}

fn inject_fallback_css(html: &str) -> String {
    let fallback = r#"<style>
        [style*="display:none"], [style*="display: none"] { display: block !important; }
        [hidden] { display: block !important; }
    </style>"#;
    let lower = html.to_lowercase();
    if let Some(pos) = lower.rfind("</head>") {
        let mut result = String::with_capacity(html.len() + fallback.len());
        result.push_str(&html[..pos]);
        result.push_str(fallback);
        result.push_str(&html[pos..]);
        result
    } else {
        format!("{}{}", fallback, html)
    }
}
