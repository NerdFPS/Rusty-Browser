//! Style tree to box tree.
//!
//! A block container holds either only block-level boxes or only inline
//! content: runs of inline content between blocks are wrapped in anonymous
//! boxes.

use crate::inline::{InlineBox, InlineContent, InlineItem, InlineStyle};
use crate::{border_widths, BoxContent, LayoutBox, Rect, ROOT_TAG};
use core_dom::dom::{ElementData, Node};
use css_style::style::{
    ComputedStyle, Display, Float, ListStyleType, Overflow, Position, StyleTree, TextAlign,
    TextDecoration, TextTransform, VerticalAlign, WhiteSpace,
};
use paint::paint::FontChoice;
use std::cell::Cell;
use std::rc::Rc;

/// How deep a block is searched for inside an inline element. Deeper ones are
/// flattened into the line; without a limit the search is quadratic.
const BLOCK_SEARCH_DEPTH: u32 = 64;

pub(crate) fn build_root(node: &StyleTree) -> LayoutBox {
    let mut root = build_box(node, &Page { root: node.node });
    root.tag = Some(ROOT_TAG.to_string());
    root
}

/// What building a box may need from the rest of the page.
struct Page<'a> {
    root: &'a Node,
}

/// Children as boxes see them: `display: contents` is replaced by its own.
fn children<'t, 'a>(list: &'t [StyleTree<'a>]) -> Vec<&'t StyleTree<'a>> {
    fn add<'t, 'a>(list: &'t [StyleTree<'a>], out: &mut Vec<&'t StyleTree<'a>>) {
        for c in list {
            if c.style.display == Display::Contents {
                add(&c.children, out);
            } else {
                out.push(c);
            }
        }
    }
    let mut out = Vec::with_capacity(list.len());
    add(list, &mut out);
    out
}

fn element<'a>(node: &StyleTree<'a>) -> Option<&'a ElementData> {
    match node.node {
        Node::Element(e) => Some(e),
        _ => None,
    }
}

fn new_box(style: ComputedStyle, content: BoxContent) -> LayoutBox {
    LayoutBox {
        style,
        bounds: Rect::default(),
        content,
        tag: None,
        attrs: Default::default(),
        uid: 0,
        marker: None,
        scroll: (0.0, 0.0),
        resolved_for: 0.0,
        base_height: None,
        forced_height: None,
        widths: Cell::new(None),
        natural: Cell::new(None),
    }
}

/// Anonymous box: only the inherited properties that layout needs.
fn anonymous(parent: &ComputedStyle, display: Display, content: BoxContent) -> LayoutBox {
    let style = ComputedStyle {
        display,
        font_size: parent.font_size,
        line_height: parent.line_height,
        line_height_px: parent.line_height_px,
        text_align: parent.text_align,
        visibility: parent.visibility,
        ..ComputedStyle::default()
    };
    new_box(style, content)
}

