//! CSS Grid: template columns/rows (`fr`, `px`, `%`, `auto`, `repeat()`,
//! `minmax()`), gaps, explicit placement and spans, automatic placement.
//!
//! Started from Falco (MIT, github.com/poxk/Falco), file: src/layout/grid.rs.

use crate::float::Floats;
use crate::{css_width, layout_box, outer_widths, LayoutBox, Rect, Sizing};
use css_style::css::Value;
use css_style::style::{AlignItems, ComputedStyle, Length, Overflow};
use std::collections::{HashMap, HashSet};

/// One end of the size of a track.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Size {
    /// Share of the space that is left; only as the largest size.
    Fr(f32),
    Px(f32),
    Percent(f32),
    Auto,
    MinContent,
    MaxContent,
    /// The content, but not more than this.
    Fit(f32),
}

/// `minmax(min, max)`; one size is both.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Track {
    min: Size,
    max: Size,
}

impl Track {
    const AUTO: Track = Track {
        min: Size::Auto,
        max: Size::Auto,
    };

    fn fr(&self) -> f32 {
        match self.max {
            Size::Fr(f) => f,
            _ => 0.0,
        }
    }

    /// Smallest and largest size, for content that needs `least` and has use
    /// for `most`. A flexible track has no largest size: it is the smallest.
    fn range(&self, least: f32, most: f32, whole: f32) -> (f32, f32) {
        let limit = match self.max {
            Size::Px(v) => Some(v),
            Size::Percent(p) => Some(whole * p / 100.0),
            _ => None,
        };
        let min = match self.min {
            Size::Px(v) => v,
            Size::Percent(p) => whole * p / 100.0,
            Size::MaxContent => most,
            Size::MinContent => least,
            _ => least.min(limit.unwrap_or(f32::MAX)),
        };
        let max = match self.max {
            Size::Fr(_) => min,
            Size::MinContent => least,
            Size::Fit(v) => most.min(v),
            Size::Auto | Size::MaxContent => most,
            Size::Px(_) | Size::Percent(_) => limit.unwrap_or(0.0),
        };
        (min, max.max(min))
    }

    /// Its content has a say in the smallest size.
    fn is_intrinsic(&self) -> bool {
        !matches!(self.min, Size::Px(_) | Size::Percent(_))
    }
}

/// Numbers of the lines with a name.
type Lines = HashMap<String, Vec<usize>>;

/// Highest row a grid line may address, and most columns: page-controlled.
const MAX_ROWS: usize = 10_000;
const MAX_COLUMNS: usize = 1000;
/// Rows an item may span.
const MAX_ROW_SPAN: usize = 100;

/// Split on white space outside parentheses.
fn split(value: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0i32;
    value
        .split(move |c: char| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            c.is_whitespace() && depth <= 0
        })
        .filter(|s| !s.is_empty())
}

fn call<'a>(part: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let args = part
        .strip_prefix(name)?
        .strip_prefix('(')?
        .strip_suffix(')')?;
    let mut depth = 0i32;
    // The comma that is not inside another function.
    let at = args.find(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    })?;
    Some((args[..at].trim(), args[at + 1..].trim()))
}

/// `whole`: size of the container, for percentages.
fn size(part: &str, whole: f32) -> Option<Size> {
    let number = |suffix: &str| {
        part.strip_suffix(suffix)
            .and_then(|n| n.trim().parse::<f32>().ok())
            .filter(|n| n.is_finite() && *n >= 0.0)
    };
    match part {
        "auto" => return Some(Size::Auto),
        "min-content" => return Some(Size::MinContent),
        "max-content" => return Some(Size::MaxContent),
        _ => {}
    }
    number("fr")
        .map(Size::Fr)
        .or_else(|| number("px").map(Size::Px))
        .or_else(|| number("%").map(Size::Percent))
        .or_else(|| number("rem").map(|n| Size::Px(n * css_style::root_font_size())))
        .or_else(|| number("em").map(|n| Size::Px(n * 16.0)))
        .or_else(|| number("").map(Size::Px))
        .or_else(|| {
            if let Some(arg) = part.strip_prefix("fit-content(") {
                return match size(arg.strip_suffix(')')?.trim(), whole)? {
                    Size::Px(v) => Some(Size::Fit(v)),
                    Size::Percent(p) => Some(Size::Fit(whole * p / 100.0)),
                    _ => None,
                };
            }
            // `min()`, `calc()`...
            match css_style::css::parse_value(part) {
                Value::Calc(c) => Some(Size::Px(c.resolve(16.0).at(whole).max(0.0))),
                _ => None,
            }
        })
}

