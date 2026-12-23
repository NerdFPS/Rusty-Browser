use super::*;
use crate::style::{build_style_tree, ComputedStyle, StyleTree};
use core_dom::dom::Node;

/// Style of the element with `id="x"`.
fn styled(css: &str, html: &str) -> ComputedStyle {
    fn find(t: &StyleTree) -> Option<ComputedStyle> {
        let wanted = |n: &Node| n.as_element().is_some_and(|e| e.id() == Some("x"));
        if wanted(t.node) {
            return Some(t.style.clone());
        }
        t.children.iter().find_map(find)
    }
    let dom = core_dom::html::parse(html);
    let sheet = parse(css).into();
    let tree = build_style_tree(&dom, &sheet);
    find(&tree).expect("#x")
}

/// Same as [`styled`], with the `<style>` elements of the page, each one in
/// the tree where it is.
fn styled_page(html: &str) -> Vec<(String, Color, Color)> {
    fn walk(t: &StyleTree, out: &mut Vec<(String, Color, Color)>) {
        if let Some(id) = t.node.as_element().and_then(|e| e.id()) {
            out.push((id.to_string(), t.style.background_color, t.style.color));
        }
        t.children.iter().for_each(|c| walk(c, out));
    }
    let d = core_dom::html::parse_document(html);
    let css = |root| {
        let styles = d.descendants(root).filter(|n| d.tag(*n) == "style");
        parse(&styles.map(|n| d.text_content(n)).collect::<String>())
    };
    let mut sheets = Sheets::from(css(core_dom::document::ROOT));
    for root in d.shadow_roots() {
        let host = d.host(root).unwrap();
        sheets.shadows.insert(host, css(root).into());
    }
    let node = d.to_node();
    let mut out = Vec::new();
    walk(&build_style_tree(&node, &sheets), &mut out);
    out
}

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

/// Is `#x` red under a rule with this selector?
fn hits(selector: &str, html: &str) -> bool {
    styled(&format!("{selector} {{ color: red }}"), html).color == RED
}

#[test]
fn specificity_beats_order() {
    let html = "<div id=x class='a b'></div>";
    for (css, expected) in [
        ("#x{color:red} .a{color:blue}", RED),
        (".a.b{color:red} .a{color:blue}", RED),
        (".a{color:red} div{color:blue}", RED),
        (".a{color:red} .b{color:blue}", BLUE),
        ("div{color:red !important} #x{color:blue}", RED),
        (":where(#x){color:blue} div{color:red}", RED),
        (":is(#x,p){color:red} .a.b{color:blue}", RED),
        ("@layer base{#x{color:blue}} div{color:red}", RED),
        (
            "@layer a,b; @layer b{div{color:red}} @layer a{#x{color:blue}}",
            RED,
        ),
    ] {
        assert_eq!(styled(css, html).color, expected, "{css}");
    }
    let inline = "<div id=x style='color:red'></div>";
    assert_eq!(styled("#x{color:blue}", inline).color, RED);
    assert_eq!(styled("div{color:blue!important}", inline).color, BLUE);
}

#[test]
fn combinators() {
    let html = "<main><p class=a></p><p class=b></p><p id=x><b></b></p><i></i></main>";
    for s in [
        ".b + p",
        ".a ~ p",
        "main > p",
        "main p",
        "p + p + #x",
        "p:nth-child(3)",
        "p:nth-of-type(odd)",
        "p:nth-last-child(2)",
        "p:last-of-type",
        "#x:not(.a, .b)",
        "p:has(> b)",
        "p:has(+ i)",
        "main :is(p, i):not(.a):not(.b)",
        "*|p",
        "P",
    ] {
        assert!(hits(s, html), "{s}");
    }
    for s in [
        ".a + #x",
        "i ~ p",
        "body > p",
        "p:first-child",
        "p:nth-child(2n)",
        "p:only-child",
        "p:has(> i)",
        "p:empty",
        "main > b",
        "p:hover",
        "p:visited",
        ".b > p",
        "p::before",
        "p:bogus",
        "p, :bogus",
        "p..a",
    ] {
        assert!(!hits(s, html), "{s}");
    }
}

