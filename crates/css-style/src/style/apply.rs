//! One declaration applied to a style.

use super::*;
use crate::css::{parse_color, resolve_px, split_commas, split_words, Value};

/// Longest result of `var()`: references to references can grow without end.
const MAX_VALUE: usize = 64 * 1024;
const MAX_DEPTH: u32 = 24;

/// Replace `var()`, `env()` and `attr()`. `None` if a variable is missing.
pub(super) fn substitute(
    text: &str,
    property: &str,
    get: &dyn Fn(&str) -> Option<String>,
    e: &ElementData,
    depth: u32,
) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = String::new();
    let mut rest = text;
    loop {
        let next = ["var(", "env(", "attr("]
            .iter()
            .filter_map(|f| rest.find(f).map(|i| (i, f.len())))
            .min();
        let Some((start, len)) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let kind = &rest[start..start + len];
        let inner = &rest[start + len..];
        let mut open = 1;
        let end = inner
            .bytes()
            .position(|c| {
                open += i32::from(c == b'(') - i32::from(c == b')');
                open == 0
            })
            .unwrap_or(inner.len());
        let args = &inner[..end];
        let (name, fallback) = match args.split_once(',') {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (args.trim(), None),
        };
        let value = match kind {
            "var(" => get(name),
            "attr(" => {
                let name = name.split_whitespace().next().unwrap_or("");
                let v = e.attrs.get(&name.to_ascii_lowercase()).cloned();
                if property == "content" {
                    Some(format!(
                        "\"{}\"",
                        v.unwrap_or_default().replace('"', "\\\"")
                    ))
                } else {
                    v
                }
            }
            _ => None,
        };
        match (value, fallback) {
            (Some(v), _) => out.push_str(&v),
            (None, Some(f)) => out.push_str(&substitute(f, property, get, e, depth + 1)?),
            (None, None) if kind == "env(" => out.push_str("0px"),
            (None, None) => return None,
        }
        if out.len() > MAX_VALUE {
            return None;
        }
        rest = inner.get(end + 1..).unwrap_or("");
    }
    Some(out)
}

/// Logical names and prefixed names, for left-to-right text.
fn physical(p: &str) -> &str {
    match p {
        "margin-inline-start" => "margin-left",
        "margin-inline-end" => "margin-right",
        "margin-block-start" => "margin-top",
        "margin-block-end" => "margin-bottom",
        "padding-inline-start" => "padding-left",
        "padding-inline-end" => "padding-right",
        "padding-block-start" => "padding-top",
        "padding-block-end" => "padding-bottom",
        "inset-inline-start" => "left",
        "inset-inline-end" => "right",
        "inset-block-start" => "top",
        "inset-block-end" => "bottom",
        "border-inline-start" => "border-left",
        "border-inline-end" => "border-right",
        "border-block-start" => "border-top",
        "border-block-end" => "border-bottom",
        "inline-size" => "width",
        "block-size" => "height",
        "min-inline-size" => "min-width",
        "max-inline-size" => "max-width",
        "min-block-size" => "min-height",
        "max-block-size" => "max-height",
        "border-start-start-radius" => "border-top-left-radius",
        "border-start-end-radius" => "border-top-right-radius",
        "border-end-start-radius" => "border-bottom-left-radius",
        "border-end-end-radius" => "border-bottom-right-radius",
        "word-break" | "word-wrap" => "overflow-wrap",
        "grid-gap" => "gap",
        "grid-row-gap" => "row-gap",
        "grid-column-gap" => "column-gap",
        "overflow-x" | "overflow-y" | "overflow-inline" | "overflow-block" => "overflow-axis",
        "text-decoration-line" => "text-decoration",
        _ => p
            .strip_prefix("-webkit-")
            .filter(|n| {
                n.starts_with("flex")
                    || n.starts_with("align")
                    || n.starts_with("justify")
                    || n.starts_with("transform")
                    || n.starts_with("box-s")
                    || n.starts_with("animation")
            })
            .unwrap_or(p),
    }
}

fn items(v: &Value) -> &[Value] {
    match v {
        Value::List(l) => l,
        v => std::slice::from_ref(v),
    }
}

fn layers(v: &Value) -> &[Value] {
    match v {
        Value::Commas(l) => l,
        v => std::slice::from_ref(v),
    }
}