fn track(part: &str, whole: f32) -> Track {
    if let Some((min, max)) = call(part, "minmax") {
        let min = size(min, whole).unwrap_or(Size::Auto);
        let min = if matches!(min, Size::Fr(_)) {
            Size::Auto
        } else {
            min
        };
        let max = size(max, whole).unwrap_or(min);
        return Track { min, max };
    }
    match size(part, whole) {
        Some(max @ (Size::Fr(_) | Size::Fit(_))) => Track {
            min: Size::Auto,
            max,
        },
        Some(s) => Track { min: s, max: s },
        None => Track::AUTO,
    }
}

/// Tracks of a `grid-template-*` value, in a container of this size, and the
/// names of its lines. `items`: how many there are to place.
fn parse_tracks(value: &str, whole: f32, gap: f32, items: usize) -> (Vec<Track>, Lines) {
    let (mut out, mut lines) = (Vec::new(), Lines::new());
    if value.trim() == "none" {
        return (out, lines);
    }
    for part in parts(value) {
        if let Some((count, list)) = call(part, "repeat") {
            let list: Vec<&str> = parts(list);
            let tracks = list.iter().filter(|p| !p.starts_with('['));
            let count = count.parse::<usize>().unwrap_or_else(|_| {
                // auto-fill, auto-fit: as many as fit at their smallest.
                let mut each = 0.0;
                let mut columns = 0;
                for t in tracks.clone().map(|p| track(p, whole)) {
                    let fixed = |s| match s {
                        Size::Px(v) => Some(v),
                        Size::Percent(p) => Some(whole * p / 100.0),
                        _ => None,
                    };
                    each += fixed(t.min).or_else(|| fixed(t.max)).unwrap_or(0.0) + gap;
                    columns += 1;
                }
                let fit = (((whole + gap) / each.max(1.0)) as usize).max(1);
                // Columns that stay empty take no space.
                if count == "auto-fit" && columns == 1 {
                    fit.min(items.max(1))
                } else {
                    fit
                }
            });
            for _ in 0..count.min(MAX_COLUMNS) {
                if out.len() >= MAX_COLUMNS {
                    break;
                }
                for part in &list {
                    add_track(part, whole, &mut out, &mut lines);
                }
            }
        } else {
            add_track(part, whole, &mut out, &mut lines);
        }
    }
    out.truncate(MAX_COLUMNS);
    (out, lines)
}