fn build_box(node: &StyleTree, page: &Page) -> LayoutBox {
    let mut style = node.style.clone();
    let e = element(node);
    let tag = e.map(|e| e.tag.as_str());
    let uid = e.map_or(0, |e| e.uid);
    let base = Rc::new(InlineStyle::for_block(&style, uid));

    let content = match tag {
        _ if style.content.is_some() => {
            let mut c = InlineContent::new(&base);
            c.push_text(style.content.as_deref().unwrap_or_default(), &base);
            BoxContent::Inline(c)
        }
        Some("svg") => BoxContent::Svg(crate::svg::to_xml(node, page.root).into()),
        Some("img" | "video" | "audio" | "iframe" | "object" | "canvas" | "embed") => {
            BoxContent::Empty
        }
        Some("input") => e.map_or(BoxContent::Empty, |e| input_content(e, &base)),
        Some("select") => {
            let mut c = InlineContent::new(&base);
            c.push_text(&selected_option(node), &base);
            BoxContent::Inline(c)
        }
        Some("textarea") => {
            let typed = e.and_then(|e| e.attrs.get("value"));
            let mut c = InlineContent::new(&base);
            match typed {
                Some(v) => c.push_text(v, &base),
                None => node
                    .children
                    .iter()
                    .filter_map(|c| c.node.as_text())
                    .for_each(|t| c.push_text(&t.text, &base)),
            }
            BoxContent::Inline(c)
        }
        _ => match style.display {
            Display::None => BoxContent::Empty,
            Display::Flex | Display::InlineFlex => BoxContent::Flex(items(node, &base, page)),
            Display::Grid | Display::InlineGrid => BoxContent::Grid(items(node, &base, page)),
            Display::Table => {
                let padding = e
                    .and_then(|e| e.attrs.get("cellpadding"))
                    .and_then(|v| v.trim().parse::<f32>().ok());
                let mut rows = Vec::new();
                collect_rows(&children(&node.children), &style, padding, page, &mut rows);
                BoxContent::Table(rows)
            }
            _ => flow_content(&children(&node.children), &style, &base, page),
        },
    };

    let centred = tag == Some("center")
        || e.and_then(|e| e.attrs.get("align"))
            .is_some_and(|a| a.eq_ignore_ascii_case("center") && tag != Some("table"));
    if style.display == Display::Inline {
        // Made block-level by its content or by its position.
        style.display = Display::Block;
    }
    if matches!(tag, Some("html" | "body")) {
        // It is the window that scrolls.
        style.overflow = Overflow::Visible;
    }
    let mut b = new_box(style, content);
    if let Some(e) = e {
        b.tag = Some(e.tag.clone());
        b.attrs.clone_from(&e.attrs);
        b.uid = uid;
    }
    if centred {
        b.for_each_child_mut(&mut |c| {
            if c.tag.is_some() && c.style.margin.left == 0.0 && c.style.margin.right == 0.0 {
                c.style.margin_left_auto = true;
                c.style.margin_right_auto = true;
            }
        });
    }
    if let BoxContent::Block(children) = &mut b.content {
        number_list_items(e, children);
    }
    b
}

fn is_out_of_flow(style: &ComputedStyle) -> bool {
    style.float != Float::None || matches!(style.position, Position::Absolute | Position::Fixed)
}

/// Sized by themselves rather than by the text around them.
fn is_atomic(node: &StyleTree) -> bool {
    let by_tag = element(node).is_some_and(|e| {
        matches!(
            e.tag.as_str(),
            "img"
                | "svg"
                | "input"
                | "button"
                | "select"
                | "textarea"
                | "video"
                | "audio"
                | "iframe"
                | "canvas"
        )
    });
    by_tag || !matches!(node.style.display, Display::Inline | Display::Contents)
}

fn is_inline_level(node: &StyleTree) -> bool {
    match node.style.display {
        Display::InlineBlock | Display::InlineFlex | Display::InlineGrid => true,
        Display::Inline => is_atomic(node) || !contains_block(node, BLOCK_SEARCH_DEPTH),
        _ => false,
    }
}

fn contains_block(node: &StyleTree, depth: u32) -> bool {
    depth > 0
        && node.children.iter().any(|c| {
            element(c).is_some()
                && !is_out_of_flow(&c.style)
                && match c.style.display {
                    Display::None
                    | Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid => false,
                    Display::Inline | Display::Contents => {
                        !is_atomic(c) && contains_block(c, depth - 1)
                    }
                    _ => true,
                }
        })
}

/// Children of a block container.
fn flow_content(
    children: &[&StyleTree],
    style: &ComputedStyle,
    base: &Rc<InlineStyle>,
    page: &Page,
) -> BoxContent {
    let mut blocks: Vec<LayoutBox> = Vec::new();
    let mut run = InlineContent::new(base);
    let flush = |run: &mut InlineContent, blocks: &mut Vec<LayoutBox>| {
        let done = std::mem::replace(run, InlineContent::new(base));
        if !done.is_blank() {
            blocks.push(anonymous(style, Display::Block, BoxContent::Inline(done)));
        }
    };
    let mut i = 0;
    while let Some(&c) = children.get(i) {
        i += 1;
        match c.node {
            Node::Text(t) => run.push_text(&t.text, base),
            Node::Element(_) => {
                if c.style.display == Display::None {
                    continue;
                }
                if is_out_of_flow(&c.style) || is_inline_level(c) {
                    collect_inline(c, base, page, &mut run);
                } else if is_table_part(c.style.display) {
                    // Rows or cells without a table around them.
                    let end = children[i..]
                        .iter()
                        .position(|n| element(n).is_some() && !is_table_part(n.style.display))
                        .map_or(children.len(), |n| i + n);
                    let mut rows = Vec::new();
                    collect_rows(&children[i - 1..end], style, None, page, &mut rows);
                    i = end;
                    flush(&mut run, &mut blocks);
                    blocks.push(anonymous(style, Display::Table, BoxContent::Table(rows)));
                } else {
                    flush(&mut run, &mut blocks);
                    blocks.push(build_box(c, page));
                }
            }
            _ => {}
        }
    }
    if blocks.is_empty() {
        BoxContent::Inline(run)
    } else {
        flush(&mut run, &mut blocks);
        BoxContent::Block(blocks)
    }
}

