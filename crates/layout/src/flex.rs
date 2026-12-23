//! Flexbox.

use crate::float::Floats;
use crate::{
    automatic_widths, clamp_height, clamp_width, content_widths, css_width, layout_box,
    outer_widths, replaced_size, resolve, LayoutBox, Rect, Sizing,
};
use css_style::style::{
    AlignItems, ComputedStyle, FlexDirection, FlexWrap, JustifyContent, Length, Overflow,
};

fn is_row(style: &ComputedStyle) -> bool {
    matches!(
        style.flex_direction,
        FlexDirection::Row | FlexDirection::RowReverse
    )
}

/// Content widths (narrowest, widest) of a flex container.
pub(crate) fn widths(children: &[LayoutBox], style: &ComputedStyle) -> (f32, f32) {
    let sizes = children
        .iter()
        .filter(|c| !c.is_absolute())
        .map(outer_widths);
    if is_row(style) {
        let count = children.iter().filter(|c| !c.is_absolute()).count();
        let gaps = style.column_gap * count.saturating_sub(1) as f32;
        let wraps = style.flex_wrap != FlexWrap::Nowrap;
        let (min, max) = sizes.fold((0.0f32, 0.0f32), |a, b| {
            let min = if wraps { a.0.max(b.0) } else { a.0 + b.0 };
            (min, a.1 + b.1)
        });
        (if wraps { min } else { min + gaps }, max + gaps)
    } else {
        sizes.fold((0.0, 0.0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
    }
}

/// `height`: definite height of the container, if it has one. Returns the
/// height used.
pub(crate) fn layout(
    children: &mut [LayoutBox],
    style: &ComputedStyle,
    area: Rect,
    height: Option<f32>,
) -> f32 {
    let mut order: Vec<usize> = Vec::with_capacity(children.len());
    for (i, c) in children.iter_mut().enumerate() {
        if c.is_absolute() {
            c.bounds = Rect::new(area.x, area.y, 0.0, 0.0);
        } else {
            order.push(i);
        }
    }
    // Stable: the same order keeps the one of the document.
    order.sort_by_key(|i| children[*i].style.order);
    if matches!(
        style.flex_direction,
        FlexDirection::RowReverse | FlexDirection::ColumnReverse
    ) {
        order.reverse();
    }
    if is_row(style) {
        layout_rows(children, &order, style, area, height)
    } else {
        layout_column(children, &order, style, area, height)
    }
}

/// Space before the first item and extra space between items.
fn justify(content: JustifyContent, free: f32, count: usize) -> (f32, f32) {
    let n = count as f32;
    match content {
        JustifyContent::FlexStart => (0.0, 0.0),
        JustifyContent::FlexEnd => (free, 0.0),
        JustifyContent::Center => (free / 2.0, 0.0),
        // These never overflow to the left.
        _ if free <= 0.0 => (0.0, 0.0),
        JustifyContent::SpaceBetween if count > 1 => (0.0, free / (n - 1.0)),
        JustifyContent::SpaceBetween => (0.0, 0.0),
        JustifyContent::SpaceAround => (free / n / 2.0, free / n),
        JustifyContent::SpaceEvenly => (free / (n + 1.0), free / (n + 1.0)),
    }
}

fn alignment(child: &LayoutBox, container: &ComputedStyle) -> AlignItems {
    child.style.align_self.unwrap_or(container.align_items)
}

fn is_auto(l: Option<Length>) -> bool {
    matches!(l, None | Some(Length::Auto))
}

struct Item {
    index: usize,
    /// Border-box width.
    size: f32,
    min: f32,
    grow: f32,
    shrink: f32,
    margins: f32,
}

fn layout_rows(
    children: &mut [LayoutBox],
    order: &[usize],
    style: &ComputedStyle,
    area: Rect,
    height: Option<f32>,
) -> f32 {
    let (col_gap, row_gap) = (style.column_gap, style.row_gap);
    let width = Some(area.width);
    let mut lines: Vec<Vec<Item>> = vec![Vec::new()];
    let mut used = 0.0;
    for &index in order {
        let c = &children[index];
        let e = c.edges();
        let basis = resolve(c.style.flex_basis, width).map(|b| {
            if c.style.box_sizing == css_style::style::BoxSizing::BorderBox {
                b.max(e.left + e.right)
            } else {
                b + e.left + e.right
            }
        });
        let own = css_width(c, width).or_else(|| replaced_size(c, width, None).map(|s| s.0));
        let size = basis.or(own).unwrap_or_else(|| content_widths(c).1.ceil());
        // An item is not squeezed below its longest word, unless CSS allows it.
        let min = if c.style.overflow != Overflow::Visible || c.style.min_width.is_some() {
            0.0
        } else if replaced_size(c, width, None).is_some() {
            own.unwrap_or(0.0)
        } else {
            let least = automatic_widths(c).0;
            css_width(c, width).map_or(least, |w| w.min(least))
        };
        let item = Item {
            index,
            size: clamp_width(c, size, width),
            min: clamp_width(c, min, width),
            grow: c.style.flex_grow.max(0.0),
            shrink: c.style.flex_shrink.max(0.0),
            margins: c.style.margin.left + c.style.margin.right,
        };
        let outer = item.size.max(item.min) + item.margins;
        let line = lines.last_mut().expect("never empty");
        if style.flex_wrap != FlexWrap::Nowrap
            && !line.is_empty()
            && used + col_gap + outer > area.width + 0.1
        {
            used = outer;
            lines.push(vec![item]);
        } else {
            used += outer + if line.is_empty() { 0.0 } else { col_gap };
            line.push(item);
        }
    }
    if style.flex_wrap == FlexWrap::WrapReverse {
        lines.reverse();
    }

    let single = lines.len() == 1;
    let mut y = area.y;
    for (n, mut line) in lines.into_iter().enumerate() {
        if n > 0 {
            y += row_gap;
        }
        let gaps = col_gap * line.len().saturating_sub(1) as f32;
        let mut free = area.width - gaps - flex_sizes(children, &mut line, area.width - gaps);
        let autos = line
            .iter()
            .map(|i| &children[i.index].style)
            .map(|s| u8::from(s.margin_left_auto) + u8::from(s.margin_right_auto))
            .map(f32::from)
            .sum::<f32>();
        let auto_margin = if autos > 0.0 && free > 0.0 {
            std::mem::take(&mut free) / autos
        } else {
            0.0
        };
        let (start, between) = justify(style.justify_content, free, line.len());

        let mut x = area.x + start;
        let mut line_height = 0.0f32;
        for item in &line {
            let c = &mut children[item.index];
            if c.style.margin_left_auto {
                x += auto_margin;
            }
            let top = y + c.style.margin.top;
            // The height of the only line is known beforehand.
            if let (true, Some(h)) = (single && style.height.is_some(), height) {
                let stretch = alignment(c, style) == AlignItems::Stretch
                    && is_auto(c.style.height)
                    && !c.style.margin_top_auto
                    && !c.style.margin_bottom_auto;
                c.forced_height = stretch
                    .then(|| clamp_height(c, h - c.style.margin.top - c.style.margin.bottom));
            }
            layout_box(
                c,
                x,
                top,
                area.width,
                Sizing::Exact(item.size),
                &mut Floats::default(),
            );
            x += item.size + item.margins + col_gap + between;
            if c.style.margin_right_auto {
                x += auto_margin;
            }
            line_height =
                line_height.max(c.bounds.height + c.style.margin.top + c.style.margin.bottom);
        }
        if let (true, Some(h)) = (single, height) {
            line_height = line_height.max(h);
            if style.height.is_some() {
                line_height = h;
            }
        }
        for item in &line {
            let c = &mut children[item.index];
            let free = line_height - c.bounds.height - c.style.margin.top - c.style.margin.bottom;
            let dy = match (c.style.margin_top_auto, c.style.margin_bottom_auto) {
                (true, true) => Some(free / 2.0),
                (true, false) => Some(free),
                (false, true) => Some(0.0),
                _ => None,
            };
            if let Some(dy) = dy {
                c.translate(0.0, dy.max(0.0));
                continue;
            }
            match alignment(c, style) {
                AlignItems::Stretch => {
                    let fixed = replaced_size(c, width, None).is_some();
                    if is_auto(c.style.height) && !fixed && free > 0.0 {
                        let h = clamp_height(c, c.bounds.height + free);
                        c.stretch(h);
                    }
                }
                AlignItems::Center => c.translate(0.0, free / 2.0),
                AlignItems::FlexEnd => c.translate(0.0, free),
                AlignItems::FlexStart | AlignItems::Baseline => {}
            }
        }
        y += line_height;
    }
    y - area.y
}

/// Grow or shrink the items of a line to `width`. Returns the width used,
/// margins included.
fn flex_sizes(children: &[LayoutBox], line: &mut [Item], width: f32) -> f32 {
    let total = |line: &[Item]| line.iter().map(|i| i.size + i.margins).sum::<f32>();
    // Limits (min/max-width) can leave space behind: a few rounds settle it.
    for _ in 0..4 {
        let free = width - total(line);
        let weight = |i: &Item| {
            if free > 0.0 {
                i.grow
            } else if i.size > i.min {
                i.shrink * i.size
            } else {
                0.0
            }
        };
        let sum: f32 = line.iter().map(weight).sum();
        if free.abs() < 0.01 || sum <= 0.0 {
            break;
        }
        // Growth factors that add up to less than 1 take only that share.
        let sum = if free > 0.0 { sum.max(1.0) } else { sum };
        for item in line.iter_mut() {
            let share = free * weight(item) / sum;
            if share != 0.0 {
                let c = &children[item.index];
                item.size = clamp_width(c, item.size + share, Some(width)).max(item.min);
            }
        }
    }
    total(line)
}

fn layout_column(
    children: &mut [LayoutBox],
    order: &[usize],
    style: &ComputedStyle,
    area: Rect,
    height: Option<f32>,
) -> f32 {
    let mut used = style.row_gap * order.len().saturating_sub(1) as f32;
    let mut autos = 0;
    // Height, and the least it may become.
    let mut sizes: Vec<(f32, f32)> = Vec::with_capacity(order.len());
    for &i in order {
        let c = &mut children[i];
        let m = c.style.margin;
        let room = area.width - m.left - m.right;
        let own = css_width(c, Some(area.width)).is_some()
            || replaced_size(c, Some(area.width), None).is_some();
        let centred = c.style.margin_left_auto || c.style.margin_right_auto;
        let align = alignment(c, style);
        let sizing = if align == AlignItems::Stretch && !own && !centred {
            Sizing::Exact(clamp_width(c, room.max(0.0), Some(area.width)))
        } else {
            Sizing::Shrink
        };
        layout_box(
            c,
            area.x,
            area.y,
            area.width,
            sizing,
            &mut Floats::default(),
        );
        let free = room - c.bounds.width;
        let dx = match (c.style.margin_left_auto, c.style.margin_right_auto) {
            (true, true) => free / 2.0,
            (true, false) => free,
            (false, true) => 0.0,
            _ => match align {
                AlignItems::Center => free / 2.0,
                AlignItems::FlexEnd => free,
                _ => 0.0,
            },
        };
        c.translate(dx, 0.0);
        let natural = c.bounds.height;
        let basis = match resolve(c.style.flex_basis, height) {
            Some(b) => clamp_height(c, b),
            None => natural,
        };
        // Never squeezed below its content, unless CSS allows it.
        let fixed = !is_auto(c.style.height) || replaced_size(c, None, None).is_some();
        let least = if c.style.overflow != Overflow::Visible || c.style.min_height.is_some() {
            0.0
        } else if fixed {
            natural.min(basis)
        } else {
            natural
        };
        sizes.push((basis, clamp_height(c, least)));
        used += basis + m.top + m.bottom;
        autos += u8::from(c.style.margin_top_auto) + u8::from(c.style.margin_bottom_auto);
    }

    let mut free = height.map_or(0.0, |h| h - used);
    for _ in 0..4 {
        let weight = |(i, (size, least)): (&usize, &(f32, f32))| {
            let s = &children[*i].style;
            if free > 0.0 {
                s.flex_grow.max(0.0)
            } else if size > least {
                s.flex_shrink.max(0.0) * size
            } else {
                0.0
            }
        };
        let weights: Vec<f32> = order.iter().zip(&sizes).map(weight).collect();
        let sum: f32 = weights.iter().sum();
        if free.abs() < 0.01 || sum <= 0.0 {
            break;
        }
        let sum = if free > 0.0 { sum.max(1.0) } else { sum };
        let mut given = 0.0;
        for ((i, (size, least)), w) in order.iter().zip(&mut sizes).zip(weights) {
            if w > 0.0 {
                let new = clamp_height(&children[*i], *size + free * w / sum).max(*least);
                given += new - *size;
                *size = new;
            }
        }
        free -= given;
    }
    // Content that did not fit its basis still needs its room.
    for ((_, least), size) in sizes.clone().iter().zip(&mut sizes) {
        if size.0 < *least {
            free -= least - size.0;
            size.0 = *least;
        }
    }
    let auto_margin = if autos > 0 && free > 0.0 {
        std::mem::take(&mut free) / f32::from(autos)
    } else {
        0.0
    };
    let (start, between) = justify(style.justify_content, free, order.len());
    let mut y = area.y + start;
    for (&i, (size, _)) in order.iter().zip(&sizes) {
        let c = &mut children[i];
        c.stretch(*size);
        let m = c.style.margin;
        if c.style.margin_top_auto {
            y += auto_margin;
        }
        c.translate(0.0, y + m.top - c.bounds.y);
        y += size + m.top + m.bottom + style.row_gap + between;
        if c.style.margin_bottom_auto {
            y += auto_margin;
        }
    }
    let end = y - style.row_gap - between;
    (end - area.y).max(height.unwrap_or(0.0))
}
