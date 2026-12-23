//! Floats: boxes pushed to the left or right edge, with text beside them.

use crate::{layout_box, LayoutBox, Rect, Sizing};
use css_style::style::{Clear, Float};

/// Floats of one block formatting context, as margin boxes in the coordinates
/// of the page.
#[derive(Debug, Default)]
pub(crate) struct Floats {
    left: Vec<Rect>,
    right: Vec<Rect>,
}

impl Floats {
    /// Free horizontal range at `y`, inside `left..right`.
    pub(crate) fn interval(&self, y: f32, left: f32, right: f32) -> (f32, f32) {
        let at = |r: &&Rect| r.y <= y && y < r.bottom();
        let l = self
            .left
            .iter()
            .filter(at)
            .fold(left, |l, r| l.max(r.right()));
        let r = self.right.iter().filter(at).fold(right, |x, r| x.min(r.x));
        (l, r.max(l))
    }

    /// First position at or below `y` with `width` free, or below every float.
    pub(crate) fn fit(&self, mut y: f32, left: f32, right: f32, width: f32) -> f32 {
        loop {
            let (l, r) = self.interval(y, left, right);
            if r - l >= width {
                return y;
            }
            // Only the bottom of a float can make more room.
            let next = self
                .left
                .iter()
                .chain(&self.right)
                .map(Rect::bottom)
                .filter(|b| *b > y)
                .fold(f32::INFINITY, f32::min);
            if !next.is_finite() {
                return y;
            }
            y = next;
        }
    }

    /// Lowest edge of the floats on the given sides.
    pub(crate) fn clear(&self, clear: Clear) -> f32 {
        let lowest = |v: &[Rect]| v.iter().map(Rect::bottom).fold(f32::NEG_INFINITY, f32::max);
        match clear {
            Clear::None => f32::NEG_INFINITY,
            Clear::Left | Clear::InlineStart => lowest(&self.left),
            Clear::Right | Clear::InlineEnd => lowest(&self.right),
            Clear::Both => lowest(&self.left).max(lowest(&self.right)),
        }
    }

    pub(crate) fn bottom(&self) -> f32 {
        self.clear(Clear::Both)
    }

    /// Lay out a floating box and put it at `y` or lower, inside `area`.
    pub(crate) fn place(&mut self, b: &mut LayoutBox, y: f32, area: Rect) {
        let m = b.style.margin;
        layout_box(
            b,
            0.0,
            0.0,
            area.width,
            Sizing::Shrink,
            &mut Floats::default(),
        );
        let width = b.bounds.width + m.left + m.right;
        let height = b.bounds.height + m.top + m.bottom;
        // A float is never above an earlier one.
        let after = self
            .left
            .last()
            .into_iter()
            .chain(self.right.last())
            .fold(y, |y, r| y.max(r.y))
            .max(self.clear(b.style.clear));
        let y = self.fit(after, area.x, area.right(), width.min(area.width));
        let (left, right) = self.interval(y, area.x, area.right());
        let is_right = matches!(b.style.float, Float::Right | Float::InlineEnd);
        let x = if is_right { right - width } else { left };
        b.translate(x + m.left - b.bounds.x, y + m.top - b.bounds.y);
        let rect = Rect::new(x, y, width.max(0.0), height.max(0.0));
        if is_right {
            self.right.push(rect);
        } else {
            self.left.push(rect);
        }
    }
}
