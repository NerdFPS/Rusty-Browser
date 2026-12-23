//! Layout behaviour, checked on the display list (what actually gets painted).

use lite_engine::css_style::style::CursorType;
use lite_engine::layout::Rect;
use lite_engine::paint::paint::{FontRasterizer, PaintCommand};
use lite_engine::{layout_page, Hit, RenderedPage};

const W: u32 = 800;

#[derive(Debug, Clone)]
struct Run {
    x: f32,
    y: f32,
    right: f32,
    size: f32,
    text: String,
}

impl Run {
    fn baseline(&self) -> f32 {
        self.y + self.size * 0.8
    }
}

/// Every painted piece of text, with its real extent.
fn runs(page: &RenderedPage) -> Vec<Run> {
    let font = FontRasterizer::shared().expect("system font");
    page.commands
        .iter()
        .filter_map(|c| match c {
            PaintCommand::Text {
                x,
                y,
                text,
                font_size,
                font_weight,
                family,
                italic,
                ..
            } => Some(Run {
                x: *x,
                y: *y,
                right: x + font.text_width(text, *font_size, *family, *font_weight >= 600, *italic),
                size: *font_size,
                text: text.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// The run containing `needle`.
fn run(page: &RenderedPage, needle: &str) -> Run {
    runs(page)
        .into_iter()
        .find(|r| r.text.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} not painted: {:?}", runs(page)))
}

/// Filled boxes of a given colour: `(x, y, w, h)`.
fn boxes(page: &RenderedPage, rgb: (u8, u8, u8)) -> Vec<(f32, f32, f32, f32)> {
    page.commands
        .iter()
        .filter_map(|c| match c {
            PaintCommand::Rect { x, y, w, h, color }
            | PaintCommand::RoundedRect {
                x, y, w, h, color, ..
            } if (color.r, color.g, color.b) == rgb => Some((*x, *y, *w, *h)),
            _ => None,
        })
        .collect()
}

/// Areas where the pointer becomes a hand.
fn links(page: &RenderedPage) -> Vec<Rect> {
    let pointer = |h: &&Hit| h.cursor == CursorType::Pointer;
    page.hits.iter().filter(pointer).map(|h| h.rect).collect()
}

fn body(html: &str) -> RenderedPage {
    layout_page(
        &format!("<head><style>body{{margin:0}}</style></head><body>{html}</body>"),
        W,
    )
}

const RED: (u8, u8, u8) = (255, 0, 0);
const LIME: (u8, u8, u8) = (0, 255, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);

#[test]
fn long_paragraph_wraps_inside_the_page() {
    let words: Vec<String> = (0..80).map(|i| format!("palavra{i}")).collect();
    let page = body(&format!("<p>{}</p>", words.join(" ")));
    let r = runs(&page);
    assert!(r.len() > 3, "{r:?}");
    for run in &r {
        assert!(run.x >= 0.0 && run.right <= W as f32 + 0.5, "{run:?}");
    }
    assert!(r.windows(2).all(|w| w[1].y > w[0].y), "{r:?}");
    // Nothing lost, duplicated or reordered.
    let text: Vec<&str> = r.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(text.join(" "), words.join(" "));
}

#[test]
fn inline_elements_share_the_line() {
    let page = body("<p>um <b>dois</b> <a href='/x'>três</a><i>quatro</i>, cinco</p>");
    let r = runs(&page);
    for pair in r.windows(2) {
        assert!(
            (pair[0].baseline() - pair[1].baseline()).abs() < 0.01,
            "{r:?}"
        );
        assert!(pair[1].x >= pair[0].right - 0.5, "overlap: {r:?}");
        assert!(pair[1].x - pair[0].right < 8.0, "gap: {r:?}");
    }
    assert_eq!(links(&page).len(), 1);
}

#[test]
fn no_line_break_between_a_word_and_glued_punctuation() {
    for width in 60..200 {
        let page = layout_page("<body><p>aaaa bbbb <em>cccc</em>, dddd</p></body>", width);
        let (word, comma) = (run(&page, "cccc"), run(&page, ","));
        assert!((word.y - comma.y).abs() < 0.01, "at width {width}");
    }
}

#[test]
fn image_pushes_the_text_below_it() {
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAGUlEQVR4nGNgYPj//z+QwEnjlWQAUcPBBACDF3+BYfj01gAAAABJRU5ErkJggg==";
    for (img, width, height) in [
        (
            "<img src='SRC' width=300 height=200>".to_string(),
            300.0,
            200.0,
        ),
        // Ratio from the file (8x8).
        ("<img src='SRC' style='width:64px'>".into(), 64.0, 64.0),
        ("<img src='SRC'>".into(), 8.0, 8.0),
        (
            "<img src='SRC' width=1600 height=400 style='max-width:100%;height:auto'>".into(),
            800.0,
            800.0,
        ),
    ] {
        let page = body(&format!("{}<p>depois</p>", img.replace("SRC", png)));
        let (y, w, h) = page
            .commands
            .iter()
            .find_map(|c| match c {
                PaintCommand::Image { y, w, h, .. } => Some((*y, *w, *h)),
                _ => None,
            })
            .expect("image painted");
        assert_eq!((w, h), (width, height), "{img}");
        assert!(run(&page, "depois").y >= y + h, "{img}");
    }
}

#[test]
fn room_for_a_missing_image_comes_from_its_attributes() {
    let page = body(
        "<img src='data:,' width=400 height=200 style='width:200px;height:auto;display:block'>depois",
    );
    assert!((run(&page, "depois").y - 100.0).abs() < 5.0);
}

#[test]
fn image_inside_a_paragraph_is_painted_on_the_line() {
    let page =
        body("<p>antes <a href='/i'><img src='data:,' alt='' width=50 height=40></a> fim</p>");
    let (before, after) = (run(&page, "antes"), run(&page, "fim"));
    assert!((before.y - after.y).abs() < 0.01);
    assert!(after.x >= before.right + 50.0);
    let link = links(&page)[0];
    assert_eq!((link.width, link.height), (50.0, 40.0));
}

#[test]
fn text_does_not_repeat_the_box_of_its_parent() {
    let page = body(
        "<div style='background:#f00;border:3px solid #0f0;padding:10px;margin:10px'>oi</div>",
    );
    assert_eq!(boxes(&page, RED).len(), 1);
    assert_eq!(boxes(&page, LIME).len(), 4);
}

#[test]
fn margins_collapse_and_auto_margins_centre() {
    let page = body(
        "<div style='height:10px;background:#f00;margin-bottom:30px'></div>\
         <div><div style='height:10px;width:200px;background:#0f0;margin:20px auto'></div></div>",
    );
    let (red, lime) = (boxes(&page, RED)[0], boxes(&page, LIME)[0]);
    assert_eq!(lime.1 - (red.1 + red.3), 30.0);
    assert_eq!((lime.0, lime.2), (300.0, 200.0));
}

#[test]
fn calc_is_never_wider_than_its_percentage() {
    let page = body("<div style='width:calc(100% - 20px);height:5px;background:#f00'></div>");
    assert!(boxes(&page, RED)[0].2 <= W as f32);
}

#[test]
fn pseudo_element_rules_do_not_hit_the_element() {
    let page = layout_page(
        "<style>p::before{display:none} p:after{display:none}</style><p>visível</p>",
        W,
    );
    run(&page, "visível");
}

#[test]
fn accents_survive_next_to_an_entity() {
    let page = body("<p>ação &amp; emoção&nbsp;já</p>");
    assert_eq!(run(&page, "ação").text, "ação & emoção\u{a0}já");
}

#[test]
fn flex_children_carry_their_content() {
    let page = body(
        "<div style='display:flex;gap:10px'><div style='flex:1'>um</div>\
         <div style='flex:1'>dois</div><div style='flex:1'>três</div></div>",
    );
    let xs = ["um", "dois", "três"].map(|t| run(&page, t).x);
    assert_eq!(xs[0], 0.0);
    assert!(
        (xs[1] - 270.0).abs() < 0.5 && (xs[2] - 540.0).abs() < 0.5,
        "{xs:?}"
    );

    let page = body(
        "<div style='display:flex;justify-content:center;align-items:center;height:100px'>\
         <div style='width:100px;height:20px;background:#f00'>x</div></div>",
    );
    assert_eq!(boxes(&page, RED)[0], (350.0, 40.0, 100.0, 20.0));
    assert!(run(&page, "x").y >= 40.0 && run(&page, "x").x == 350.0);
}

#[test]
fn flex_wraps_and_shrinks() {
    let item = "<div style='width:300px;height:10px;background:#f00'></div>";
    let page = body(&format!(
        "<div style='display:flex;flex-wrap:wrap'>{}</div>",
        item.repeat(3)
    ));
    let b = boxes(&page, RED);
    assert_eq!((b[2].0, b[2].1), (0.0, 10.0));
    let page = body(&format!(
        "<div style='display:flex'>{}</div>",
        item.repeat(4)
    ));
    let b = boxes(&page, RED);
    assert!((b[3].0 + b[3].2 - 800.0).abs() < 0.5, "{b:?}");
}

#[test]
fn grid_repeat_and_spans() {
    let page = body(
        "<div style='display:grid;grid-template-columns:repeat(3,1fr);gap:10px'>\
         <div style='grid-column:1/3;background:#f00'>a</div><div style='background:#0f0'>b</div>\
         <div style='background:#00f'>c</div></div>",
    );
    let (a, b, c) = (
        boxes(&page, RED)[0],
        boxes(&page, LIME)[0],
        boxes(&page, BLUE)[0],
    );
    assert!((a.2 - (b.2 * 2.0 + 10.0)).abs() < 0.5, "{a:?} {b:?}");
    assert!((b.0 + b.2 - 800.0).abs() < 0.5 && b.1 == a.1);
    assert!(c.0 == 0.0 && c.1 > a.1);
}

#[test]
fn table_cells_line_up() {
    let page = body(
        "<table><tr><td>nome</td><td>valor</td></tr>\
         <tr><td>um nome mais longo</td><td>1</td></tr>\
         <tr><td colspan=2>rodapé</td></tr></table>",
    );
    let (a, b, c, d) = (
        run(&page, "nome"),
        run(&page, "valor"),
        run(&page, "longo"),
        run(&page, "1"),
    );
    assert_eq!((a.y, a.x, b.x), (b.y, c.x, d.x));
    assert!(c.y > a.y && b.x >= c.right);
    assert!(run(&page, "rodapé").y > c.y);
}

#[test]
fn text_flows_around_floats() {
    let words = "palavra ".repeat(60);
    let page = body(&format!(
        "<div style='float:left;width:200px;height:50px;background:#f00'></div>\
         <div style='float:right;width:100px;height:50px;background:#0f0'></div><p>{words}</p>"
    ));
    assert_eq!(boxes(&page, LIME)[0].0, 700.0);
    let r = runs(&page);
    let beside: Vec<_> = r.iter().filter(|r| r.y < 45.0).collect();
    assert!(!beside.is_empty());
    assert!(beside.iter().all(|r| r.x >= 200.0 && r.right <= 700.5));
    assert!(r.iter().any(|r| r.y > 50.0 && r.x == 0.0));
}

#[test]
fn absolute_boxes_use_their_containing_block() {
    let page = body(
        "<div style='position:relative;height:200px;margin:10px'>\
         <div style='position:absolute;right:10px;bottom:20px;width:60px;height:30px;background:#f00'>\
         </div></div><p>fluxo</p>",
    );
    assert_eq!(boxes(&page, RED)[0], (720.0, 160.0, 60.0, 30.0));
}

#[test]
fn alignment_lists_breaks_and_pre() {
    let page = body("<p style='text-align:right'>fim</p>");
    assert!((run(&page, "fim").right - 800.0).abs() < 0.5);

    let page = body("<ol><li>um</li><li>dois</li></ol>");
    assert_eq!(run(&page, "2.").y, run(&page, "dois").y);
    assert!(run(&page, "2.").right <= run(&page, "dois").x);

    let page = body("a<br>b<br><br>c");
    let step = run(&page, "b").y - run(&page, "a").y;
    assert!(step > 10.0);
    assert!((run(&page, "c").y - run(&page, "b").y - 2.0 * step).abs() < 0.01);

    let page = body("<pre>a\n   b</pre>");
    assert_eq!(run(&page, "b").text, "   b");
    assert!(run(&page, "b").y > run(&page, "a").y);
}

#[test]
fn deep_nesting_is_not_quadratic_or_worse() {
    // Each level measures its content: without memoization this never ends.
    for (open, close) in [
        ("<div style='display:flex'>", "</div>"),
        ("<table><tr><td>", "</td></tr></table>"),
        ("<span style='display:inline-block'>", "</span>"),
        ("<span>", "</span>"),
        ("<div style='float:left'>", "</div>"),
    ] {
        let html = format!("{}x{}", open.repeat(150), close.repeat(150));
        let page = std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(move || body(&html))
            .unwrap()
            .join()
            .unwrap();
        run(&page, "x");
    }
}

#[test]
fn unitless_zero_is_a_length() {
    let page = body(
        "<div style='box-shadow:0 4px 12px #000;width:100px;height:50px'></div>\
         <button style='border:0;background:#f00'>ok</button>",
    );
    let shadow = page.commands.iter().find_map(|c| match c {
        PaintCommand::Shadow { x, y, blur, .. } => Some((*x, *y, *blur)),
        _ => None,
    });
    assert_eq!(shadow, Some((0.0, 4.0, 12.0)));
    let around = page
        .commands
        .iter()
        .filter(|c| matches!(c, PaintCommand::RoundedRect { .. }))
        .count();
    assert_eq!(around, 1, "only the background of the button");
}

#[test]
fn oversized_radius_is_reduced_to_the_box() {
    let html = "<body style='margin:0'><div style='width:100px;height:40px;background:#f00;border-radius:999px'>";
    let font = FontRasterizer::shared().expect("system font");
    let canvas = lite_engine::render_html(html, W, font);
    let at = |x: usize, y: usize| &canvas.pixels[(y * W as usize + x) * 4..][..3];
    assert_eq!(at(50, 20), [255, 0, 0], "centre");
    assert_eq!(at(50, 1), [255, 0, 0], "top edge");
    assert_eq!(at(1, 1), [255, 255, 255], "corner");
}

/// Pages control every number that layout sees.
#[test]
fn absurd_values_never_break_the_layout() {
    let values = [
        "0",
        "-50px",
        "1e30px",
        "99999999999px",
        "-1e38px",
        "250%",
        "auto",
        "0.001px",
    ];
    let boxes = [
        "display:block",
        "display:flex",
        "display:flex;flex-wrap:wrap",
        "display:grid",
        "display:grid;grid-template-columns:repeat(3,1fr)",
        "display:inline-block",
        "display:table",
        "float:left",
        "float:right",
        "position:absolute",
        "position:relative",
        "display:flex;flex-direction:column",
        "display:inline",
    ];
    let props = [
        "width",
        "height",
        "margin",
        "padding",
        "left",
        "top",
        "border-width",
        "font-size",
        "gap",
        "min-width",
        "max-width",
        "line-height",
        "flex-basis",
    ];
    for outer in boxes {
        for prop in props {
            for value in values {
                let page = body(&format!(
                    "<div style='{outer};{prop}:{value}'>um <b style='{prop}:{value}'>dois</b>\
                     <div style='{outer};{prop}:{value}'>x<img alt=a style='{prop}:{value}'></div>\
                     <table><tr><td colspan=0 rowspan=99999 style='{prop}:{value}'>c</table></div>",
                ));
                assert!(page.height <= 16_000_000, "{outer};{prop}:{value}");
            }
        }
    }
}

#[test]
fn fixed_tables_ignore_their_content() {
    let long = "palavra ".repeat(60);
    let page = body(&format!(
        "<table style='table-layout:fixed;width:300px;border-spacing:0'><tr>\
         <td style='width:60px;padding:0'>um<td style='padding:0'>dois\
         <tr><td><td><div style='white-space:nowrap;overflow:hidden'>{long}</div></table>",
    ));
    let runs = runs(&page);
    let x = |t: &str| runs.iter().find(|r| r.text.trim() == t).expect(t).x;
    assert_eq!(x("dois") - x("um"), 60.0);
}

#[test]
fn backgrounds_have_layers_and_sizes() {
    let page = body(
        "<div style='height:40px;background:linear-gradient(red,red) 0 100%/100% 4px no-repeat,\
         linear-gradient(blue,blue)'></div>",
    );
    let heights: Vec<f32> = page
        .commands
        .iter()
        .filter_map(|c| match c {
            PaintCommand::Gradient { h, .. } => Some(*h),
            _ => None,
        })
        .collect();
    assert_eq!(heights, [40.0, 4.0], "the first one is on top");
}

#[test]
fn undefined_elements_and_plain_items() {
    let page = body(
        "<style>:not(:defined){display:none}</style><x-y>sumiu</x-y><p>fica</p>\
         <ul><li>com<li style='display:block'>sem</ul>",
    );
    let texts: Vec<String> = runs(&page).into_iter().map(|r| r.text).collect();
    let all = texts.join("|");
    assert!(!all.contains("sumiu") && all.contains("fica"), "{all}");
    assert_eq!(all.matches('•').count(), 1, "{all}");
}