fn collect_inline(
    node: &StyleTree,
    parent: &Rc<InlineStyle>,
    page: &Page,
    run: &mut InlineContent,
) {
    let Some(e) = element(node) else {
        if let Node::Text(t) = node.node {
            run.push_text(&t.text, parent);
        }
        return;
    };
    let style = &node.style;
    if style.display == Display::None {
        return;
    }
    if e.tag == "br" {
        run.items.push(InlineItem::Break);
        return;
    }
    if is_out_of_flow(style) || is_atomic(node) {
        let mut b = build_box(node, page);
        if parent.opacity < 1.0 {
            b.style.opacity *= parent.opacity;
        }
        run.items.push(InlineItem::Atom(Box::new(b)));
        return;
    }
    let own = Rc::new(inline_style(e, style, parent));
    let border = border_widths(&style.border);
    let mut edge = |width: f32, style: &Rc<InlineStyle>| {
        if width != 0.0 {
            run.items.push(InlineItem::Edge {
                width,
                style: Rc::clone(style),
            });
        }
    };
    edge(style.margin.left, parent);
    edge(style.padding.left + border.left, &own);
    if let Some(text) = &style.content {
        run.push_text(text, &own);
    }
    for c in children(&node.children) {
        collect_inline(c, &own, page, run);
    }
    let mut edge = |width: f32, style: &Rc<InlineStyle>| {
        if width != 0.0 {
            run.items.push(InlineItem::Edge {
                width,
                style: Rc::clone(style),
            });
        }
    };
    edge(style.padding.right + border.right, &own);
    edge(style.margin.right, parent);
}

fn inline_style(e: &ElementData, style: &ComputedStyle, parent: &InlineStyle) -> InlineStyle {
    // Generated content belongs to the element around it.
    let uid = if e.uid == 0 { parent.uid } else { e.uid };
    let mut s = InlineStyle::for_block(style, uid);
    s.opacity = parent.opacity * style.opacity;
    s.underline |= parent.underline;
    s.strike |= parent.strike;
    s.overline |= parent.overline;
    s.shift = parent.shift
        + match style.vertical_align {
            VerticalAlign::Super => -0.4 * style.font_size,
            VerticalAlign::Sub => 0.2 * style.font_size,
            _ => 0.0,
        };
    let border = border_widths(&style.border);
    let framed = border.left + border.right + border.top + border.bottom > 0.0;
    s.frame = if framed || style.background_color.a > 0 {
        Some(Rc::new(InlineBox {
            background: style.background_color,
            radius: style.border_radius,
            border: style.border,
            above: style.padding.top + border.top,
            below: style.padding.bottom + border.bottom,
        }))
    } else {
        parent.frame.clone()
    };
    s
}

impl InlineStyle {
    /// Style of the text directly inside a block container.
    pub(crate) fn for_block(style: &ComputedStyle, uid: u32) -> Self {
        Self {
            color: style.color,
            font_size: style.font_size,
            font_weight: style.font_weight,
            italic: style.font_style != css_style::style::FontStyle::Normal,
            font: FontChoice::from_family(&style.font_family),
            line_height: style.line_px(),
            white_space: style.white_space,
            underline: style.text_decoration == TextDecoration::Underline,
            strike: style.text_decoration == TextDecoration::LineThrough,
            overline: style.text_decoration == TextDecoration::Overline,
            shift: 0.0,
            // That of a block applies to the whole of it.
            opacity: 1.0,
            visible: style.visibility == css_style::style::Visibility::Visible,
            uid,
            cursor: style.cursor,
            click_through: style.click_through,
            break_words: style.break_words,
            transform: style.text_transform,
            spacing: (style.letter_spacing, style.word_spacing),
            frame: None,
        }
    }
}