/// Words outside parentheses; names in brackets stay in one piece.
fn parts(value: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut rest = value.trim();
    while !rest.is_empty() {
        let end = if rest.starts_with('[') {
            rest.find(']').map_or(rest.len(), |i| i + 1)
        } else {
            let end = split(rest).next().map_or(rest.len(), str::len);
            let special = rest[..end].find(['[', '(']);
            special
                .filter(|i| rest[*i..].starts_with('['))
                .unwrap_or(end)
        };
        out.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    out
}

fn add_track(part: &str, whole: f32, out: &mut Vec<Track>, lines: &mut Lines) {
    match part.strip_prefix('[') {
        Some(names) => {
            for name in names.trim_end_matches(']').split_whitespace() {
                lines.entry(name.to_string()).or_default().push(out.len());
            }
        }
        None => out.push(track(part, whole)),
    }
}

/// `(start, span)` of a `grid-column`/`grid-row` value; `count` is the number
/// of explicit tracks, for negative lines.
fn parse_placement(value: &str, count: usize, names: &Lines) -> (Option<usize>, usize) {
    enum Line {
        At(usize),
        Span(usize),
        Auto,
    }
    let line = |s: &str, side: &str| {
        let s = s.trim();
        let named = names.get(&format!("{s}-{side}")).or_else(|| names.get(s));
        if let Some(at) = named {
            let at = if side == "end" { at.last() } else { at.first() };
            return at.map_or(Line::Auto, |n| Line::At(*n));
        }
        if let Some(n) = s.strip_prefix("span") {
            return Line::Span(n.trim().parse().unwrap_or(1).clamp(1, MAX_COLUMNS));
        }
        // Numbers too large for i64 saturate through f64.
        match s.parse::<f64>() {
            Ok(n) if n >= 1.0 => Line::At((n as usize - 1).min(MAX_ROWS)),
            Ok(n) if n <= -1.0 => Line::At((count + 1).saturating_sub(-n as usize)),
            _ => Line::Auto,
        }
    };
    let mut parts = value.split('/');
    let first = parts.next().unwrap_or("");
    let start = line(first, "start");
    let end = match parts.next() {
        Some(end) => line(end, "end"),
        // The name of an area is both of its sides.
        None if first.trim().starts_with(|c: char| c.is_alphabetic()) => line(first, "end"),
        None => Line::Auto,
    };
    let end = match (&start, end) {
        // `span 2` alone is not at any line.
        (Line::Span(_), Line::Span(_)) => Line::Auto,
        (_, end) => end,
    };
    match (start, end) {
        (Line::At(a), Line::At(b)) if b > a => (Some(a), b - a),
        (Line::At(a), Line::At(b)) if a > b => (Some(b), a - b),
        (Line::At(a), Line::Span(n)) => (Some(a), n),
        (Line::At(a), _) => (Some(a), 1),
        (Line::Span(n), Line::At(b)) => (Some(b.saturating_sub(n)), n),
        (Line::Auto, Line::At(b)) => (Some(b.saturating_sub(1)), 1),
        (Line::Span(n), _) | (_, Line::Span(n)) => (None, n),
        _ => (None, 1),
    }
}

/// Named areas: first row and column, and spans.
type Areas = HashMap<String, (usize, usize, usize, usize)>;

/// `"a a b" "c c b"`
fn parse_areas(value: &str) -> Areas {
    let mut areas = Areas::new();
    let rows = value.split(['"', '\'']).skip(1).step_by(2);
    for (r, row) in rows.enumerate().take(MAX_ROWS) {
        for (c, name) in row.split_whitespace().enumerate().take(MAX_COLUMNS) {
            if name.starts_with('.') {
                continue;
            }
            let a = areas.entry(name.to_string()).or_insert((r, c, 1, 1));
            a.2 = a.2.max(r + 1 - a.0);
            a.3 = a.3.max((c + 1).saturating_sub(a.1));
        }
    }
    areas
}

struct Item {
    index: usize,
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
}

fn place(children: &[LayoutBox], t: &Template) -> Vec<Item> {
    let cols = t.columns.len();
    let mut taken: HashSet<(usize, usize)> = HashSet::new();
    let mut out = Vec::new();
    let mut cursor = (0, 0);
    let mut order: Vec<usize> = (0..children.len()).collect();
    order.sort_by_key(|i| children[*i].style.order);
    for index in order {
        let c = &children[index];
        if c.is_absolute() {
            continue;
        }
        let text = |name: &str| c.style.property_store.get(name).map(String::as_str);
        let area = text("grid-area").unwrap_or("");
        let get = |name: &str, n, first: usize, names: &Lines| {
            let (start, end) = (text(&format!("{name}-start")), text(&format!("{name}-end")));
            if let Some(v) = text(name) {
                return parse_placement(v, n, names);
            }
            if start.is_some() || end.is_some() {
                let both = format!("{}/{}", start.unwrap_or("auto"), end.unwrap_or("auto"));
                return parse_placement(&both, n, names);
            }
            // `row / column / row-end / column-end`
            let mut lines = area.split('/').skip(first).step_by(2);
            match (lines.next(), lines.next()) {
                (Some(a), Some(b)) => parse_placement(&format!("{a}/{b}"), n, names),
                (Some(a), None) => parse_placement(a, n, names),
                _ => (None, 1),
            }
        };
        let ((row, row_span), (col, col_span)) = match t.areas.get(area.trim()) {
            Some((r, c, rows, cols)) => ((Some(*r), *rows), (Some(*c), *cols)),
            None => (
                get("grid-row", t.rows.len(), 0, &t.row_lines),
                get("grid-column", cols, 1, &t.column_lines),
            ),
        };
        let col_span = col_span.min(cols);
        let row_span = row_span.min(MAX_ROW_SPAN);
        let col = col.map(|c| c.min(cols - col_span));
        let free = |taken: &HashSet<(usize, usize)>, r: usize, c: usize| {
            (r..r + row_span).all(|r| (c..c + col_span).all(|c| !taken.contains(&(r, c))))
        };
        let (r, c) = match (row, col) {
            (Some(r), Some(c)) => (r, c),
            (Some(r), None) => {
                let c = (0..=cols - col_span).find(|c| free(&taken, r, *c));
                (r, c.unwrap_or(0))
            }
            (None, col) => {
                let (mut r, mut c) = cursor;
                if let Some(col) = col {
                    if col < c {
                        r += 1;
                    }
                    c = col;
                }
                loop {
                    if c + col_span <= cols && free(&taken, r, c) {
                        break;
                    }
                    c += 1;
                    if col.is_some() || c + col_span > cols {
                        c = col.unwrap_or(0);
                        r += 1;
                    }
                }
                cursor = (r, c + col_span);
                (r, c)
            }
        };
        for r in r..r + row_span {
            for c in c..c + col_span {
                taken.insert((r, c));
            }
        }
        out.push(Item {
            index,
            row: r,
            col: c,
            rows: row_span,
            cols: col_span,
        });
    }
    out
}

struct Template {
    columns: Vec<Track>,
    rows: Vec<Track>,
    /// Size of the rows that are not in the template.
    auto_row: Track,
    col_gap: f32,
    row_gap: f32,
    areas: Areas,
    column_lines: Lines,
    row_lines: Lines,
}

fn template(style: &ComputedStyle, items: usize, width: f32, height: Option<f32>) -> Template {
    let (col_gap, row_gap) = (style.column_gap, style.row_gap);
    let get = |name: &str| style.property_store.get(name).map_or("", String::as_str);
    let (mut columns, mut column_lines) =
        parse_tracks(get("grid-template-columns"), width, col_gap, items);
    let whole = height.unwrap_or(0.0);
    let (rows, mut row_lines) = parse_tracks(get("grid-template-rows"), whole, row_gap, items);
    let areas = parse_areas(get("grid-template-areas"));
    for (name, (row, col, rows, cols)) in &areas {
        for (lines, at, n) in [(&mut row_lines, row, rows), (&mut column_lines, col, cols)] {
            lines.entry(format!("{name}-start")).or_default().push(*at);
            lines.entry(format!("{name}-end")).or_default().push(at + n);
        }
    }
    let named = areas.values().map(|a| a.1 + a.3).max().unwrap_or(0);
    let auto = |name: &str, size, gap| {
        let (tracks, _) = parse_tracks(get(name), size, gap, items);
        tracks.first().copied().unwrap_or(Track::AUTO)
    };
    let auto_column = auto("grid-auto-columns", width, col_gap);
    // One row, with as many columns as there are items.
    if get("grid-auto-flow").starts_with("column") && named == 0 && columns.is_empty() {
        columns = vec![auto_column; items.clamp(1, MAX_COLUMNS)];
    }
    while columns.len() < named.max(1) {
        columns.push(auto_column);
    }
    Template {
        columns,
        rows,
        auto_row: auto("grid-auto-rows", whole, row_gap),
        areas,
        column_lines,
        row_lines,
        col_gap,
        row_gap,
    }
}

/// Content widths (narrowest, widest) of a grid container.
pub(crate) fn widths(children: &[LayoutBox], style: &ComputedStyle) -> (f32, f32) {
    // Without a width `auto-fill` cannot be known: assume the viewport.
    let t = template(style, children.len(), css_style::viewport().0, None);
    let items = place(children, &t);
    let ranges = ranges(&t, &items, children, 0.0);
    let gaps = t.col_gap * (t.columns.len() - 1) as f32;
    (
        ranges.iter().map(|r| r.0).sum::<f32>() + gaps,
        ranges.iter().map(|r| r.2).sum::<f32>() + gaps,
    )
}

/// Of each column: smallest and largest size, and that of its content.
fn ranges(
    t: &Template,
    items: &[Item],
    children: &[LayoutBox],
    width: f32,
) -> Vec<(f32, f32, f32)> {
    let n = t.columns.len();
    let (mut least, mut most) = (vec![0.0f32; n], vec![0.0f32; n]);
    let needs = |item: &Item| {
        let c = &children[item.index];
        let (lo, hi) = outer_widths(c);
        // What scrolls can be as narrow as one likes.
        let fluid = c.style.overflow != Overflow::Visible && c.style.min_width.is_none();
        let own = css_width(c, None).is_some();
        (if fluid && !own { 0.0 } else { lo }, hi.ceil())
    };
    for item in items.iter().filter(|i| i.cols == 1) {
        let (lo, hi) = needs(item);
        least[item.col] = least[item.col].max(lo);
        most[item.col] = most[item.col].max(hi);
    }
    // What the others lack is shared by the columns that care.
    for item in items.iter().filter(|i| i.cols > 1) {
        let all = item.col..item.col + item.cols;
        let some: Vec<usize> = all
            .clone()
            .filter(|c| t.columns[*c].is_intrinsic())
            .collect();
        if some.is_empty() || all.clone().any(|c| t.columns[c].fr() > 0.0) {
            continue;
        }
        let (lo, hi) = needs(item);
        let gaps = t.col_gap * (item.cols - 1) as f32;
        let range = |c: usize| t.columns[c].range(least[c], most[c], width);
        let have = all.fold((gaps, gaps), |s, c| (s.0 + range(c).0, s.1 + range(c).1));
        for c in &some {
            least[*c] += (lo - have.0).max(0.0) / some.len() as f32;
            most[*c] += (hi - have.1).max(0.0) / some.len() as f32;
        }
    }
    (0..n)
        .map(|c| {
            let (min, max) = t.columns[c].range(least[c], most[c], width);
            let content = if t.columns[c].fr() > 0.0 {
                most[c].max(min)
            } else {
                max
            };
            (min, max, content)
        })
        .collect()
}

fn column_widths(t: &Template, items: &[Item], children: &[LayoutBox], width: f32) -> Vec<f32> {
    let n = t.columns.len();
    let room = width - t.col_gap * (n - 1) as f32;
    let ranges = ranges(t, items, children, width);
    let mut out: Vec<f32> = ranges.iter().map(|r| r.0).collect();
    // Let all grow alike until they have what they want.
    loop {
        let free = room - out.iter().sum::<f32>();
        let growing: Vec<usize> = (0..n).filter(|c| out[*c] + 0.01 < ranges[*c].1).collect();
        if free <= 0.01 || growing.is_empty() {
            break;
        }
        let share = free / growing.len() as f32;
        for c in growing {
            out[c] = (out[c] + share).min(ranges[c].1);
        }
    }
    let mut flexible: Vec<usize> = (0..n).filter(|c| t.columns[*c].fr() > 0.0).collect();
    if flexible.is_empty() {
        let free = (room - out.iter().sum::<f32>()).max(0.0);
        let autos: Vec<usize> = (0..n).filter(|c| t.columns[*c].max == Size::Auto).collect();
        for c in &autos {
            out[*c] += free / autos.len() as f32;
        }
        return out;
    }
    let others: f32 = (0..n)
        .filter(|c| !flexible.contains(c))
        .map(|c| out[c])
        .sum();
    let mut free = room - others;
    loop {
        let fr: f32 = flexible.iter().map(|c| t.columns[*c].fr()).sum();
        let one = (free / fr.max(1.0)).max(0.0);
        // Those whose content needs more than their share keep what they need.
        let (big, rest): (Vec<usize>, Vec<usize>) = flexible
            .iter()
            .partition(|c| ranges[**c].0 > one * t.columns[**c].fr() + 0.01);
        if big.is_empty() {
            for c in rest {
                out[c] = one * t.columns[c].fr();
            }
            return out;
        }
        free -= big.iter().map(|c| out[*c]).sum::<f32>();
        flexible = rest;
    }
}

/// Returns the height of the grid.
pub(crate) fn layout(
    children: &mut [LayoutBox],
    style: &ComputedStyle,
    area: Rect,
    height: Option<f32>,
) -> f32 {
    let t = template(style, children.len(), area.width, height);
    let items = place(children, &t);
    let widths = column_widths(&t, &items, children, area.width);
    let mut left = Vec::with_capacity(widths.len());
    let mut x = area.x;
    for w in &widths {
        left.push(x);
        x += w + t.col_gap;
    }
    for c in children.iter_mut().filter(|c| c.is_absolute()) {
        c.bounds = Rect::new(area.x, area.y, 0.0, 0.0);
    }

    let row_count = items.iter().map(|i| i.row + i.rows).max().unwrap_or(0);
    let mut heights = vec![0.0f32; row_count.max(t.rows.len())];
    let track = |row: usize| t.rows.get(row).copied().unwrap_or(t.auto_row);
    let pixels = |s: Size| match s {
        Size::Px(v) => Some(v),
        Size::Percent(p) => height.map(|h| h * p / 100.0),
        _ => None,
    };
    let fixed = |row: usize| pixels(track(row).max);
    for (row, h) in heights.iter_mut().enumerate() {
        *h = fixed(row).or_else(|| pixels(track(row).min)).unwrap_or(0.0);
    }
    let all = style.property_store.get("justify-items").cloned();
    let all = all.as_deref().unwrap_or("stretch");
    for item in &items {
        let c = &mut children[item.index];
        let last = item.col + item.cols - 1;
        let width = left[last] + widths[last] - left[item.col];
        let margins = c.style.margin.left + c.style.margin.right;
        let own = css_width(c, Some(width)).is_some();
        let justify = c.style.property_store.get("justify-self").cloned();
        let justify = justify.as_deref().filter(|j| *j != "auto").unwrap_or(all);
        let justify = justify.trim_start_matches("flex-");
        let shrinks = matches!(justify, "center" | "end" | "start" | "right" | "left");
        let sizing = if shrinks || own {
            Sizing::Shrink
        } else {
            Sizing::Fill
        };
        layout_box(
            c,
            left[item.col],
            0.0,
            width,
            sizing,
            &mut Floats::default(),
        );
        let free = width - c.bounds.width - margins;
        let auto = c.style.margin_left_auto && c.style.margin_right_auto;
        match justify {
            _ if auto && sizing == Sizing::Shrink => c.translate(free / 2.0, 0.0),
            "center" => c.translate(free / 2.0, 0.0),
            "end" | "right" => c.translate(free, 0.0),
            _ => {}
        }
        if item.rows == 1 && fixed(item.row).is_none() {
            heights[item.row] = heights[item.row].max(outer_height(c));
        }
    }
    for item in items.iter().filter(|i| i.rows > 1) {
        let range = item.row..item.row + item.rows;
        let have = heights[range.clone()].iter().sum::<f32>() + t.row_gap * (item.rows - 1) as f32;
        heights[range.end - 1] += (outer_height(&children[item.index]) - have).max(0.0);
    }

    // Rows that share the height the grid has left.
    let gaps = t.row_gap * heights.len().saturating_sub(1) as f32;
    let free = height.map_or(0.0, |h| h - gaps - heights.iter().sum::<f32>());
    let share = |row: usize| track(row).fr();
    let fr: f32 = (0..heights.len()).map(share).sum();
    if fr > 0.0 && free > 0.0 {
        let whole: f32 = free
            + (0..heights.len())
                .filter(|r| share(*r) > 0.0)
                .map(|r| heights[r])
                .sum::<f32>();
        for (row, h) in heights.iter_mut().enumerate() {
            *h = h.max(whole * share(row) / fr.max(1.0));
        }
    } else if free > 0.0 {
        let autos = (0..heights.len())
            .filter(|r| track(*r).max == Size::Auto)
            .count();
        for (row, h) in heights.iter_mut().enumerate() {
            if track(row).max == Size::Auto {
                *h += free / autos as f32;
            }
        }
    }

    let mut tops = Vec::with_capacity(heights.len());
    let mut y = area.y;
    for h in &heights {
        tops.push(y);
        y += h + t.row_gap;
    }
    for item in &items {
        let c = &mut children[item.index];
        let last = item.row + item.rows - 1;
        let height = tops[last] + heights[last] - tops[item.row];
        let free = height - outer_height(c);
        let align = c.style.align_self.unwrap_or(style.align_items);
        let dy = match align {
            AlignItems::Center => free / 2.0,
            AlignItems::FlexEnd => free,
            _ => 0.0,
        };
        let auto = matches!(c.style.height, None | Some(Length::Auto));
        if align == AlignItems::Stretch
            && auto
            && free > 0.0
            && crate::replaced_size(c, None, None).is_none()
        {
            let height = crate::clamp_height(c, c.bounds.height + free);
            c.stretch(height);
        }
        let top = tops[item.row] + dy + c.style.margin.top;
        c.translate(0.0, top - c.bounds.y);
    }
    if heights.is_empty() {
        0.0
    } else {
        y - t.row_gap - area.y
    }
}

fn outer_height(c: &LayoutBox) -> f32 {
    c.bounds.height + c.style.margin.top + c.style.margin.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tracks() {
        use Size::*;
        let tracks = |v: &str, whole, gap| -> Vec<(Size, Size)> {
            let all = parse_tracks(v, whole, gap, 2).0;
            all.iter().map(|t| (t.min, t.max)).collect()
        };
        let one = |s| (s, s);
        assert_eq!(
            tracks("1fr 100px auto 50% fit-content(9px)", 800.0, 0.0),
            [
                (Auto, Fr(1.0)),
                one(Px(100.0)),
                one(Auto),
                one(Percent(50.0)),
                (Auto, Fit(9.0))
            ]
        );
        assert_eq!(
            tracks(
                "[a b] 10px[c]repeat(2, 1fr [d] minmax(0, auto))",
                800.0,
                0.0
            ),
            [
                one(Px(10.0)),
                (Auto, Fr(1.0)),
                (Px(0.0), Auto),
                (Auto, Fr(1.0)),
                (Px(0.0), Auto)
            ]
        );
        let fill = tracks(
            "repeat(auto-fill, minmax(min(200px, 100%), 1fr))",
            830.0,
            10.0,
        );
        assert_eq!(fill, [(Px(200.0), Fr(1.0)); 4]);
        assert_eq!(
            tracks("repeat(auto-fit, minmax(200px, 1fr))", 830.0, 10.0).len(),
            2
        );
        assert_eq!(tracks("repeat(99999999, 1fr)", 1.0, 0.0).len(), MAX_COLUMNS);
        assert!(tracks("none", 1.0, 0.0).is_empty());
    }

    #[test]
    fn places_by_name() {
        let (_, lines) = parse_tracks("[full-start] 1fr [main] 2fr [full-end]", 1.0, 0.0, 1);
        assert_eq!(parse_placement("full", 2, &lines), (Some(0), 2));
        assert_eq!(parse_placement("main / full-end", 2, &lines), (Some(1), 1));
    }

    #[test]
    fn parses_areas_of_a_template() {
        let a = parse_areas("\"head head\" \"side main\" \"side .\"");
        assert_eq!(a["head"], (0, 0, 1, 2));
        assert_eq!(a["side"], (1, 0, 2, 1));
        assert_eq!(a.len(), 3);
    }

    #[test]
    fn parses_placement() {
        assert_eq!(parse_placement("1 / 3", 4, &Lines::new()), (Some(0), 2));
        assert_eq!(parse_placement("1 / -1", 4, &Lines::new()), (Some(0), 4));
        assert_eq!(parse_placement("span 2", 4, &Lines::new()), (None, 2));
        assert_eq!(parse_placement("2", 4, &Lines::new()), (Some(1), 1));
        assert_eq!(parse_placement("0", 4, &Lines::new()), (None, 1));
        assert_eq!(
            parse_placement("9999999999999999999999", 4, &Lines::new()),
            (Some(MAX_ROWS), 1)
        );
    }
}