#[test]
fn attributes() {
    let html = "<a id=x href='https://a.com/b.PDF' data-k='one two' lang='pt-BR' type=TEXT>";
    for s in [
        "[href]",
        "[href^='https']",
        "[href$=\".pdf\" i]",
        "[href*=\"a.com\"]",
        "[data-k~=two]",
        "[lang|=pt]",
        "[type=text]",
        "a[data-k='one two']",
        ":link",
    ] {
        assert!(hits(s, html), "{s}");
    }
    for s in [
        "[href$='.pdf']",
        "[data-k=one]",
        "[lang|=p]",
        "[nope]",
        "[href^='']",
    ] {
        assert!(!hits(s, html), "{s}");
    }
}

#[test]
fn escaped_names() {
    assert!(hits(r".md\:w-1\/2", "<p id=x class='md:w-1/2'>"));
    assert!(hits(r".\31 0", "<p id=x class=10>"));
}

#[test]
fn variables() {
    let html = "<div><p id=x></p></div>";
    let color = |css: &str| styled(css, html).color;
    assert_eq!(color(":root{--c:red} p{color:var(--c)}"), RED);
    assert_eq!(color("div{--c:red} p{color:var(--c)}"), RED);
    assert_eq!(color("div{--c:blue} p{--c:red;color:var(--c)}"), RED);
    assert_eq!(color("p{color:var(--nope, red)}"), RED);
    assert_eq!(color("p{color:var(--nope, var(--n2, #f00))}"), RED);
    assert_eq!(color("div{--a:var(--b);--b:red} p{color:var(--a)}"), RED);
    assert_eq!(color("div{--r:255,0,0} p{color:rgb(var(--r))}"), RED);
    // Circular, missing: the property is ignored, nothing hangs.
    assert_eq!(
        color("p{--a:var(--b);--b:var(--a);color:var(--a)}"),
        Color::BLACK
    );
    let s = styled("div{--s:4px} p{padding:var(--s) calc(var(--s)*2)}", html);
    assert_eq!((s.padding.top, s.padding.left), (4.0, 8.0));
}

#[test]
fn nested_rules_and_media() {
    let html = "<div class=a><p id=x class=b></p></div>";
    assert!(hits(".a { p", html)); // unfinished sheet
    for css in [
        ".a{color:blue; p{color:red}}",
        ".a{& .b{color:red}}",
        "p{&.b{color:red}}",
        "p{color:blue; @media (min-width:100px){color:red}}",
        "@media screen and (min-width:600px){p{color:red}}",
        "@media print, (width >= 600px){p{color:red}}",
        "@media (400px <= width < 5000px){p{color:red}}",
        "@media not print{p{color:red}}",
        "@media (max-width:99em) and (orientation:landscape){p{color:red}}",
        "@supports (display:grid){p{color:red}}",
        "/* } */ p{color:/* ; */red} /* open",
        "p{color:blue;;color:red}",
        "@font-face{src:url(a;b)} @unknown x; p{color:red}",
        "p{background:url(data:x;y{z);color:red}",
        "p{content:'}';color:red}",
    ] {
        assert_eq!(styled(css, html).color, RED, "{css}");
    }
    for css in [
        "@media print{p{color:red}}",
        "@media (max-width:600px){p{color:red}}",
        "@media (prefers-color-scheme:dark){p{color:red}}",
        "@supports not (display:grid){p{color:red}}",
    ] {
        assert_ne!(styled(css, html).color, RED, "{css}");
    }
}

#[test]
fn colors() {
    for (text, expected) in [
        ("#f00", (255, 0, 0, 255)),
        ("#f008", (255, 0, 0, 136)),
        ("#ff000080", (255, 0, 0, 128)),
        ("rgba(10, 20, 30, 0.5)", (10, 20, 30, 128)),
        ("rgb(10 20 30 / 50%)", (10, 20, 30, 128)),
        ("hsl(120, 100%, 50%)", (0, 255, 0, 255)),
        ("hsl(-240deg 100% 50%)", (0, 255, 0, 255)),
        ("RebeccaPurple", (102, 51, 153, 255)),
        ("oklch(62.8% 0.2577 29.23)", (255, 0, 0, 255)),
        ("color-mix(in srgb, red, blue)", (128, 0, 128, 255)),
        ("color-mix(in srgb, red 50%, transparent)", (255, 0, 0, 128)),
    ] {
        let c = parse_color(text).unwrap_or_else(|| panic!("{text}"));
        let close = |a: u8, b: u8| a.abs_diff(b) <= 1;
        let (r, g, b, a) = expected;
        assert!(
            close(c.r, r) && close(c.g, g) && close(c.b, b) && close(c.a, a),
            "{text}: {c:?}"
        );
    }
    for bad in ["#12", "#ggg", "#é12", "rgb(1,2)", "nope", "rgb(a b c)", ""] {
        assert_eq!(parse_color(bad), None, "{bad}");
    }
}

