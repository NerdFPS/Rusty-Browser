//! Second pass: relative offsets, and boxes with `position: absolute`/`fixed`.
//!
//! The first pass only gives an absolute box its static position. It is laid
//! out here, once the size of its containing block is known.

use crate::float::Floats;
use crate::{border_widths, css_width, layout_box, resolve, LayoutBox, Rect, Sizing};
use css_style::style::{Length, Position};

/// Finish the descendants of `b`, whose own position is final. `block` is the
/// containing block for absolute descendants.
pub(crate) fn position_children(b: &mut LayoutBox, block: Rect, viewport: Rect) {
    let block = if b.style.position == Position::Static && b.style.translate.is_none() {
        block
    } else {
        let w = border_widths(&b.style.border);
        Rect::new(
            b.bounds.x + w.left,
            b.bounds.y + w.top,
            b.bounds.width - w.left - w.right,
            b.bounds.height - w.top - w.bottom,
        )
    };
    b.for_each_child_mut(&mut |c| {
        match c.style.position {
            // Stays in place when the page scrolls, too.
            Position::Static | Position::Sticky => {}
            Position::Relative => {
                let at = |start, end, base| {
                    resolve(start, base)
                        .or_else(|| resolve(end, base).map(|v| -v))
                        .unwrap_or(0.0)
                };
                let s = &c.style;
                let dx = at(s.left, s.right, Some(block.width));
                let dy = at(s.top, s.bottom, None);
                c.translate(dx, dy);
            }
            Position::Absolute => place(c, block),
            Position::Fixed => place(c, viewport),
        }
        if let Some((x, y)) = c.style.translate {
            c.translate(x.at(c.bounds.width), y.at(c.bounds.height));
        }
        position_children(c, block, viewport);
    });
}

fn place(b: &mut LayoutBox, block: Rect) {
    let (static_x, static_y) = (b.bounds.x, b.bounds.y);
    b.resolve_edges(block.width);
    b.base_height = Some(block.height);
    let s = &b.style;
    let m = s.margin;
    let side = |l: Option<Length>, base: f32| resolve(l, Some(base));
    let (left, right) = (side(s.left, block.width), side(s.right, block.width));
    let (top, bottom) = (side(s.top, block.height), side(s.bottom, block.height));

    let own_width = css_width(b, Some(block.width));
    let room = block.width - left.unwrap_or(0.0) - right.unwrap_or(0.0);
    let sizing = match (left, right, own_width) {
        (Some(_), Some(_), None) if crate::replaced_size(b, None, None).is_none() => {
            Sizing::Exact((room - m.left - m.right).max(0.0))
        }
        _ => Sizing::Shrink,
    };
    // Percentages refer to the block, automatic widths to the room left.
    let avail = if own_width.is_some() {
        block.width
    } else {
        room.max(0.0)
    };
    let replaced = crate::replaced_size(b, None, None).is_some();
    if let (Some(t), Some(bt), None | Some(Length::Auto), false) =
        (top, bottom, b.style.height, replaced)
    {
        let height = (block.height - t - bt - m.top - m.bottom).max(0.0);
        b.forced_height = Some(crate::clamp_height(b, height));
    }
    layout_box(b, 0.0, 0.0, avail, sizing, &mut Floats::default());

    let free = room - b.bounds.width - m.left - m.right;
    let x = match (left, right) {
        (Some(l), Some(_)) if b.style.margin_left_auto && b.style.margin_right_auto => {
            block.x + l + (free / 2.0).max(0.0)
        }
        (Some(l), _) => block.x + l + m.left,
        (None, Some(r)) => block.right() - r - m.right - b.bounds.width,
        (None, None) => static_x + m.left,
    };
    let y = match (top, bottom) {
        (Some(t), Some(bt)) if b.style.margin_top_auto && b.style.margin_bottom_auto => {
            let free = block.height - t - bt - b.bounds.height;
            block.y + t + (free / 2.0).max(0.0)
        }
        (Some(t), _) => block.y + t + m.top,
        (None, Some(bt)) => block.bottom() - bt - m.bottom - b.bounds.height,
        (None, None) => static_y + m.top,
    };
    b.translate(x - b.bounds.x, y - b.bounds.y);
}
