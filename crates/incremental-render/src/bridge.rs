use std::collections::HashMap;

use bounded_cache::{InvalidationEvent, InvalidationReason, InvalidationSink};
use lite_common::{NodeId, Rect, ResourceKey, ResourceKind};

use crate::DamageTracker;

/// Which nodes use which cached resource, and where they are painted
/// (document space). Rebuilt by layout/paint each time layout changes.
#[derive(Default, Debug)]
pub struct ResourceUsageIndex {
    by_key: HashMap<ResourceKey, Vec<(NodeId, Rect)>>,
}

impl ResourceUsageIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, key: ResourceKey, node: NodeId, bounds: Rect) {
        self.by_key.entry(key).or_default().push((node, bounds));
    }

    pub fn users(&self, key: ResourceKey) -> &[(NodeId, Rect)] {
        self.by_key.get(&key).map_or(&[], Vec::as_slice)
    }

    /// Forget all uses but keep the allocations for the next layout.
    pub fn clear(&mut self) {
        for v in self.by_key.values_mut() {
            v.clear();
        }
    }

    pub fn len(&self) -> usize {
        self.by_key.values().filter(|v| !v.is_empty()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// What an eviction of a *visible* resource does.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default)]
pub enum EvictionDamage {
    /// Nothing. The pixels already on screen are still correct; the resource
    /// is reloaded only when its region is repainted for another reason.
    /// This avoids thrashing: repaint → reload → evict another visible
    /// resource → repaint → …
    #[default]
    Lazy,
    /// Mark the bounds of every visible user dirty right away.
    Eager,
}

/// The cache → renderer contract. Feed it cache events; it marks only the
/// bounds of affected nodes as dirty, never the whole viewport.
///
/// | event                  | visible user            | off-screen user |
/// |------------------------|-------------------------|-----------------|
/// | `Reloaded` / `Loaded`  | its bounds marked dirty | nothing         |
/// | `Evicted` (`Lazy`)     | nothing                 | nothing         |
/// | `Evicted` (`Eager`)    | its bounds marked dirty | nothing         |
/// | `Expired`              | nothing (a reload follows and then counts) | nothing |
/// | any event on a `Glyph` | nothing (text already in the frame stays valid) | nothing |
pub struct InvalidationBridge<'a> {
    pub usage: &'a ResourceUsageIndex,
    pub damage: &'a mut DamageTracker,
    pub on_evict: EvictionDamage,
    /// Nodes whose region was marked dirty because of this bridge, for
    /// callers that need to re-resolve resources before painting. Reused.
    pub touched: &'a mut Vec<NodeId>,
}

impl InvalidationSink for InvalidationBridge<'_> {
    fn resource_invalidated(&mut self, ev: InvalidationEvent) {
        if ev.kind == ResourceKind::Glyph {
            return;
        }
        let repaint = match ev.reason {
            InvalidationReason::Reloaded | InvalidationReason::Loaded => true,
            InvalidationReason::Evicted => self.on_evict == EvictionDamage::Eager,
            InvalidationReason::Expired => false,
        };
        if !repaint {
            return;
        }
        for &(node, bounds) in self.usage.users(ev.key) {
            if self.damage.mark(bounds.to_covering_int()) {
                self.touched.push(node);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DamageConfig;
    use bounded_cache::{BoundedCache, CacheConfig, ENTRY_OVERHEAD};
    use lite_common::IntRect;

    struct Px(usize);
    impl bounded_cache::Weigh for Px {
        fn weight_bytes(&self) -> usize {
            self.0
        }
    }

    const VISIBLE_IMG: ResourceKey = ResourceKey(1);
    const OFFSCREEN_IMG: ResourceKey = ResourceKey(2);
    const GLYPH: ResourceKey = ResourceKey(3);

    fn setup() -> (ResourceUsageIndex, DamageTracker) {
        let mut usage = ResourceUsageIndex::new();
        usage.record(VISIBLE_IMG, NodeId(10), Rect::new(100.0, 50.0, 64.0, 32.0));
        usage.record(
            OFFSCREEN_IMG,
            NodeId(11),
            Rect::new(0.0, 4000.0, 64.0, 64.0),
        );
        usage.record(GLYPH, NodeId(12), Rect::new(0.0, 0.0, 800.0, 20.0));
        let mut damage = DamageTracker::new(IntRect::new(0, 0, 800, 600), DamageConfig::default());
        damage.take_frame(); // consume the initial full frame
        (usage, damage)
    }

    fn ev(key: ResourceKey, kind: ResourceKind, reason: InvalidationReason) -> InvalidationEvent {
        InvalidationEvent { key, kind, reason }
    }

    #[test]
    fn reload_of_visible_image_dirties_exactly_its_bounds() {
        let (usage, mut damage) = setup();
        let mut touched = Vec::new();
        let mut b = InvalidationBridge {
            usage: &usage,
            damage: &mut damage,
            on_evict: EvictionDamage::Lazy,
            touched: &mut touched,
        };
        b.resource_invalidated(ev(
            VISIBLE_IMG,
            ResourceKind::Image,
            InvalidationReason::Reloaded,
        ));
        assert_eq!(touched, vec![NodeId(10)]);
        let f = damage.take_frame().unwrap();
        assert!(!f.full, "never a full repaint for one resource");
        assert_eq!(f.rects, &[IntRect::new(100, 50, 64, 32)]);
    }

    #[test]
    fn offscreen_resource_produces_no_damage() {
        let (usage, mut damage) = setup();
        let mut touched = Vec::new();
        let mut b = InvalidationBridge {
            usage: &usage,
            damage: &mut damage,
            on_evict: EvictionDamage::Eager,
            touched: &mut touched,
        };
        b.resource_invalidated(ev(
            OFFSCREEN_IMG,
            ResourceKind::Image,
            InvalidationReason::Reloaded,
        ));
        b.resource_invalidated(ev(
            OFFSCREEN_IMG,
            ResourceKind::Image,
            InvalidationReason::Evicted,
        ));
        assert!(touched.is_empty());
        assert!(damage.take_frame().is_none());
    }

    #[test]
    fn eviction_policy_lazy_vs_eager() {
        let (usage, mut damage) = setup();
        let mut touched = Vec::new();
        let e = ev(
            VISIBLE_IMG,
            ResourceKind::Image,
            InvalidationReason::Evicted,
        );
        InvalidationBridge {
            usage: &usage,
            damage: &mut damage,
            on_evict: EvictionDamage::Lazy,
            touched: &mut touched,
        }
        .resource_invalidated(e);
        assert!(
            damage.take_frame().is_none(),
            "lazy: pixels on screen stay valid"
        );
        InvalidationBridge {
            usage: &usage,
            damage: &mut damage,
            on_evict: EvictionDamage::Eager,
            touched: &mut touched,
        }
        .resource_invalidated(e);
        assert_eq!(
            damage.take_frame().unwrap().rects,
            &[IntRect::new(100, 50, 64, 32)]
        );
    }

    #[test]
    fn glyph_and_expired_events_do_not_repaint() {
        let (usage, mut damage) = setup();
        let mut touched = Vec::new();
        let mut b = InvalidationBridge {
            usage: &usage,
            damage: &mut damage,
            on_evict: EvictionDamage::Eager,
            touched: &mut touched,
        };
        b.resource_invalidated(ev(GLYPH, ResourceKind::Glyph, InvalidationReason::Reloaded));
        b.resource_invalidated(ev(
            VISIBLE_IMG,
            ResourceKind::Image,
            InvalidationReason::Expired,
        ));
        assert!(damage.take_frame().is_none());
    }

    #[test]
    fn unknown_key_is_ignored() {
        let (usage, mut damage) = setup();
        let mut touched = Vec::new();
        InvalidationBridge {
            usage: &usage,
            damage: &mut damage,
            on_evict: EvictionDamage::Eager,
            touched: &mut touched,
        }
        .resource_invalidated(ev(
            ResourceKey(999),
            ResourceKind::Image,
            InvalidationReason::Reloaded,
        ));
        assert!(damage.take_frame().is_none());
    }

    /// End to end: a real cache under pressure, events flushed through the
    /// bridge once per frame, as the app loop will do.
    #[test]
    fn cache_pressure_end_to_end_never_forces_full_repaint() {
        let (usage, mut damage) = setup();
        let mut cache: BoundedCache<Px> =
            BoundedCache::new(CacheConfig::lru((1000 + ENTRY_OVERHEAD) * 2));
        cache.insert(VISIBLE_IMG, ResourceKind::Image, Px(1000));
        cache.insert(OFFSCREEN_IMG, ResourceKind::Image, Px(1000));
        // Pressure: evicts the visible image, then it is reloaded (re-decoded).
        cache.insert(ResourceKey(50), ResourceKind::Image, Px(1000));
        cache.insert(VISIBLE_IMG, ResourceKind::Image, Px(1000));
        // Replace it again with a fresh decode: a Reloaded event.
        cache.insert(VISIBLE_IMG, ResourceKind::Image, Px(1000));

        let mut touched = Vec::new();
        let mut bridge = InvalidationBridge {
            usage: &usage,
            damage: &mut damage,
            on_evict: EvictionDamage::Lazy,
            touched: &mut touched,
        };
        let n = cache.flush_to(&mut bridge);
        assert!(n >= 3);
        let f = damage.take_frame().unwrap();
        assert!(!f.full);
        assert_eq!(f.rects, &[IntRect::new(100, 50, 64, 32)]);
        assert!(cache.used_bytes() <= cache.budget_bytes());
    }
}
