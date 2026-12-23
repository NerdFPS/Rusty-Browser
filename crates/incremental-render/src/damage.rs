use lite_common::IntRect;

#[derive(Copy, Clone, Debug)]
pub struct DamageConfig {
    /// More rects than this are merged together (painting many tiny rects
    /// costs more than painting a slightly larger area).
    pub max_rects: usize,
    /// When dirty area exceeds this fraction of the viewport, repaint all of
    /// it: one big blit is cheaper than many overlapping ones.
    pub full_threshold: f32,
}

impl Default for DamageConfig {
    fn default() -> Self {
        Self {
            max_rects: 8,
            full_threshold: 0.6,
        }
    }
}

/// What to repaint this frame, in **viewport-local** pixels.
#[derive(Debug, PartialEq, Eq)]
pub struct DamageFrame<'a> {
    pub full: bool,
    /// Disjoint-ish rects to repaint. When `full`, a single rect covering the
    /// viewport.
    pub rects: &'a [IntRect],
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DamageStats {
    pub full_frames: u64,
    pub partial_frames: u64,
    /// `take_frame` calls that found nothing to do (paint and present skipped).
    pub idle_frames: u64,
    /// Pixels actually repainted.
    pub repainted_px: u64,
    /// Pixels a full repaint would have cost over the same painted frames.
    pub full_equivalent_px: u64,
    /// Marks dropped because they fell outside the viewport.
    pub offscreen_marks: u64,
}

impl DamageStats {
    /// Fraction of painted frames that were partial (0..=1).
    pub fn partial_ratio(&self) -> f64 {
        let painted = self.full_frames + self.partial_frames;
        if painted == 0 {
            0.0
        } else {
            self.partial_frames as f64 / painted as f64
        }
    }

    /// Repainted area relative to always repainting everything (0..=1).
    pub fn area_ratio(&self) -> f64 {
        if self.full_equivalent_px == 0 {
            0.0
        } else {
            self.repainted_px as f64 / self.full_equivalent_px as f64
        }
    }
}

/// Collects dirty regions between frames.
///
/// Rects are kept in document space and clipped to the viewport when added,
/// so a mark for something far below the fold costs nothing.
#[derive(Debug)]
pub struct DamageTracker {
    cfg: DamageConfig,
    /// Visible part of the document, in document space.
    viewport: IntRect,
    pending: Vec<IntRect>,
    full: bool,
    /// Reused output buffer: no allocation per frame once warmed up.
    out: Vec<IntRect>,
    stats: DamageStats,
}

impl DamageTracker {
    pub fn new(viewport: IntRect, cfg: DamageConfig) -> Self {
        Self {
            cfg,
            viewport,
            pending: Vec::with_capacity(cfg.max_rects + 1),
            // The first frame has to paint everything.
            full: true,
            out: Vec::with_capacity(cfg.max_rects + 1),
            stats: DamageStats::default(),
        }
    }

    pub fn viewport(&self) -> IntRect {
        self.viewport
    }

    pub fn stats(&self) -> DamageStats {
        self.stats
    }

    pub fn is_empty(&self) -> bool {
        !self.full && self.pending.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.full
    }

    /// Whole viewport dirty (navigation, resize, style change of the root…).
    pub fn mark_full(&mut self) {
        self.full = true;
        self.pending.clear();
    }