/// Values of the top, right, bottom and left sides.
fn sides(v: &Value) -> Option<[&Value; 4]> {
    Some(match items(v) {
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}

/// `px + percent`; a plain number only if it is zero.
fn linear(v: &Value, em: f32) -> Option<Linear> {
    let l = match v {
        Value::Length(n, unit) => Linear::px(resolve_px(*n, *unit, em)),
        Value::Percentage(p) => Linear {
            percent: *p,
            ..Linear::px(0.0)
        },
        Value::Number(0.0) => Linear::px(0.0),
        Value::Calc(c) => c.resolve(em),
        _ => return None,
    };
    (l.px.is_finite() && l.percent.is_finite()).then_some(l)
}

fn px(v: &Value, em: f32) -> Option<f32> {
    linear(v, em)
        .filter(|l| l.percent == 0.0)
        .map(|l| l.at(0.0))
}

/// `Some(None)` is `none`; the outer `None` is an invalid value.
fn size(v: &Value, em: f32) -> Option<Option<Length>> {
    if let Value::Keyword(k) = v {
        return Some(match k.as_str() {
            "none" => None,
            "auto" | "content" => Some(Length::Auto),
            "fit-content"
            | "min-content"
            | "max-content"
            | "-moz-fit-content"
            | "-webkit-fit-content" => Some(Length::FitContent),
            "stretch" | "-webkit-fill-available" | "-moz-available" => Some(Length::Percent(100.0)),
            _ => return None,
        });
    }
    if matches!(v, Value::Function(n, _) if n == "fit-content") {
        return Some(Some(Length::FitContent));
    }
    let l = linear(v, em)?;
    Some(Some(match v {
        Value::Percentage(p) => Length::Percent(*p),
        _ => l.constant().map_or(Length::Calc(l), Length::Px),
    }))
}

fn color(v: &Value, current: Color) -> Option<Color> {
    match v {
        Value::Color(c) => Some(*c),
        Value::Keyword(k) if k == "currentcolor" => Some(current),
        _ => None,
    }
}

fn border_style(k: &str) -> Option<BorderStyle> {
    Some(match k {
        "none" | "hidden" => BorderStyle::None,
        "solid" | "double" | "groove" | "ridge" | "inset" | "outset" => BorderStyle::Solid,
        "dotted" => BorderStyle::Dotted,
        "dashed" => BorderStyle::Dashed,
        _ => return None,
    })
}

fn border_width(v: &Value, em: f32) -> Option<f32> {
    match v {
        Value::Keyword(k) => Some(match k.as_str() {
            "thin" => 1.0,
            "medium" => 3.0,
            "thick" => 5.0,
            _ => return None,
        }),
        v => px(v, em).map(|w| w.max(0.0)),
    }
}

/// `1px solid red`, in any order.
fn border_edge(v: &Value, em: f32) -> BorderEdge {
    let mut edge = BorderEdge::default();
    for v in items(v) {
        if let Some(c) = color(v, BorderEdge::CURRENT) {
            edge.color = c;
        } else if let Some(w) = border_width(v, em) {
            edge.width = w;
        } else if let Value::Keyword(k) = v {
            edge.style = border_style(k).unwrap_or(edge.style);
        }
    }
    edge
}

macro_rules! keywords {
    ($field:expr, $value:expr, { $($($name:literal)|+ => $to:expr),+ $(,)? }) => {
        if let Value::Keyword(k) = $value {
            match k.as_str() {
                $($($name)|+ => $field = $to,)+
                _ => {}
            }
        }
    };
}

/// Apply `name: value`. `first`: only the font size and the colour, on which
/// other values depend.
pub(super) fn declaration(
    s: &mut ComputedStyle,
    name: &str,
    value: &Value,
    parent: &ComputedStyle,
    original: Option<&ComputedStyle>,
    first: bool,
) {
    let name = physical(name);
    if first {
        return apply(s, name, value, parent, original, true);
    }
    // These have their value since the first pass; rules that lost must not
    // bring theirs back.
    let known = (s.font_size, s.color);
    apply(s, name, value, parent, original, false);
    (s.font_size, s.color) = known;
}

fn apply(
    s: &mut ComputedStyle,
    name: &str,
    value: &Value,
    parent: &ComputedStyle,
    original: Option<&ComputedStyle>,
    first: bool,
) {
    if let Value::Keyword(k) = value {
        let initial = ComputedStyle::default;
        let from = match k.as_str() {
            "inherit" => parent,
            "initial" => &initial(),
            "unset" if is_inherited(name) => parent,
            "unset" => &initial(),
            "revert" | "revert-layer" => original.unwrap_or(parent),
            _ => return normal(s, name, value, parent, first),
        };
        if name != "all" {
            return copy(s, name, from);
        }
        for p in RESETTABLE {
            let from = match k.as_str() {
                "unset" if is_inherited(p) => parent,
                _ => from,
            };
            copy(s, p, from);
        }
        return;
    }
    normal(s, name, value, parent, first);
}

/// Properties reset by `all`.
const RESETTABLE: [&str; 30] = [
    "display",
    "position",
    "color",
    "background",
    "font",
    "text-align",
    "white-space",
    "margin",
    "padding",
    "border",
    "border-radius",
    "width",
    "height",
    "min-width",
    "max-width",
    "min-height",
    "max-height",
    "inset",
    "overflow",
    "opacity",
    "box-shadow",
    "float",
    "text-decoration",
    "text-transform",
    "letter-spacing",
    "cursor",
    "visibility",
    "outline",
    "box-sizing",
    "transform",
];

fn is_inherited(name: &str) -> bool {
    name.starts_with("font")
        || matches!(
            name,
            "color"
                | "line-height"
                | "text-align"
                | "text-indent"
                | "white-space"
                | "overflow-wrap"
                | "text-transform"
                | "letter-spacing"
                | "word-spacing"
                | "list-style"
                | "list-style-type"
                | "cursor"
                | "visibility"
                | "pointer-events"
        )
}

/// Take a property from another style (`inherit`, `initial`...).
fn copy(s: &mut ComputedStyle, name: &str, from: &ComputedStyle) {
    macro_rules! take {
        ($($field:ident).+) => { s.$($field).+ = from.$($field).+.clone() };
    }
    match name {
        "display" => {
            take!(display);
            take!(plain_item);
        }
        "position" => take!(position),
        "color" => take!(color),
        "background" => {
            take!(background_color);
            take!(background_image);
            take!(lower_backgrounds);
            take!(background_size);
            take!(background_position);
            take!(background_repeat);
        }
        "background-color" => take!(background_color),
        "background-image" => {
            take!(background_image);
            take!(lower_backgrounds);
        }
        "font-size" => take!(font_size),
        "font-weight" => take!(font_weight),
        "font-style" => take!(font_style),
        "font-family" => take!(font_family),
        "line-height" => {
            take!(line_height);
            take!(line_height_px);
        }
        "font" => {
            for p in [
                "font-size",
                "font-weight",
                "font-style",
                "font-family",
                "line-height",
            ] {
                copy(s, p, from);
            }
        }
        "text-align" => take!(text_align),
        "text-indent" => take!(text_indent),
        "background-size" => take!(background_size),
        "background-position" => take!(background_position),
        "background-repeat" => take!(background_repeat),
        "mask" | "mask-image" | "-webkit-mask" | "-webkit-mask-image" => take!(mask),
        "white-space" => take!(white_space),
        "overflow-wrap" => take!(break_words),
        "margin" => {
            take!(margin);
            take!(margin_percent);
            take!(margin_left_auto);
            take!(margin_right_auto);
            take!(margin_top_auto);
            take!(margin_bottom_auto);
        }
        "margin-left" => {
            take!(margin.left);
            take!(margin_percent.left);
            take!(margin_left_auto);
        }
        "margin-right" => {
            take!(margin.right);
            take!(margin_percent.right);
            take!(margin_right_auto);
        }
        "margin-top" => take!(margin.top),
        "margin-bottom" => take!(margin.bottom),
        "padding" => {
            take!(padding);
            take!(padding_percent);
        }
        "padding-left" => take!(padding.left),
        "padding-right" => take!(padding.right),
        "padding-top" => take!(padding.top),
        "padding-bottom" => take!(padding.bottom),
        "border" => take!(border),
        "border-top" => take!(border.top),
        "border-right" => take!(border.right),
        "border-bottom" => take!(border.bottom),
        "border-left" => take!(border.left),
        "border-color" => {
            take!(border.top.color);
            take!(border.right.color);
            take!(border.bottom.color);
            take!(border.left.color);
        }
        "border-radius" => take!(border_radius),
        "width" => take!(width),
        "height" => take!(height),
        "min-width" => take!(min_width),
        "max-width" => take!(max_width),
        "min-height" => take!(min_height),
        "max-height" => take!(max_height),
        "inset" => {
            take!(top);
            take!(right);
            take!(bottom);
            take!(left);
        }
        "top" => take!(top),
        "right" => take!(right),
        "bottom" => take!(bottom),
        "left" => take!(left),
        "z-index" => take!(z_index),
        "overflow" | "overflow-axis" => take!(overflow),
        "opacity" => take!(opacity),
        "box-shadow" => take!(box_shadow),
        "align-items" => take!(align_items),
        "align-self" => take!(align_self),
        "justify-content" => take!(justify_content),
        "flex-direction" => take!(flex_direction),
        "flex-wrap" => take!(flex_wrap),
        "flex" => {
            take!(flex_grow);
            take!(flex_shrink);
            take!(flex_basis);
        }
        "flex-grow" => take!(flex_grow),
        "flex-shrink" => take!(flex_shrink),
        "flex-basis" => take!(flex_basis),
        "gap" => {
            take!(row_gap);
            take!(column_gap);
        }
        "order" => take!(order),
        "box-sizing" => take!(box_sizing),
        "float" => take!(float),
        "clear" => take!(clear),
        "object-fit" => take!(object_fit),
        "transform" | "translate" => take!(translate),
        "vertical-align" => take!(vertical_align),
        "cursor" => take!(cursor),
        "text-decoration" => take!(text_decoration),
        "text-transform" => take!(text_transform),
        "letter-spacing" => take!(letter_spacing),
        "word-spacing" => take!(word_spacing),
        "list-style" | "list-style-type" => take!(list_style_type),
        "visibility" => take!(visibility),
        "pointer-events" => take!(click_through),
        "content" => take!(content),
        "outline" => {
            take!(outline_width);
            take!(outline_color);
            take!(outline_style);
        }
        name => {
            match from.property_store.get(name) {
                Some(v) => s.property_store.insert(name.to_string(), v.clone()),
                None => s.property_store.remove(name),
            };
        }
    }
}

fn font_size(s: &mut ComputedStyle, v: &Value, parent: &ComputedStyle) {
    let base = parent.font_size;
    let size = match v {
        Value::Keyword(k) => match k.as_str() {
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "xxx-large" => 48.0,
            "smaller" => base * 0.83,
            "larger" => base * 1.2,
            _ => return,
        },
        v => match linear(v, base) {
            Some(l) => l.at(base),
            None => return,
        },
    };
    // Page-controlled: glyphs of this size are rasterized.
    s.font_size = size.clamp(0.0, 2000.0);
}

fn font_weight(s: &mut ComputedStyle, v: &Value, parent: &ComputedStyle) {
    match v {
        Value::Number(n) => s.font_weight = n.clamp(1.0, 1000.0) as u16,
        v => keywords!(s.font_weight, v, {
            "normal" => 400,
            "bold" => 700,
            "bolder" => if parent.font_weight < 400 { 400 } else { 700 },
            "lighter" => if parent.font_weight > 600 { 400 } else { 100 },
        }),
    }
}

fn font_family(s: &mut ComputedStyle, v: &Value) {
    let names: Vec<String> = layers(v)
        .iter()
        .map(|v| match v {
            Value::String(n) => n.to_lowercase(),
            v => v.to_css(),
        })
        .collect();
    s.font_family = names.join(",").into();
}

fn line_height(s: &mut ComputedStyle, v: &Value) {
    match v {
        Value::Number(n) => {
            s.line_height = n.max(0.0);
            s.line_height_px = None;
        }
        Value::Keyword(k) if k == "normal" => {
            s.line_height = 1.2;
            s.line_height_px = None;
        }
        v => {
            if let Some(l) = linear(v, s.font_size) {
                s.line_height_px = Some(l.at(s.font_size).max(0.0));
            }
        }
    }
}

/// `italic bold 12px/1.5 arial, sans-serif`
fn font(s: &mut ComputedStyle, v: &Value, parent: &ComputedStyle, first: bool) {
    let all = layers(v);
    let head = items(&all[0]);
    // The size is the first length or size name; the family follows it.
    let is_size = |v: &Value| match v {
        Value::Length(..) | Value::Percentage(_) | Value::Calc(_) => true,
        Value::Keyword(k) => k.contains("small") || k.contains("large") || k == "medium",
        _ => false,
    };
    let Some(at) = head.iter().position(is_size) else {
        return; // A system font (`caption`, `menu`).
    };
    if first {
        return font_size(s, &head[at], parent);
    }
    s.font_weight = 400;
    s.font_style = FontStyle::Normal;
    s.line_height = 1.2;
    s.line_height_px = None;
    for v in &head[..at] {
        if matches!(v, Value::Keyword(k) if k == "italic" || k == "oblique") {
            s.font_style = FontStyle::Italic;
        } else if !matches!(v, Value::Keyword(k) if k == "normal") {
            font_weight(s, v, parent);
        }
    }
    let mut rest = &head[at + 1..];
    if let [Value::Keyword(slash), height, more @ ..] = rest {
        if slash == "/" {
            line_height(s, height);
            rest = more;
        }
    }
    let name: Vec<String> = rest
        .iter()
        .map(|v| match v {
            Value::String(n) => n.clone(),
            v => v.to_css(),
        })
        .collect();
    let mut names = vec![name.join(" ")];
    names.extend(all[1..].iter().map(|v| v.to_css().replace('"', "")));
    s.font_family = names.join(",").to_lowercase().into();
}

fn set_margin(s: &mut ComputedStyle, side: usize, v: &Value) {
    let auto = matches!(v, Value::Keyword(k) if k == "auto");
    let l = match linear(v, s.font_size) {
        Some(l) => l,
        None if auto => Linear::px(0.0),
        None => return,
    };
    match side {
        0 => s.margin_top_auto = auto,
        1 => s.margin_right_auto = auto,
        2 => s.margin_bottom_auto = auto,
        _ => s.margin_left_auto = auto,
    }
    set_edge(&mut s.margin, &mut s.margin_percent, side, l);
}

fn set_padding(s: &mut ComputedStyle, side: usize, v: &Value) {
    if let Some(l) = linear(v, s.font_size).filter(|l| l.px >= 0.0 || l.percent > 0.0) {
        set_edge(&mut s.padding, &mut s.padding_percent, side, l);
    }
}

fn set_edge(px: &mut EdgeSizes, percent: &mut EdgeSizes, side: usize, l: Linear) {
    let pick = |e: &mut EdgeSizes, v: f32| match side {
        0 => e.top = v,
        1 => e.right = v,
        2 => e.bottom = v,
        _ => e.left = v,
    };
    pick(px, l.constant().unwrap_or(l.px));
    pick(percent, l.percent);
}

fn edge(b: &mut BorderEdges, side: usize) -> &mut BorderEdge {
    match side {
        0 => &mut b.top,
        1 => &mut b.right,
        2 => &mut b.bottom,
        _ => &mut b.left,
    }
}

fn radius(v: &Value, em: f32) -> Option<f32> {
    let l = linear(v, em)?;
    Some(if l.percent >= 50.0 {
        // Half of the box: the painter reduces it to what fits.
        1e6
    } else {
        (l.px + l.percent).clamp(0.0, 1e6)
    })
}

fn set_text_decoration(s: &mut ComputedStyle, v: &Value) {
    for v in items(v) {
        keywords!(s.text_decoration, v, {
            "none" => TextDecoration::None,
            "underline" => TextDecoration::Underline,
            "line-through" => TextDecoration::LineThrough,
            "overline" => TextDecoration::Overline,
        });
    }
}

fn alignment(v: &Value) -> Option<AlignItems> {
    // `safe center`, `first baseline`: the last word matters.
    let Some(Value::Keyword(k)) = items(v).last() else {
        return None;
    };
    Some(match k.as_str() {
        "stretch" | "normal" => AlignItems::Stretch,
        "flex-start" | "start" | "self-start" | "left" => AlignItems::FlexStart,
        "center" => AlignItems::Center,
        "flex-end" | "end" | "self-end" | "right" => AlignItems::FlexEnd,
        "baseline" => AlignItems::Baseline,
        _ => return None,
    })
}

fn list_style(s: &mut ComputedStyle, v: &Value) {
    for v in items(v) {
        keywords!(s.list_style_type, v, {
            "disc" => ListStyleType::Disc,
            "circle" => ListStyleType::Circle,
            "square" => ListStyleType::Square,
            "decimal" => ListStyleType::Decimal,
            "decimal-leading-zero" => ListStyleType::DecimalLeadingZero,
            "lower-alpha" | "lower-latin" => ListStyleType::LowerAlpha,
            "upper-alpha" | "upper-latin" => ListStyleType::UpperAlpha,
            "lower-roman" => ListStyleType::LowerRoman,
            "upper-roman" => ListStyleType::UpperRoman,
            "none" => ListStyleType::None,
        });
    }
}

fn set_flex(s: &mut ComputedStyle, v: &Value) {
    let em = s.font_size;
    let (grow, shrink, basis) = match v {
        Value::Keyword(k) if k == "none" => (0.0, 0.0, Length::Auto),
        Value::Keyword(k) if k == "auto" => (1.0, 1.0, Length::Auto),
        v => {
            let mut numbers = Vec::new();
            let mut basis = None;
            for v in items(v) {
                match v {
                    Value::Number(n) if numbers.len() < 2 => numbers.push(n.max(0.0)),
                    v => basis = size(v, em).flatten().or(basis),
                }
            }
            // Without a basis (`flex: 1`), only the factors count.
            let basis = basis.unwrap_or(Length::Px(0.0));
            let grow = numbers.first().copied().unwrap_or(1.0);
            (grow, numbers.get(1).copied().unwrap_or(1.0), basis)
        }
    };
    s.flex_grow = grow;
    s.flex_shrink = shrink;
    s.flex_basis = Some(basis);
}

fn image(v: &Value, current: Color) -> Option<BackgroundImage> {
    let Value::Function(name, args) = v else {
        return None;
    };
    let name = name.trim_start_matches("-webkit-");
    match name {
        "url" => Some(BackgroundImage::Url(args.clone())),
        "image-set" => split_commas(args).iter().find_map(|a| {
            match crate::css::parse_value(split_words(a).first()?) {
                Value::String(url) => Some(BackgroundImage::Url(url)),
                v => image(&v, current),
            }
        }),
        _ if name.ends_with("gradient") => gradient(name, args, current),
        _ => None,
    }
}

fn angle(word: &str) -> Option<f32> {
    let number = |suffix: &str, scale: f32| {
        word.strip_suffix(suffix)
            .and_then(|n| n.trim().parse::<f32>().ok())
            .map(|n| n * scale)
    };
    number("deg", 1.0)
        .or_else(|| number("grad", 0.9))
        .or_else(|| number("rad", 180.0 / std::f32::consts::PI))
        .or_else(|| number("turn", 360.0))
}

fn gradient(name: &str, args: &str, current: Color) -> Option<BackgroundImage> {
    let parse = |w: &str| {
        if w.eq_ignore_ascii_case("currentcolor") {
            Some(current)
        } else {
            parse_color(w)
        }
    };
    let mut parts = split_commas(args);
    let mut direction = 180.0; // Top to bottom.
    let head = parts.first()?.to_ascii_lowercase();
    let first_word = split_words(&head).first().map_or("", |w| *w).to_string();
    if parse(&first_word).is_none() {
        let has = |side: &str| head.contains(side);
        let corner = match (has("top"), has("bottom"), has("left"), has("right")) {
            (true, _, true, _) => 315.0,
            (true, _, _, true) => 45.0,
            (_, true, true, _) => 225.0,
            (_, true, _, true) => 135.0,
            (true, ..) => 0.0,
            (_, _, true, _) => 270.0,
            (_, _, _, true) => 90.0,
            _ => 180.0,
        };
        direction = angle(&first_word).unwrap_or(if head.starts_with("to ") {
            corner
        } else {
            corner + 180.0 // Old syntax: where it comes from.
        });
        parts.remove(0);
    }
    let mut stops: Vec<(Option<f32>, Color)> = Vec::new();
    for part in parts {
        let words = split_words(part);
        let Some(c) = words.first().and_then(|w| parse(w)) else {
            continue; // A hint between two colours.
        };
        let mut positions = words[1..].iter().filter_map(|w| {
            let percent = w.strip_suffix('%').and_then(|p| p.parse::<f32>().ok());
            percent
                .map(|p| p / 100.0)
                .or_else(|| angle(w).map(|a| a / 360.0))
                .or_else(|| (*w == "0" || *w == "0px").then_some(0.0))
        });
        stops.push((positions.next(), c));
        if let Some(end) = positions.next() {
            stops.push((Some(end), c));
        }
    }
    // Stops without a position are spread between their neighbours.
    let n = stops.len();
    if n == 0 {
        return None;
    }
    stops[0].0.get_or_insert(0.0);
    stops[n - 1].0.get_or_insert(1.0);
    let mut out: Vec<(f32, Color)> = Vec::with_capacity(n);
    for i in 0..n {
        let before = out.last().map_or(0.0, |(p, _)| *p);
        let p = stops[i].0.unwrap_or_else(|| {
            let j = (i..n).find(|j| stops[*j].0.is_some()).unwrap_or(n - 1);
            let after = stops[j].0.unwrap_or(1.0);
            before + (after - before) / (j - i + 1) as f32
        });
        out.push((p.max(before), stops[i].1));
    }
    Some(BackgroundImage::LinearGradient {
        angle: direction,
        stops: out,
        radial: name.contains("radial"),
    })
}

fn background_position(words: &[&Value], em: f32) -> Option<(Linear, Linear)> {
    let percent = |p: f32| Linear {
        percent: p,
        ..Linear::px(0.0)
    };
    let (mut x, mut y) = (None, None);
    let mut i = 0;
    while let Some(v) = words.get(i) {
        i += 1;
        let Value::Keyword(k) = v else {
            let l = linear(v, em)?;
            if x.is_none() {
                x = Some(l);
            } else {
                y = Some(l);
            }
            continue;
        };
        // `right 10px`: from that side.
        let offset = words.get(i).and_then(|v| linear(v, em));
        let many = words.len() > 2 && offset.is_some();
        let from = |end: f32| match offset.filter(|_| many) {
            Some(o) if end > 0.0 => Linear {
                px: -o.px,
                percent: 100.0 - o.percent,
                ..o
            },
            Some(o) => o,
            None => percent(end),
        };
        match k.as_str() {
            "left" => x = Some(from(0.0)),
            "right" => x = Some(from(100.0)),
            "top" => y = Some(from(0.0)),
            "bottom" => y = Some(from(100.0)),
            "center" if x.is_none() && words.len() == 2 && i == 1 => {
                // `center top`: the other word says which axis is left.
                let vertical =
                    matches!(words.get(1), Some(Value::Keyword(k)) if k == "left" || k == "right");
                if vertical {
                    y = Some(percent(50.0));
                } else {
                    x = Some(percent(50.0));
                }
            }
            "center" if x.is_none() => x = Some(percent(50.0)),
            "center" => y = Some(percent(50.0)),
            _ => return None,
        }
        i += usize::from(many);
    }
    Some((x.unwrap_or(percent(50.0)), y.unwrap_or(percent(50.0))))
}

fn background_size(words: &[&Value], em: f32) -> Option<BackgroundSize> {
    match words.first()? {
        Value::Keyword(k) if k == "cover" => return Some(BackgroundSize::Cover),
        Value::Keyword(k) if k == "contain" => return Some(BackgroundSize::Contain),
        _ => {}
    }
    let at = |i: usize| words.get(i).and_then(|v| linear(v, em));
    Some(match (at(0), at(1)) {
        (None, None) => BackgroundSize::Auto,
        (w, h) => BackgroundSize::Size(w, h),
    })
}

fn background_repeat(k: &str) -> Option<(bool, bool)> {
    Some(match k {
        "repeat" | "round" | "space" => (true, true),
        "no-repeat" => (false, false),
        "repeat-x" => (true, false),
        "repeat-y" => (false, true),
        _ => return None,
    })
}

fn background(s: &mut ComputedStyle, v: &Value) {
    copy(s, "background", &ComputedStyle::default());
    let em = s.font_size;
    let all = layers(v);
    if let Some(c) = items(&all[all.len() - 1])
        .iter()
        .find_map(|v| color(v, s.color))
    {
        s.background_color = c;
    }
    let mut found = all.iter().filter_map(|l| background_layer(l, em, s.color));
    if let Some(top) = found.next() {
        s.lower_backgrounds = found.collect();
        s.background_image = top.image;
        s.background_size = top.size;
        s.background_position = top.position;
        s.background_repeat = top.repeat;
    }
}

/// One of the comma-separated parts of `background`, if it has an image.
fn background_layer(layer: &Value, em: f32, current: Color) -> Option<Mask> {
    let mut out = plain_layer(items(layer).iter().find_map(|v| image(v, current))?);
    let mut position = Vec::new();
    let mut size = Vec::new();
    let mut after_slash = false;
    for v in items(layer) {
        match v {
            Value::Keyword(k) if k == "/" => after_slash = true,
            Value::Keyword(k) if background_repeat(k).is_some() => {
                out.repeat = background_repeat(k).unwrap_or_default();
            }
            Value::Keyword(k) if k == "fixed" || k == "scroll" => {}
            Value::Function(..) | Value::Color(_) => {}
            v if after_slash && size.len() < 2 => size.push(v),
            v if background_position(&[v], em).is_some() => position.push(v),
            _ => {}
        }
    }
    if !position.is_empty() {
        out.position = background_position(&position, em).unwrap_or(out.position);
    }
    out.size = background_size(&size, em).unwrap_or(out.size);
    Some(out)
}

fn plain_layer(image: BackgroundImage) -> Mask {
    let plain = ComputedStyle::default();
    Mask {
        image: Some(image),
        size: plain.background_size,
        position: plain.background_position,
        repeat: plain.background_repeat,
    }
}

/// Value of a list for each of the lower backgrounds; short lists repeat.
fn for_lower(s: &mut ComputedStyle, v: &Value, set: impl Fn(&mut Mask, &[Value])) {
    let all = layers(v);
    for (i, layer) in s.lower_backgrounds.iter_mut().enumerate() {
        set(layer, items(&all[(i + 1) % all.len()]));
    }
}

fn shadows(v: &Value, em: f32, current: Color) -> Vec<BoxShadow> {
    let one = |v: &Value| {
        // offset-x, offset-y, blur, spread
        let mut sizes = [0.0; 4];
        let mut count = 0;
        let mut shadow_color = current;
        let mut inset = false;
        for v in items(v) {
            if let Some(c) = color(v, current) {
                shadow_color = c;
            } else if let (Some(n), Some(size)) = (px(v, em), sizes.get_mut(count)) {
                *size = n;
                count += 1;
            } else {
                inset |= matches!(v, Value::Keyword(k) if k == "inset");
            }
        }
        let [offset_x, offset_y, blur, spread] = sizes;
        (count >= 2 && shadow_color.a > 0).then_some(BoxShadow {
            offset_x,
            offset_y,
            blur,
            spread,
            color: shadow_color,
            inset,
        })
    };
    // Painted back to front: the first one is on top.
    layers(v).iter().rev().filter_map(one).collect()
}

/// Only what moves a box; it is not rotated nor resized.
fn transform(s: &mut ComputedStyle, v: &Value) {
    let em = s.font_size;
    let (mut x, mut y) = (Linear::px(0.0), Linear::px(0.0));
    let mut moved = false;
    for v in items(v) {
        let Value::Function(name, args) = v else {
            continue;
        };
        let args: Vec<Value> = split_commas(args)
            .into_iter()
            .map(crate::css::parse_value)
            .collect();
        let at = |i: usize| args.get(i).and_then(|v| linear(v, em));
        let number = |i: usize| match args.get(i) {
            Some(Value::Number(n)) => Some(*n),
            _ => None,
        };
        let (dx, dy) = match name.as_str() {
            "translate" | "translate3d" => (at(0), at(1)),
            "translatex" => (at(0), None),
            "translatey" => (None, at(0)),
            "matrix" => (number(4).map(Linear::px), number(5).map(Linear::px)),
            // Shrunk to nothing: how many menus are hidden.
            "scale" | "scale3d" | "scalex" | "scaley" if args.contains(&Value::Number(0.0)) => {
                s.visibility = Visibility::Hidden;
                continue;
            }
            _ => continue,
        };
        moved = true;
        let sum = |a: Linear, b: Option<Linear>| {
            b.map_or(a, |b| Linear {
                px: a.px + b.px,
                percent: a.percent + b.percent,
                ..Linear::px(0.0)
            })
        };
        (x, y) = (sum(x, dx), sum(y, dy));
    }
    s.translate = moved.then_some((x, y));
}

fn content(s: &mut ComputedStyle, v: &Value) {
    let mut text = String::new();
    for v in items(v) {
        match v {
            Value::String(t) => text.push_str(t),
            Value::Keyword(k) if k == "none" || k == "normal" => {
                s.content = None;
                return;
            }
            Value::Keyword(k) if k == "/" => break, // Alternative text.
            Value::Keyword(k) if k == "open-quote" || k == "close-quote" => text.push('"'),
            _ => {}
        }
    }
    s.content = Some(text);
}

fn overflow(k: &str) -> Option<Overflow> {
    Some(match k {
        "visible" => Overflow::Visible,
        "hidden" | "clip" => Overflow::Hidden,
        "auto" | "overlay" => Overflow::Auto,
        "scroll" => Overflow::Scroll,
        _ => return None,
    })
}

fn normal(s: &mut ComputedStyle, name: &str, v: &Value, parent: &ComputedStyle, first: bool) {
    let em = s.font_size;
    match name {
        "font-size" if first => return font_size(s, v, parent),
        "color" if first => {
            s.color = color(v, parent.color).unwrap_or(s.color);
            return;
        }
        "font" => return font(s, v, parent, first),
        _ if first => return,
        _ => {}
    }
    match name {
        "font-size" | "color" => {}
        "display" => {
            let words = items(v);
            let item = |v: &Value| matches!(v, Value::Keyword(k) if k == "list-item");
            s.plain_item = !words.iter().any(item);
            keywords!(s.display, words.last().unwrap_or(v), {
                "block" | "flow-root" | "list-item" | "-webkit-box" => Display::Block,
                "inline" => Display::Inline,
                "inline-block" => Display::InlineBlock,
                "flex" => Display::Flex,
                "inline-flex" => Display::InlineFlex,
                "grid" => Display::Grid,
                "inline-grid" => Display::InlineGrid,
                "table" | "inline-table" => Display::Table,
                "table-row" => Display::TableRow,
                "table-cell" => Display::TableCell,
                "table-header-group" => Display::TableHeaderGroup,
                "table-footer-group" => Display::TableFooterGroup,
                "table-row-group" => Display::TableRowGroup,
                "table-column-group" => Display::TableColumnGroup,
                "table-column" => Display::TableColumn,
                "table-caption" => Display::TableCaption,
                "contents" => Display::Contents,
                "none" => Display::None,
            })
        }
        "background" => background(s, v),
        "background-clip" | "-webkit-background-clip" => {
            s.clip_to_text = matches!(v, Value::Keyword(k) if k == "text");
        }
        "-webkit-text-fill-color" => s.text_fill = color(v, s.color),
        "background-color" => s.background_color = color(v, s.color).unwrap_or(s.background_color),
        "background-image" => {
            let mut found = layers(v).iter().filter_map(|v| image(v, s.color));
            s.background_image = found.next();
            s.lower_backgrounds = found.map(plain_layer).collect();
        }
        "background-size" => {
            let words: Vec<&Value> = items(&layers(v)[0]).iter().collect();
            s.background_size = background_size(&words, em).unwrap_or_default();
            for_lower(s, v, |l, words| {
                let words: Vec<&Value> = words.iter().collect();
                l.size = background_size(&words, em).unwrap_or_default();
            });
        }
        "background-position" => {
            let words: Vec<&Value> = items(&layers(v)[0]).iter().collect();
            s.background_position =
                background_position(&words, em).unwrap_or(s.background_position);
            for_lower(s, v, |l, words| {
                let words: Vec<&Value> = words.iter().collect();
                l.position = background_position(&words, em).unwrap_or(l.position);
            });
        }
        "background-repeat" => {
            let axis = |v: &Value| match v {
                Value::Keyword(k) => background_repeat(k),
                _ => None,
            };
            let both = |words: &[Value]| {
                let x = words.first().and_then(axis)?;
                Some((x.0, words.get(1).and_then(axis).unwrap_or(x).1))
            };
            let first = both(items(&layers(v)[0]));
            s.background_repeat = first.unwrap_or(s.background_repeat);
            for_lower(s, v, |l, words| l.repeat = both(words).unwrap_or(l.repeat));
        }
        "font-weight" => font_weight(s, v, parent),
        "font-style" => keywords!(s.font_style, items(v).first().unwrap_or(v), {
            "italic" | "oblique" => FontStyle::Italic,
            "normal" => FontStyle::Normal,
        }),
        "font-family" => font_family(s, v),
        "line-height" => line_height(s, v),
        "text-align" => keywords!(s.text_align, v, {
            "left" | "start" => TextAlign::Left,
            "right" | "end" => TextAlign::Right,
            "center" | "-webkit-center" => TextAlign::Center,
            "justify" => TextAlign::Justify,
        }),
        "white-space" | "text-wrap" => keywords!(s.white_space, v, {
            "normal" | "wrap" => WhiteSpace::Normal,
            "pre" => WhiteSpace::Pre,
            "pre-wrap" | "pre-line" | "break-spaces" => WhiteSpace::PreWrap,
            "nowrap" => WhiteSpace::Nowrap,
        }),
        "overflow-wrap" => keywords!(s.break_words, v, {
            "break-word" | "anywhere" | "break-all" => true,
            "normal" | "keep-all" => false,
        }),
        "margin" => {
            if let Some(all) = sides(v) {
                (0..4).for_each(|i| set_margin(s, i, all[i]));
            }
        }
        "margin-top" => set_margin(s, 0, v),
        "margin-right" => set_margin(s, 1, v),
        "margin-bottom" => set_margin(s, 2, v),
        "margin-left" => set_margin(s, 3, v),
        "margin-inline" | "margin-block" => {
            let (a, b) = pair(v);
            let at = if name == "margin-inline" {
                (3, 1)
            } else {
                (0, 2)
            };
            set_margin(s, at.0, a);
            set_margin(s, at.1, b);
        }
        "padding" => {
            if let Some(all) = sides(v) {
                (0..4).for_each(|i| set_padding(s, i, all[i]));
            }
        }
        "padding-top" => set_padding(s, 0, v),
        "padding-right" => set_padding(s, 1, v),
        "padding-bottom" => set_padding(s, 2, v),
        "padding-left" => set_padding(s, 3, v),
        "padding-inline" | "padding-block" => {
            let (a, b) = pair(v);
            let at = if name == "padding-inline" {
                (3, 1)
            } else {
                (0, 2)
            };
            set_padding(s, at.0, a);
            set_padding(s, at.1, b);
        }
        "border" => {
            let e = border_edge(v, em);
            s.border = BorderEdges {
                left: e,
                right: e,
                top: e,
                bottom: e,
            };
        }
        "border-top" => s.border.top = border_edge(v, em),
        "border-right" => s.border.right = border_edge(v, em),
        "border-bottom" => s.border.bottom = border_edge(v, em),
        "border-left" => s.border.left = border_edge(v, em),
        "border-inline" => {
            s.border.left = border_edge(v, em);
            s.border.right = s.border.left;
        }
        "border-block" => {
            s.border.top = border_edge(v, em);
            s.border.bottom = s.border.top;
        }
        "border-radius" => {
            // The vertical radii after a slash are ignored.
            let slash = |v: &Value| matches!(v, Value::Keyword(k) if k == "/");
            let list = items(v).split(slash).next().unwrap_or_default();
            let r: Option<Vec<f32>> = list.iter().map(|v| radius(v, em)).collect();
            if let Some([a, rest @ ..]) = r.as_deref() {
                let b = rest.first().unwrap_or(a);
                s.border_radius = BorderRadius {
                    top_left: *a,
                    top_right: *b,
                    bottom_right: *rest.get(1).unwrap_or(a),
                    bottom_left: *rest.get(2).unwrap_or(b),
                };
            }
        }
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-left-radius"
        | "border-bottom-right-radius" => {
            if let Some(r) = items(v).first().and_then(|v| radius(v, em)) {
                let all = &mut s.border_radius;
                *match name {
                    "border-top-left-radius" => &mut all.top_left,
                    "border-top-right-radius" => &mut all.top_right,
                    "border-bottom-left-radius" => &mut all.bottom_left,
                    _ => &mut all.bottom_right,
                } = r;
            }
        }
        _ if name.starts_with("border-")
            && (name.ends_with("-width")
                || name.ends_with("-style")
                || name.ends_with("-color")) =>
        {
            border_part(s, name, v);
        }
        "width" => s.width = size(v, em).unwrap_or(s.width),
        "height" => s.height = size(v, em).unwrap_or(s.height),
        "min-width" => s.min_width = size(v, em).unwrap_or(s.min_width),
        "max-width" => s.max_width = size(v, em).unwrap_or(s.max_width),
        "min-height" => s.min_height = size(v, em).unwrap_or(s.min_height),
        "max-height" => s.max_height = size(v, em).unwrap_or(s.max_height),
        "aspect-ratio" => {
            let numbers: Vec<f32> = items(v)
                .iter()
                .filter_map(|v| match v {
                    Value::Number(n) if *n > 0.0 => Some(*n),
                    _ => None,
                })
                .collect();
            s.aspect_ratio = numbers.first().map(|w| w / numbers.get(1).unwrap_or(&1.0));
        }
        "position" => keywords!(s.position, v, {
            "static" => Position::Static,
            "relative" => Position::Relative,
            "absolute" => Position::Absolute,
            "fixed" => Position::Fixed,
            "sticky" | "-webkit-sticky" => Position::Sticky,
        }),
        "top" => s.top = size(v, em).unwrap_or(s.top),
        "right" => s.right = size(v, em).unwrap_or(s.right),
        "bottom" => s.bottom = size(v, em).unwrap_or(s.bottom),
        "left" => s.left = size(v, em).unwrap_or(s.left),
        "inset" => {
            if let Some([t, r, b, l]) = sides(v) {
                s.top = size(t, em).unwrap_or(s.top);
                s.right = size(r, em).unwrap_or(s.right);
                s.bottom = size(b, em).unwrap_or(s.bottom);
                s.left = size(l, em).unwrap_or(s.left);
            }
        }
        "inset-inline" => {
            let (a, b) = pair(v);
            s.left = size(a, em).unwrap_or(s.left);
            s.right = size(b, em).unwrap_or(s.right);
        }
        "inset-block" => {
            let (a, b) = pair(v);
            s.top = size(a, em).unwrap_or(s.top);
            s.bottom = size(b, em).unwrap_or(s.bottom);
        }
        "z-index" => match v {
            Value::Number(n) => s.z_index = Some(*n as i32),
            v => keywords!(s.z_index, v, { "auto" => None }),
        },
        // One value for both axes: the last, or the most restrictive.
        "overflow" | "overflow-axis" => {
            let all = items(v).iter().filter_map(|v| match v {
                Value::Keyword(k) => overflow(k),
                _ => None,
            });
            for (i, o) in all.enumerate() {
                let keep = (i > 0 || name == "overflow-axis") && o == Overflow::Visible;
                if !keep {
                    s.overflow = o;
                }
            }
        }
        "opacity" => {
            s.opacity = match v {
                Value::Number(n) => *n,
                Value::Percentage(p) => p / 100.0,
                _ => s.opacity,
            }
            .clamp(0.0, 1.0);
        }
        "box-shadow" => s.box_shadow = shadows(v, em, s.color),
        "flex-direction" => keywords!(s.flex_direction, v, {
            "row" => FlexDirection::Row,
            "row-reverse" => FlexDirection::RowReverse,
            "column" => FlexDirection::Column,
            "column-reverse" => FlexDirection::ColumnReverse,
        }),
        "flex-wrap" => keywords!(s.flex_wrap, v, {
            "nowrap" => FlexWrap::Nowrap,
            "wrap" => FlexWrap::Wrap,
            "wrap-reverse" => FlexWrap::WrapReverse,
        }),
        "flex-flow" => {
            for v in items(v) {
                normal(s, "flex-direction", v, parent, false);
                normal(s, "flex-wrap", v, parent, false);
            }
        }
        "justify-content" => keywords!(s.justify_content, items(v).last().unwrap_or(v), {
            "flex-start" | "start" | "left" | "normal" | "stretch" => JustifyContent::FlexStart,
            "flex-end" | "end" | "right" => JustifyContent::FlexEnd,
            "center" => JustifyContent::Center,
            "space-between" => JustifyContent::SpaceBetween,
            "space-around" => JustifyContent::SpaceAround,
            "space-evenly" => JustifyContent::SpaceEvenly,
        }),
        "align-items" => s.align_items = alignment(v).unwrap_or(s.align_items),
        "align-self" => s.align_self = alignment(v),
        "place-items" | "place-content" | "place-self" => {
            let (a, b) = pair(v);
            let (align, justify) = match name {
                "place-items" => ("align-items", "justify-items"),
                "place-content" => ("align-content", "justify-content"),
                _ => ("align-self", "justify-self"),
            };
            normal(s, align, a, parent, false);
            normal(s, justify, b, parent, false);
        }
        "gap" => {
            let (row, column) = pair(v);
            normal(s, "row-gap", row, parent, false);
            normal(s, "column-gap", column, parent, false);
        }
        "row-gap" => s.row_gap = linear(v, em).map_or(0.0, |l| l.px.max(0.0)),
        "column-gap" => s.column_gap = linear(v, em).map_or(0.0, |l| l.px.max(0.0)),
        "order" => {
            if let Value::Number(n) = v {
                s.order = *n as i32;
            }
        }
        "flex-grow" => {
            if let Value::Number(n) = v {
                s.flex_grow = n.max(0.0);
            }
        }
        "flex-shrink" => {
            if let Value::Number(n) = v {
                s.flex_shrink = n.max(0.0);
            }
        }
        "flex-basis" => s.flex_basis = size(v, em).unwrap_or(s.flex_basis),
        "flex" => set_flex(s, v),
        "box-sizing" => keywords!(s.box_sizing, v, {
            "border-box" => BoxSizing::BorderBox,
            "content-box" => BoxSizing::ContentBox,
        }),
        "float" => keywords!(s.float, v, {
            "left" | "inline-start" => Float::Left,
            "right" | "inline-end" => Float::Right,
            "none" => Float::None,
        }),
        "clear" => keywords!(s.clear, v, {
            "left" | "inline-start" => Clear::Left,
            "right" | "inline-end" => Clear::Right,
            "both" => Clear::Both,
            "none" => Clear::None,
        }),
        "object-fit" => keywords!(s.object_fit, v, {
            "fill" => ObjectFit::Fill,
            "contain" => ObjectFit::Contain,
            "cover" => ObjectFit::Cover,
            "none" => ObjectFit::None,
            "scale-down" => ObjectFit::ScaleDown,
        }),
        "transform" => transform(s, v),
        "translate" => {
            let mut all = items(v).iter().map(|v| linear(v, em));
            let zero = Linear::px(0.0);
            s.translate = all
                .next()
                .flatten()
                .map(|x| (x, all.next().flatten().unwrap_or(zero)));
        }
        "vertical-align" => keywords!(s.vertical_align, v, {
            "baseline" => VerticalAlign::Baseline,
            "top" => VerticalAlign::Top,
            "middle" => VerticalAlign::Middle,
            "bottom" => VerticalAlign::Bottom,
            "sub" => VerticalAlign::Sub,
            "super" => VerticalAlign::Super,
            "text-top" => VerticalAlign::TextTop,
            "text-bottom" => VerticalAlign::TextBottom,
        }),
        "cursor" => keywords!(s.cursor, layers(v).last().unwrap_or(v), {
            "auto" => CursorType::Auto,
            "default" => CursorType::Default,
            "pointer" => CursorType::Pointer,
            "text" => CursorType::Text,
            "wait" | "progress" => CursorType::Wait,
            "crosshair" => CursorType::Crosshair,
            "not-allowed" => CursorType::NotAllowed,
            "help" => CursorType::Help,
            "move" => CursorType::Move,
            "grab" | "grabbing" => CursorType::Grab,
        }),
        "text-decoration" => set_text_decoration(s, v),
        "text-transform" => keywords!(s.text_transform, v, {
            "none" => TextTransform::None,
            "uppercase" => TextTransform::Uppercase,
            "lowercase" => TextTransform::Lowercase,
            "capitalize" => TextTransform::Capitalize,
        }),
        "letter-spacing" => s.letter_spacing = px(v, em).unwrap_or(0.0),
        "word-spacing" => s.word_spacing = px(v, em).unwrap_or(0.0),
        "list-style" | "list-style-type" => list_style(s, v),
        "table-layout" => keywords!(s.table_layout, v, {
            "auto" => TableLayout::Auto,
            "fixed" => TableLayout::Fixed,
        }),
        "border-collapse" => keywords!(s.border_collapse, v, {
            "collapse" => BorderCollapse::Collapse,
            "separate" => BorderCollapse::Separate,
        }),
        "visibility" => keywords!(s.visibility, v, {
            "visible" => Visibility::Visible,
            "hidden" => Visibility::Hidden,
            "collapse" => Visibility::Collapse,
        }),
        "pointer-events" => keywords!(s.click_through, v, {
            "none" => true,
            "auto" | "all" | "initial" => false,
        }),
        "clip" | "clip-path" => {
            // Text only for screen readers.
            let hidden = v.to_css().replace([' ', ','], "");
            if matches!(
                hidden.as_str(),
                "rect(0000)" | "rect(0px0px0px0px)" | "rect(1px1px1px1px)"
            ) || hidden.starts_with("inset(50%")
                || hidden.starts_with("inset(100%")
            {
                s.visibility = Visibility::Hidden;
            }
        }
        "content" => content(s, v),
        "outline" => {
            let e = border_edge(v, em);
            s.outline_width = e.width;
            s.outline_color = e.color;
            s.outline_style = e.style;
        }
        "outline-width" => s.outline_width = border_width(v, em).unwrap_or(s.outline_width),
        "outline-color" => {
            s.outline_color = color(v, BorderEdge::CURRENT).unwrap_or(s.outline_color);
        }
        "outline-style" => {
            if let Value::Keyword(k) = v {
                s.outline_style = border_style(k).unwrap_or(s.outline_style);
            }
        }
        "text-indent" => {
            let words = items(v);
            if let Some(l) = linear(words.first().unwrap_or(v), em) {
                s.text_indent = l;
            }
        }
        // `rows / columns`; each row may be the names of its areas in quotes,
        // and then its height.
        "grid-template" | "grid" => {
            let text = in_pixels(v, em).to_css();
            let (rows, columns) = text.split_once(" / ").unwrap_or((&text, ""));
            let (mut areas, mut heights) = (String::new(), String::new());
            if rows.contains(['"', '\'']) {
                for (i, part) in rows.split(['"', '\'']).enumerate() {
                    if i % 2 == 1 {
                        areas.push_str(&format!("\"{part}\" "));
                    } else if i > 0 {
                        let height = part.split(']').next_back().unwrap_or("");
                        let height = height.split('[').next().unwrap_or("").trim();
                        heights.push_str(if height.is_empty() { "auto" } else { height });
                        heights.push(' ');
                    }
                }
            } else if !rows.starts_with("none") {
                heights.push_str(rows);
            }
            store(s, "grid-template-rows", heights);
            store(s, "grid-template-areas", areas);
            store(s, "grid-template-columns", columns.into());
        }
        _ => {
            let mask = name.strip_prefix("-webkit-").unwrap_or(name);
            if let Some(part) = mask.strip_prefix("mask") {
                // It has the same parts as a background: read it as one.
                let mut as_background = ComputedStyle {
                    font_size: em,
                    ..ComputedStyle::default()
                };
                if let Some(m) = s.mask.take() {
                    as_background.background_image = m.image;
                    as_background.background_size = m.size;
                    as_background.background_position = m.position;
                    as_background.background_repeat = m.repeat;
                }
                normal(
                    &mut as_background,
                    &format!("background{part}"),
                    v,
                    parent,
                    false,
                );
                s.mask = Some(Box::new(Mask {
                    image: as_background.background_image,
                    size: as_background.background_size,
                    position: as_background.background_position,
                    repeat: as_background.background_repeat,
                }));
                return;
            }
            if keeps_text(name) {
                // Lengths in pixels: nobody after this knows the font size.
                let text = in_pixels(v, em).to_css();
                store(s, name, text);
            }
        }
    }
}

fn store(s: &mut ComputedStyle, name: &str, text: String) {
    s.property_store.insert(name.to_string(), text);
}

/// Properties read as text later on.
fn keeps_text(name: &str) -> bool {
    name.starts_with("grid-")
        || name.starts_with("animation")
        || matches!(
            name,
            "justify-items"
                | "justify-self"
                | "border-spacing"
                | "fill"
                | "stroke"
                | "stroke-width"
                | "fill-opacity"
                | "stroke-opacity"
                | "text-overflow"
                | "-webkit-line-clamp"
                | "line-clamp"
                | "columns"
                | "column-count"
        )
}

fn in_pixels(v: &Value, em: f32) -> Value {
    match v {
        Value::Length(n, unit) => Value::Length(resolve_px(*n, *unit, em), crate::css::Unit::Px),
        Value::List(l) => Value::List(l.iter().map(|v| in_pixels(v, em)).collect()),
        Value::Function(name, args) if name == "minmax" || name == "repeat" => {
            let args: Vec<String> = split_commas(args)
                .into_iter()
                .map(|a| in_pixels(&crate::css::parse_value(a), em).to_css())
                .collect();
            Value::Function(name.clone(), args.join(","))
        }
        v => v.clone(),
    }
}

fn pair(v: &Value) -> (&Value, &Value) {
    match items(v) {
        [a, b, ..] => (a, b),
        [a] => (a, a),
        [] => (v, v),
    }
}

/// `border-width`, `border-top-color`, `border-inline-style`...
fn border_part(s: &mut ComputedStyle, name: &str, v: &Value) {
    let em = s.font_size;
    let part = &name[name.rfind('-').map_or(0, |i| i + 1)..];
    let which = &name["border-".len()..name.len() - part.len()];
    let (a, b) = pair(v);
    let targets: Vec<(usize, &Value)> = match which.trim_end_matches('-') {
        "" => match sides(v) {
            Some(all) => all.into_iter().enumerate().collect(),
            None => return,
        },
        "top" | "block-start" => vec![(0, v)],
        "right" | "inline-end" => vec![(1, v)],
        "bottom" | "block-end" => vec![(2, v)],
        "left" | "inline-start" => vec![(3, v)],
        "inline" => vec![(3, a), (1, b)],
        "block" => vec![(0, a), (2, b)],
        _ => return,
    };
    for (side, v) in targets {
        let e = edge(&mut s.border, side);
        match (part, v) {
            ("width", v) => e.width = border_width(v, em).unwrap_or(e.width),
            ("color", v) => e.color = color(v, BorderEdge::CURRENT).unwrap_or(e.color),
            (_, Value::Keyword(k)) => e.style = border_style(k).unwrap_or(e.style),
            _ => {}
        }
    }
}
