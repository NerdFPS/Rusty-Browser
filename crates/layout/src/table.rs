//! Tables: automatic column widths, `colspan` and `rowspan`.

use crate::float::Floats;
use crate::{content_widths, layout_box, BoxContent, LayoutBox, Rect, Sizing};
use core_dom::dom::Attrs;
use css_style::style::{
    BorderCollapse, BoxSizing, ComputedStyle, Length, TableLayout, VerticalAlign,
};

/// Largest `colspan`/`rowspan`, and most columns: both are page-controlled.
const MAX_SPAN: usize = 1000;

struct Cell {
    /// Index of the row box, and of the cell inside it.
    row: usize,
    index: usize,
    col: usize,
    cols: usize,
    rows: usize,
}

struct Columns {
    min: Vec<f32>,
    max: Vec<f32>,
    /// `width: N%`
    percent: Vec<Option<f32>>,
    /// Set to a fixed width: gets no extra space while others can.
    fixed: Vec<bool>,
}

fn cells_of(row: &LayoutBox) -> Option<&[LayoutBox]> {
    match &row.content {
        BoxContent::Table(cells) if row.style.display == css_style::style::Display::TableRow => {
            Some(cells)
        }
        _ => None,
    }
}

fn place_cells(rows: &[LayoutBox]) -> (Vec<Cell>, usize) {
    let mut cells = Vec::new();
    let mut count = 0;
    // Rows still covered by a cell from above, per column.
    let mut busy: Vec<usize> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let mut col = 0;
        for (index, cell) in cells_of(row).unwrap_or_default().iter().enumerate() {
            let span = |name: &str| {
                let v = cell.attrs.get(name).and_then(|v| v.trim().parse().ok());
                v.unwrap_or(1usize).clamp(1, MAX_SPAN)
            };
            while busy.get(col).is_some_and(|n| *n > 0) {
                col += 1;
            }
            if col >= MAX_SPAN {
                break;
            }
            let cols = span("colspan").min(MAX_SPAN - col);
            let rowspan = span("rowspan").min(rows.len() - r);
            if busy.len() < col + cols {
                busy.resize(col + cols, 0);
            }
            busy[col..col + cols].fill(rowspan);
            cells.push(Cell {
                row: r,
                index,
                col,
                cols,
                rows: rowspan,
            });
            col += cols;
            count = count.max(col);
        }
        busy.iter_mut().for_each(|n| *n = n.saturating_sub(1));
    }
    (cells, count)
}

/// Space between columns and rows. Collapsed borders overlap.
fn spacing(rows: &[LayoutBox], style: &ComputedStyle, attrs: &Attrs) -> f32 {
    if style.border_collapse == BorderCollapse::Collapse {
        let first = rows.iter().find_map(|r| cells_of(r)?.first());
        return first.map_or(0.0, |c| -crate::border_widths(&c.style.border).left);
    }
    crate::stored_px(style, "border-spacing")
        .or_else(|| attrs.get("cellspacing")?.trim().parse().ok())
        .filter(|v: &f32| v.is_finite() && *v >= 0.0)
        .unwrap_or(2.0)
}

/// Total spacing across `n` columns: collapsed borders have none outside.
fn total_spacing(gap: f32, n: usize) -> f32 {
    if gap < 0.0 {
        gap * n.saturating_sub(1) as f32
    } else {
        gap * (n + 1) as f32
    }
}

fn columns(rows: &[LayoutBox], cells: &[Cell], count: usize, gap: f32) -> Columns {
    let mut c = Columns {
        min: vec![0.0; count],
        max: vec![0.0; count],
        percent: vec![None; count],
        fixed: vec![false; count],
    };
    let get = |cell: &Cell| &cells_of(&rows[cell.row]).expect("row with cells")[cell.index];
    for cell in cells.iter().filter(|c| c.cols == 1) {
        let b = get(cell);
        let i = cell.col;
        let (min, mut max) = content_widths(b);
        match b.style.width {
            Some(Length::Percent(p)) => {
                c.percent[i] = Some(c.percent[i].unwrap_or(0.0).max(p.clamp(0.0, 100.0)));
            }
            Some(Length::Auto) | None => {}
            Some(_) => c.fixed[i] = true,
        }
        if b.style.white_space == css_style::style::WhiteSpace::Nowrap {
            max = max.max(min);
        }
        c.min[i] = c.min[i].max(min);
        c.max[i] = c.max[i].max(max);
    }
    for cell in cells.iter().filter(|c| c.cols > 1) {
        let (min, max) = content_widths(get(cell));
        let range = cell.col..cell.col + cell.cols;
        let inner = gap * (cell.cols - 1) as f32;
        for (sizes, need) in [(&mut c.min, min), (&mut c.max, max)] {
            let missing = need - inner - sizes[range.clone()].iter().sum::<f32>();
            if missing > 0.0 {
                let each = missing / cell.cols as f32;
                sizes[range.clone()].iter_mut().for_each(|s| *s += each);
            }
        }
    }
    for (max, min) in c.max.iter_mut().zip(&c.min) {
        *max = max.max(*min);
    }
    c
}