    /// Mark a document-space rect dirty. Returns `false` if it is entirely
    /// off-screen (and therefore ignored).
    pub fn mark(&mut self, rect: IntRect) -> bool {
        let Some(mut r) = rect.intersect(&self.viewport) else {
            self.stats.offscreen_marks += 1;
            return false;
        };
        if self.full {
            return true;
        }
        if self.pending.iter().any(|p| p.contains_rect(&r)) {
            return true;
        }
        // Absorb everything that overlaps; repeat because the union can grow
        // into rects it did not overlap before.
        loop {
            let before = self.pending.len();
            self.pending.retain(|p| {
                if p.intersect(&r).is_some() || r.contains_rect(p) {
                    r = r.union(p);
                    false
                } else {
                    true
                }
            });
            if self.pending.len() == before {
                break;
            }
        }
        self.pending.push(r);
        while self.pending.len() > self.cfg.max_rects {
            self.merge_cheapest_pair();
        }
        let dirty: u64 = self.pending.iter().map(IntRect::area).sum();
        if dirty as f64 >= self.viewport.area() as f64 * f64::from(self.cfg.full_threshold) {
            self.mark_full();
        }
        true
    }

    /// Viewport resized: everything must be repainted.
    pub fn resize(&mut self, width: i32, height: i32) {
        if width != self.viewport.width || height != self.viewport.height {
            self.viewport.width = width;
            self.viewport.height = height;
            self.mark_full();
        }
    }

    /// Move the viewport to document y `new_y`.
    ///
    /// Returns `Some(dy)` when the compositor can blit the still-visible
    /// pixels by `dy` (positive = content moves up) and only the exposed strip
    /// was marked dirty; `None` when the jump is too large and the viewport
    /// was marked full instead (or nothing moved: `Some(0)`).
    pub fn scroll_to(&mut self, new_y: i32) -> Option<i32> {
        let dy = new_y - self.viewport.y;
        if dy == 0 {
            return Some(0);
        }
        self.viewport.y = new_y;
        if dy.abs() >= self.viewport.height {
            self.mark_full();
            return None;
        }
        let v = self.viewport;
        let strip = if dy > 0 {
            IntRect::from_edges(v.x, v.bottom() - dy, v.right(), v.bottom())
        } else {
            IntRect::from_edges(v.x, v.y, v.right(), v.y - dy)
        };
        self.mark(strip);
        Some(dy)
    }