/// Children of a flex or grid container: each one is an item.
fn items(node: &StyleTree, base: &Rc<InlineStyle>, page: &Page) -> Vec<LayoutBox> {
    let mut out = Vec::new();
    for c in children(&node.children) {
        match c.node {
            Node::Text(t) => {
                let mut run = InlineContent::new(base);
                run.push_text(&t.text, base);
                if !run.is_blank() {
                    out.push(anonymous(
                        &node.style,
                        Display::Block,
                        BoxContent::Inline(run),
                    ));
                }
            }
            Node::Element(_) if c.style.display != Display::None => {
                let mut b = build_box(c, page);
                b.style.float = Float::None;
                out.push(b);
            }
            _ => {}
        }
    }
    out
}

fn is_table_part(d: Display) -> bool {
    matches!(
        d,
        Display::TableRow
            | Display::TableCell
            | Display::TableHeaderGroup
            | Display::TableFooterGroup
            | Display::TableRowGroup
            | Display::TableColumnGroup
            | Display::TableColumn
            | Display::TableCaption
    )
}

/// Rows of a table: groups are flattened and stray cells get a row.
fn collect_rows(
    list: &[&StyleTree],
    parent: &ComputedStyle,
    padding: Option<f32>,
    page: &Page,
    rows: &mut Vec<LayoutBox>,
) {
    let mut stray: Vec<LayoutBox> = Vec::new();
    let flush = |stray: &mut Vec<LayoutBox>, rows: &mut Vec<LayoutBox>| {
        if !stray.is_empty() {
            let cells = BoxContent::Table(std::mem::take(stray));
            rows.push(anonymous(parent, Display::TableRow, cells));
        }
    };
    for &c in list {
        if element(c).is_none() {
            continue;
        }
        match c.style.display {
            Display::None | Display::TableColumn | Display::TableColumnGroup => {}
            Display::TableRow => {
                flush(&mut stray, rows);
                let mut row = new_box(c.style.clone(), BoxContent::Empty);
                let mut cells = Vec::new();
                for cell in children(&c.children) {
                    if element(cell).is_some() && cell.style.display != Display::None {
                        cells.push(cell_box(cell, padding, page));
                    }
                }
                row.content = BoxContent::Table(cells);
                row.tag = element(c).map(|e| e.tag.clone());
                row.uid = element(c).map_or(0, |e| e.uid);
                rows.push(row);
            }
            Display::TableHeaderGroup | Display::TableRowGroup | Display::TableFooterGroup => {
                flush(&mut stray, rows);
                collect_rows(&children(&c.children), &c.style, padding, page, rows);
            }
            Display::TableCell => stray.push(cell_box(c, padding, page)),
            _ => {
                flush(&mut stray, rows);
                let mut b = build_box(c, page);
                if c.style.display == Display::TableCaption {
                    b.style.text_align = TextAlign::Center;
                }
                rows.push(b);
            }
        }
    }
    flush(&mut stray, rows);
}

fn cell_box(node: &StyleTree, padding: Option<f32>, page: &Page) -> LayoutBox {
    let mut b = build_box(node, page);
    b.style.display = Display::TableCell;
    b.style.float = Float::None;
    // `cellpadding` is weaker than CSS: it only replaces the default 1px.
    let p = &mut b.style.padding;
    if let Some(v) = padding.filter(|v| v.is_finite() && *v >= 0.0) {
        for side in [&mut p.left, &mut p.right, &mut p.top, &mut p.bottom] {
            if *side == 1.0 {
                *side = v;
            }
        }
    }
    b
}

fn number_list_items(list: Option<&ElementData>, children: &mut [LayoutBox]) {
    let number = |e: Option<&String>| e.and_then(|v| v.trim().parse::<i32>().ok());
    let mut n = number(list.and_then(|e| e.attrs.get("start"))).unwrap_or(1);
    for item in children {
        if item.tag.as_deref() != Some("li") {
            continue;
        }
        n = number(item.attrs.get("value")).unwrap_or(n);
        if !item.style.plain_item {
            item.marker = marker(item.style.list_style_type, n);
        }
        n = n.saturating_add(1);
    }
}