/// Content widths (narrowest, widest) of a table.
pub(crate) fn widths(rows: &[LayoutBox], style: &ComputedStyle, attrs: &Attrs) -> (f32, f32) {
    let (cells, count) = place_cells(rows);
    let gap = spacing(rows, style, attrs);
    let c = columns(rows, &cells, count, gap);
    let extra = total_spacing(gap, count);
    let (mut min, mut max) = (
        c.min.iter().sum::<f32>() + extra,
        c.max.iter().sum::<f32>() + extra,
    );
    for row in rows.iter().filter(|r| cells_of(r).is_none()) {
        let least = content_widths(row).0;
        min = min.max(least);
        max = max.max(least);
    }
    if is_fixed(style) {
        min = 0.0; // What does not fit goes over the edge of its cell.
    }
    (min.max(0.0), max.max(0.0))
}

/// `table-layout: fixed`, which only counts for tables that have a width.
fn is_fixed(style: &ComputedStyle) -> bool {
    style.table_layout == TableLayout::Fixed && !matches!(style.width, None | Some(Length::Auto))
}

/// Columns as the first row says, whatever is in the others.
fn fixed_widths(rows: &[LayoutBox], cells: &[Cell], count: usize, width: f32) -> Vec<f32> {
    let mut out = vec![None; count];
    let first = cells.first().map_or(0, |c| c.row);
    for cell in cells.iter().filter(|c| c.row == first) {
        let b = &cells_of(&rows[cell.row]).expect("row with cells")[cell.index];
        if let Some(w) = crate::resolve(b.style.width, Some(width)) {
            let e = b.edges();
            let percent = matches!(b.style.width, Some(Length::Percent(_)));
            let whole = if percent || b.style.box_sizing == BoxSizing::BorderBox {
                w
            } else {
                w + e.left + e.right
            };
            out[cell.col..cell.col + cell.cols].fill(Some(whole / cell.cols as f32));
        }
    }
    let used: f32 = out.iter().flatten().sum();
    let open = out.iter().filter(|w| w.is_none()).count();
    if open == 0 {
        // Too narrow: all grow alike.
        let more = if used > 0.0 {
            (width / used).max(1.0)
        } else {
            1.0
        };
        return out.into_iter().map(|w| w.unwrap_or(0.0) * more).collect();
    }
    let each = (width - used).max(0.0) / open as f32;
    out.into_iter().map(|w| w.unwrap_or(each)).collect()
}

fn column_widths(c: &Columns, width: f32) -> Vec<f32> {
    let n = c.min.len();
    let mut out = c.min.clone();
    let spare = |out: &[f32]| width - out.iter().sum::<f32>();
    // Grow the columns towards `target`, as far as the space goes.
    let grow = |out: &mut Vec<f32>, target: &dyn Fn(usize) -> f32| {
        let want: Vec<f32> = (0..n).map(|i| (target(i) - out[i]).max(0.0)).collect();
        let total: f32 = want.iter().sum();
        let free = spare(out);
        if total > 0.0 && free > 0.0 {
            let share = (free / total).min(1.0);
            out.iter_mut().zip(want).for_each(|(o, w)| *o += w * share);
        }
    };
    grow(&mut out, &|i| {
        c.percent[i].map_or(0.0, |p| width * p / 100.0)
    });
    grow(&mut out, &|i| {
        if c.percent[i].is_some() {
            0.0
        } else {
            c.max[i]
        }
    });
    // Anything left goes to the columns without a width of their own.
    let free = spare(&out);
    if free > 0.0 && n > 0 {
        let auto = |i: &usize| c.percent[*i].is_none() && !c.fixed[*i];
        let mut takers: Vec<usize> = (0..n).filter(auto).collect();
        if takers.is_empty() {
            takers = (0..n).collect();
        }
        let total: f32 = takers.iter().map(|i| out[*i].max(1.0)).sum();
        for i in takers {
            out[i] += free * out[i].max(1.0) / total;
        }
    }
    out
}