    /// Take this frame's damage and reset. `None` = nothing changed: skip
    /// paint and present.
    pub fn take_frame(&mut self) -> Option<DamageFrame<'_>> {
        let vp = self.viewport;
        let vp_area = vp.area();
        self.out.clear();
        let full = self.full;
        if full {
            self.out.push(IntRect::new(0, 0, vp.width, vp.height));
            self.stats.full_frames += 1;
            self.stats.repainted_px += vp_area;
        } else if self.pending.is_empty() {
            self.stats.idle_frames += 1;
            return None;
        } else {
            for r in &self.pending {
                // Earlier marks were clipped to an older viewport; clip again.
                if let Some(c) = r.intersect(&vp) {
                    self.out.push(c.translate(-vp.x, -vp.y));
                    self.stats.repainted_px += c.area();
                }
            }
            if self.out.is_empty() {
                self.pending.clear();
                self.stats.idle_frames += 1;
                return None;
            }
            self.stats.partial_frames += 1;
        }
        self.stats.full_equivalent_px += vp_area;
        self.full = false;
        self.pending.clear();
        Some(DamageFrame {
            full,
            rects: &self.out,
        })
    }

    fn merge_cheapest_pair(&mut self) {
        let mut best = (0, 1, u64::MAX);
        for i in 0..self.pending.len() {
            for j in i + 1..self.pending.len() {
                let (a, b) = (self.pending[i], self.pending[j]);
                let growth = a.union(&b).area() - a.area().max(b.area());
                if growth < best.2 {
                    best = (i, j, growth);
                }
            }
        }
        let (i, j, _) = best;
        let merged = self.pending[i].union(&self.pending[j]);
        self.pending.swap_remove(j);
        self.pending[i] = merged;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker() -> DamageTracker {
        let mut t = DamageTracker::new(IntRect::new(0, 0, 800, 600), DamageConfig::default());
        assert!(t.take_frame().unwrap().full, "first frame is full");
        t
    }

    #[test]
    fn idle_page_produces_no_frames() {
        let mut t = tracker();
        for _ in 0..1000 {
            assert!(t.take_frame().is_none());
        }
        assert_eq!(t.stats().idle_frames, 1000);
        assert_eq!(t.stats().full_frames, 1);
    }

    #[test]
    fn small_mark_repaints_only_that_rect() {
        let mut t = tracker();
        t.mark(IntRect::new(10, 20, 30, 40));
        let f = t.take_frame().unwrap();
        assert!(!f.full);
        assert_eq!(f.rects, &[IntRect::new(10, 20, 30, 40)]);
    }

    #[test]
    fn offscreen_marks_are_dropped() {
        let mut t = tracker();
        assert!(!t.mark(IntRect::new(0, 5000, 100, 100)));
        assert!(t.take_frame().is_none());
        assert_eq!(t.stats().offscreen_marks, 1);
    }

    #[test]
    fn marks_are_clipped_to_viewport() {
        let mut t = tracker();
        t.mark(IntRect::new(790, 590, 100, 100));
        assert_eq!(
            t.take_frame().unwrap().rects,
            &[IntRect::new(790, 590, 10, 10)]
        );
    }

    #[test]
    fn overlapping_marks_merge() {
        let mut t = tracker();
        t.mark(IntRect::new(0, 0, 10, 10));
        t.mark(IntRect::new(5, 5, 10, 10));
        t.mark(IntRect::new(2, 2, 3, 3)); // contained: no-op
        assert_eq!(t.take_frame().unwrap().rects, &[IntRect::new(0, 0, 15, 15)]);
    }

    #[test]
    fn rect_count_is_capped() {
        let mut t = tracker();
        for i in 0..50 {
            t.mark(IntRect::new(i * 15, (i % 5) * 100, 4, 4));
        }
        let f = t.take_frame().unwrap();
        assert!(f.rects.len() <= DamageConfig::default().max_rects);
    }

    #[test]
    fn large_damage_collapses_to_full() {
        let mut t = tracker();
        t.mark(IntRect::new(0, 0, 800, 400));
        assert!(t.take_frame().unwrap().full);
    }

    #[test]
    fn scroll_marks_only_exposed_strip() {
        let mut t = tracker();
        assert_eq!(t.scroll_to(50), Some(50));
        let f = t.take_frame().unwrap();
        assert!(!f.full);
        assert_eq!(
            f.rects,
            &[IntRect::new(0, 550, 800, 50)],
            "viewport-local bottom strip"
        );
        assert_eq!(t.scroll_to(20), Some(-30));
        assert_eq!(
            t.take_frame().unwrap().rects,
            &[IntRect::new(0, 0, 800, 30)]
        );
    }

    #[test]
    fn big_scroll_jump_is_full() {
        let mut t = tracker();
        assert_eq!(t.scroll_to(5000), None);
        assert!(t.take_frame().unwrap().full);
    }

    #[test]
    fn pending_damage_follows_scroll() {
        let mut t = tracker();
        t.mark(IntRect::new(0, 100, 10, 10));
        t.scroll_to(50);
        let f = t.take_frame().unwrap();
        assert!(
            f.rects.contains(&IntRect::new(0, 50, 10, 10)),
            "doc y=100 is local y=50"
        );
    }

    #[test]
    fn resize_forces_full() {
        let mut t = tracker();
        t.resize(1024, 768);
        assert!(t.take_frame().unwrap().full);
        t.resize(1024, 768);
        assert!(t.take_frame().is_none());
    }

    #[test]
    fn stats_track_partial_ratio() {
        let mut t = tracker();
        for _ in 0..3 {
            t.mark(IntRect::new(0, 0, 8, 6));
            t.take_frame();
        }
        let s = t.stats();
        assert_eq!((s.full_frames, s.partial_frames), (1, 3));
        assert!((s.partial_ratio() - 0.75).abs() < 1e-9);
        assert!(s.area_ratio() < 0.3);
    }
}