fn marker(kind: ListStyleType, n: i32) -> Option<String> {
    let letter = |first: u8| {
        // 1..=26 is a..=z; beyond that, plain numbers.
        u8::try_from(n - 1).ok().filter(|i| *i < 26).map_or_else(
            || format!("{n}."),
            |i| format!("{}.", char::from(first + i)),
        )
    };
    Some(match kind {
        ListStyleType::None => return None,
        ListStyleType::Disc => "\u{2022}".into(),
        ListStyleType::Circle => "\u{25CB}".into(),
        ListStyleType::Square => "\u{25AA}".into(),
        ListStyleType::Decimal => format!("{n}."),
        ListStyleType::DecimalLeadingZero => format!("{n:02}."),
        ListStyleType::LowerAlpha => letter(b'a'),
        ListStyleType::UpperAlpha => letter(b'A'),
        ListStyleType::LowerRoman => format!("{}.", roman(n)),
        ListStyleType::UpperRoman => format!("{}.", roman(n).to_uppercase()),
    })
}

fn roman(n: i32) -> String {
    if !(1..4000).contains(&n) {
        return n.to_string();
    }
    let mut n = n;
    let mut out = String::new();
    for (value, text) in [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ] {
        while n >= value {
            out.push_str(text);
            n -= value;
        }
    }
    out
}

fn input_content(e: &ElementData, base: &Rc<InlineStyle>) -> BoxContent {
    let kind = e.attrs.get("type").map_or("text", String::as_str);
    let default = match kind.to_ascii_lowercase().as_str() {
        "submit" => "Enviar",
        "reset" => "Limpar",
        "button" => "",
        // Painted by `paint_tree`: their text does not affect the layout.
        _ => return BoxContent::Empty,
    };
    let mut c = InlineContent::new(base);
    let label = e.attrs.get("value").map_or(default, String::as_str);
    c.push_text(label, base);
    BoxContent::Inline(c)
}

/// Label shown by a closed `<select>`.
fn selected_option(select: &StyleTree) -> String {
    fn options<'t, 'a>(node: &'t StyleTree<'a>, out: &mut Vec<&'t StyleTree<'a>>) {
        for c in &node.children {
            match element(c).map(|e| e.tag.as_str()) {
                Some("option") => out.push(c),
                Some("optgroup") => options(c, out),
                _ => {}
            }
        }
    }
    let mut all = Vec::new();
    options(select, &mut all);
    let chosen = all
        .iter()
        .find(|o| element(o).is_some_and(|e| e.attrs.contains_key("selected")))
        .or(all.first());
    let mut label: String = chosen.map_or(String::new(), |o| {
        o.children
            .iter()
            .filter_map(|c| c.node.as_text())
            .map(|t| t.text.as_str())
            .collect()
    });
    label.push_str(" \u{25BE}");
    label
}

impl InlineContent {
    pub(crate) fn push_text(&mut self, text: &str, style: &Rc<InlineStyle>) {
        if text.is_empty() {
            return;
        }
        let mut text = std::borrow::Cow::Borrowed(text);
        if matches!(style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap) {
            if text.contains(['\t', '\r']) {
                text = text.replace('\r', "").replace('\t', "        ").into();
            }
        } else if text.contains(|c: char| c.is_ascii_whitespace() && c != ' ')
            || text.contains("  ")
        {
            text = collapse_spaces(&text).into();
        }
        match style.transform {
            TextTransform::None | TextTransform::FullWidth => {}
            TextTransform::Uppercase => text = text.to_uppercase().into(),
            TextTransform::Lowercase => text = text.to_lowercase().into(),
            TextTransform::Capitalize => {
                let mut inside = false;
                let mut out = String::with_capacity(text.len());
                for c in text.chars() {
                    if inside {
                        out.push(c);
                    } else {
                        out.extend(c.to_uppercase());
                    }
                    inside = c.is_alphanumeric() || (inside && c == '\'');
                }
                text = out.into();
            }
        }
        self.items.push(InlineItem::Text {
            text: text.into(),
            style: Rc::clone(style),
        });
    }
}

/// Every run of white space becomes one space.
fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        let is_space = c.is_ascii_whitespace();
        if !is_space {
            out.push(c);
        } else if !space {
            out.push(' ');
        }
        space = is_space;
    }
    out
}