#[test]
fn calculations() {
    let at = |text: &str, base: f32| match parse_value(text) {
        Value::Calc(c) => c.resolve(10.0).at(base),
        Value::Number(n) => n,
        v => panic!("{text}: {v:?}"),
    };
    assert_eq!(at("calc(100% - 20px)", 500.0), 480.0);
    assert_eq!(at("calc((100% - 2em)/2 + 5px)", 500.0), 245.0);
    assert_eq!(at("calc(1px*3 + 2*2px)", 0.0), 7.0);
    assert_eq!(at("calc(10px + -5px)", 0.0), 5.0);
    assert_eq!(at("calc(3 * 2 - 1)", 0.0), 5.0);
    assert_eq!(at("min(100%, 1200px)", 2000.0), 1200.0);
    assert_eq!(at("min(100%, 1200px)", 800.0), 800.0);
    assert_eq!(at("max(50%, 300px)", 400.0), 300.0);
    assert_eq!(at("clamp(10px, 50%, 40px)", 1000.0), 40.0);
    assert_eq!(at("clamp(10px, 50%, 40px)", 2.0), 10.0);
    for bad in [
        "calc()",
        "calc(1px +)",
        "calc(1px / 0)",
        "calc(1px * 2px)",
        "calc((1px)",
    ] {
        assert_eq!(parse_value(bad), Value::None, "{bad}");
    }
    let deep = format!("{}1px{}", "calc(".repeat(9999), ")".repeat(9999));
    assert_eq!(parse_value(&deep), Value::None);
}

#[test]
fn import_addresses() {
    let css =
        "@charset 'x'; @import url(a/b.css); @import \"c.css\" print; @import 'd.css' screen; p{}";
    assert_eq!(imports(css, 800, 600), ["a/b.css", "d.css"]);
}

#[test]
fn keyframes_are_parsed() {
    let sheet = parse("@keyframes pulse{ 0%, 100% {opacity:1} 50% {opacity:.5} }");
    let stops = &sheet.keyframes["pulse"].stops;
    let at: Vec<f32> = stops.iter().map(|s| s.position).collect();
    assert_eq!(at, [0.0, 0.5, 1.0]);
    assert_eq!(stops[1].declarations.len(), 1);
}

#[test]
fn shadow_trees_have_their_own_rules() {
    let all = styled_page(
        "<!DOCTYPE html>
        <style>
            p { color: red } b { background: blue }
            x-a { background: blue } x-a::part(label) { color: blue }
        </style>
        <x-a id=host><template shadowrootmode=open>
            <style>
                :host { background: red; color: blue }
                :host([on]) p { color: red }
                p { background: red }
                ::slotted(b) { background: red; color: red }
                ::slotted(i) { color: red }
            </style>
            <p id=inside>x</p>
            <u id=part part='big label'>x</u>
            <slot name=end></slot><slot id=slot>default</slot>
        </template><b id=b>1</b><i id=i slot=end>2</i><s id=lost slot=none>3</s></x-a>
        <p id=outside>y</p>",
    );
    let names: Vec<&str> = all.iter().map(|(n, ..)| n.as_str()).collect();
    // In the order of the slots, without what has none.
    assert_eq!(
        names,
        ["host", "inside", "part", "i", "slot", "b", "outside"]
    );
    let of = |id: &str| all.iter().find(|(n, ..)| n == id).unwrap();
    assert_eq!((of("host").1, of("host").2), (BLUE, BLUE)); // Outside wins.
    assert_eq!((of("inside").1, of("inside").2), (RED, BLUE));
    assert_eq!(of("part").2, BLUE);
    assert_eq!(of("i").2, RED);
    assert_eq!((of("b").1, of("b").2), (BLUE, RED));
    assert_eq!(
        (of("outside").1, of("outside").2),
        (Color::TRANSPARENT, RED)
    );
}