/// Returns the height of the table's content.
pub(crate) fn layout(
    rows: &mut [LayoutBox],
    style: &ComputedStyle,
    attrs: &Attrs,
    area: Rect,
) -> f32 {
    let (cells, count) = place_cells(rows);
    let gap = spacing(rows, style, attrs);
    let outside = gap.max(0.0);
    let room = area.width - total_spacing(gap, count);
    let widths = if is_fixed(style) {
        fixed_widths(rows, &cells, count, room)
    } else {
        column_widths(&columns(rows, &cells, count, gap), room)
    };
    let mut left = Vec::with_capacity(count);
    let mut x = area.x + outside;
    for w in &widths {
        left.push(x);
        x += w + gap;
    }

    // Lay cells out at the top of the page; rows move them when their
    // position is known.
    let mut heights = vec![0.0f32; rows.len()];
    for cell in &cells {
        let BoxContent::Table(row) = &mut rows[cell.row].content else {
            continue;
        };
        let b = &mut row[cell.index];
        let last = cell.col + cell.cols - 1;
        let width = left[last] + widths[last] - left[cell.col];
        b.resolve_edges(area.width);
        // Cells have no margins.
        b.style.margin = Default::default();
        layout_box(
            b,
            left[cell.col],
            0.0,
            width,
            Sizing::Exact(width),
            &mut Floats::default(),
        );
        if cell.rows == 1 {
            heights[cell.row] = heights[cell.row].max(b.bounds.height);
        }
    }
    for (i, row) in rows.iter_mut().enumerate() {
        if cells_of(row).is_some() {
            if let Some(h) = crate::resolve(row.style.height, None) {
                heights[i] = heights[i].max(h);
            }
        } else {
            layout_box(
                row,
                area.x,
                0.0,
                area.width,
                Sizing::Fill,
                &mut Floats::default(),
            );
            heights[i] = row.bounds.height + row.style.margin.top + row.style.margin.bottom;
        }
    }
    // A tall cell over several rows makes the last one taller.
    for cell in cells.iter().filter(|c| c.rows > 1) {
        let height = cells_of(&rows[cell.row]).expect("row with cells")[cell.index]
            .bounds
            .height;
        let range = cell.row..cell.row + cell.rows;
        let have = heights[range.clone()].iter().sum::<f32>() + gap * (cell.rows - 1) as f32;
        heights[range.end - 1] += (height - have).max(0.0);
    }

    let mut tops = Vec::with_capacity(rows.len());
    let mut y = area.y + if count > 0 { outside } else { 0.0 };
    for (row, h) in rows.iter_mut().zip(&heights) {
        tops.push(y);
        if cells_of(row).is_some() {
            row.bounds = Rect::new(area.x + outside, y, area.width - 2.0 * outside, *h);
        } else {
            let top = y + row.style.margin.top;
            row.translate(0.0, top - row.bounds.y);
        }
        y += h + gap;
    }
    for cell in &cells {
        let last = cell.row + cell.rows - 1;
        let height = tops[last] + heights[last] - tops[cell.row];
        let BoxContent::Table(row) = &mut rows[cell.row].content else {
            continue;
        };
        let b = &mut row[cell.index];
        let free = (height - b.bounds.height).max(0.0);
        let dy = match b.style.vertical_align {
            VerticalAlign::Middle => free / 2.0,
            VerticalAlign::Bottom => free,
            _ => 0.0,
        };
        // The content moves inside the cell; the cell fills the row.
        b.translate(0.0, tops[cell.row] + dy - b.bounds.y);
        b.bounds.y = tops[cell.row];
        b.bounds.height = height;
    }
    // Collapsed borders: the last row does not overlap anything.
    if rows.is_empty() {
        0.0
    } else {
        y - area.y - gap.min(0.0)
    }
}
