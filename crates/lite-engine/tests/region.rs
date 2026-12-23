//! `paint_region` must equal the same region cropped out of a full paint:
//! this is what makes partial repaints invisible to the user.

use lite_engine::lite_common::IntRect;
use lite_engine::paint::paint::{paint, Canvas, FontRasterizer};
use std::path::Path;

const WIDTH: u32 = 800;

fn crop(full: &Canvas, r: IntRect) -> Vec<u8> {
    let mut out = Vec::with_capacity(r.area() as usize * 4);
    for y in r.y..r.bottom() {
        let start = full.pixel_index(r.x, y);
        out.extend_from_slice(&full.pixels[start..start + r.width as usize * 4]);
    }
    out
}

#[test]
fn region_equals_crop_of_full_paint() {
    let pages = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/pages");
    let rasterizer = FontRasterizer::new().expect("system font");
    let mut checked = 0;
    for entry in std::fs::read_dir(pages).unwrap() {
        let path = entry.unwrap().path();
        let html = std::fs::read_to_string(&path).unwrap();
        let page = lite_engine::layout_page(&html, WIDTH);
        let mut full = Canvas::new(page.width, page.height);
        paint(&page.commands, &mut full, &rasterizer);

        let bounds = IntRect::new(0, 0, page.width as i32, page.height as i32);
        let mut clips = vec![
            IntRect::new(0, 0, 200, 150),
            IntRect::new(0, 95, 800, 37),
            IntRect::new(701, 13, 99, 301),
            IntRect::new(33, bounds.height - 50, 400, 200),
            IntRect::new(57, 61, 1, 1),
        ];
        // Tiles with odd sizes cut through every glyph, corner and shadow.
        for y in (0..bounds.height.min(700)).step_by(53) {
            for x in (0..bounds.width).step_by(131) {
                clips.push(IntRect::new(x, y, 131, 53));
            }
        }
        for clip in clips {
            let clip = clip.intersect(&bounds).unwrap();
            let part = lite_engine::paint_region(&page.commands, &rasterizer, clip);
            assert!(
                part.pixels == crop(&full, clip),
                "{} differs in {clip:?}",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(checked > 16 * 5);
}

#[test]
fn hostile_pages_do_not_crash() {
    for html in [
        "<style>.g{display:grid;grid-template-columns:1fr 1fr}.a{grid-row:0;grid-column:0}</style>\
         <div class=g><div class=a>x</div></div>",
        "<style>.g{display:grid;grid-template-columns:1fr}.a{grid-row:9999999999;grid-column:1/9999999999}</style>\
         <div class=g><div class=a>x</div></div>",
        "<svg width=1000000 height=1000000><rect width=5 height=5 /></svg>",
        "\u{130}\u{130}\u{130}<style>p{color:red}</style><p>\u{130}</p><script>1</script>\u{e9}",
        "",
    ] {
        let page = lite_engine::layout_page(html, WIDTH);
        assert!(page.height >= 400);
    }
}

#[test]
fn links_stylesheets_and_title() {
    let source = lite_engine::PageSource {
        html: "<head><title> T </title><link rel=stylesheet href='s.css'></head>\
               <body><p>go <a href='/x'>there</a> now</p></body>",
        base_url: "http://h/dir/p.html",
        fetch_css: &|url| (url == "http://h/dir/s.css").then(|| "p{font-size:40px}".into()),
    };
    let page = lite_engine::layout_source(&source, WIDTH);
    assert_eq!(page.title.as_deref(), Some("T"));
    let link = page.hits.last().unwrap().rect;
    assert!(link.width > 10.0 && link.height > 10.0, "{link:?}");
    assert!(page.commands.iter().any(|c| matches!(
        c,
        lite_engine::paint::paint::PaintCommand::Text { font_size, .. } if *font_size == 40.0
    )));
}
