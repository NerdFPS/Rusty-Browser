use super::*;

/// Value with an exact, chosen weight.
#[derive(Debug, PartialEq)]
struct Blob(usize);

impl Weigh for Blob {
    fn weight_bytes(&self) -> usize {
        self.0
    }
}

fn k(n: u64) -> ResourceKey {
    ResourceKey(n)
}

/// Entry cost for a blob of `n` bytes.
fn w(n: usize) -> usize {
    n + ENTRY_OVERHEAD
}

/// Small deterministic PRNG so the randomized tests need no dependency.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn lru_evicts_least_recently_used() {
    let mut c = BoundedCache::new(CacheConfig::lru(w(100) * 3));
    for i in 1..=3 {
        c.insert(k(i), ResourceKind::Image, Blob(100));
    }
    assert!(c.get(k(1)).is_some(), "touch 1 so 2 becomes the oldest");
    let out = c.insert(k(4), ResourceKind::Image, Blob(100));
    assert_eq!(out, InsertOutcome::Inserted { evicted: 1 });
    assert!(!c.contains(k(2)));
    assert!(c.contains(k(1)) && c.contains(k(3)) && c.contains(k(4)));
    let evs: Vec<_> = c.drain_events().collect();
    assert_eq!(
        evs,
        vec![InvalidationEvent {
            key: k(2),
            kind: ResourceKind::Image,
            reason: InvalidationReason::Evicted
        }]
    );
}

#[test]
fn lfu_keeps_frequently_used() {
    let mut c = BoundedCache::new(CacheConfig::lfu(w(100) * 3));
    for i in 1..=3 {
        c.insert(k(i), ResourceKind::Glyph, Blob(100));
    }
    for _ in 0..5 {
        c.get(k(1));
        c.get(k(3));
    }
    c.insert(k(4), ResourceKind::Glyph, Blob(100));
    assert!(!c.contains(k(2)), "2 was used least");
    assert!(c.contains(k(1)) && c.contains(k(3)));
}

#[test]
fn lfu_aging_lets_old_favourites_expire() {
    // Capacity 2. Key 1 gets hot early, then a long stream of new keys that
    // are each used a few times. Without aging key 1 would be pinned forever.
    let mut c = BoundedCache::new(CacheConfig::lfu(w(10) * 2));
    c.insert(k(1), ResourceKind::Font, Blob(10));
    for _ in 0..20 {
        c.get(k(1));
    }
    for n in 2..200 {
        c.insert(k(n), ResourceKind::Font, Blob(10));
        for _ in 0..3 {
            c.get(k(n));
        }
    }
    assert!(
        !c.contains(k(1)),
        "aging must eventually evict a stale favourite"
    );
}

#[test]
fn too_large_is_rejected_without_flushing() {
    let mut c = BoundedCache::new(CacheConfig::lru(w(100) * 2));
    c.insert(k(1), ResourceKind::Image, Blob(100));
    c.insert(k(2), ResourceKind::Image, Blob(100));
    let out = c.insert(k(3), ResourceKind::Image, Blob(w(100) * 2));
    assert_eq!(out, InsertOutcome::TooLarge);
    assert_eq!(c.len(), 2, "existing entries survive");
    assert_eq!(c.pending_events(), 0);
    assert_eq!(c.stats().rejected, 1);
}

#[test]
fn too_large_replacement_keeps_old_value() {
    let mut c = BoundedCache::new(CacheConfig::lru(w(100)));
    c.insert(k(1), ResourceKind::Image, Blob(100));
    assert_eq!(
        c.insert(k(1), ResourceKind::Image, Blob(10_000)),
        InsertOutcome::TooLarge
    );
    assert_eq!(c.peek(k(1)), Some(&Blob(100)));
}

#[test]
fn replace_emits_reloaded_and_reweighs() {
    let mut c = BoundedCache::new(CacheConfig::lru(10_000));
    c.insert(k(1), ResourceKind::Image, Blob(100));
    let out = c.insert(k(1), ResourceKind::Image, Blob(300));
    assert_eq!(out, InsertOutcome::Replaced { evicted: 0 });
    assert_eq!(c.used_bytes(), w(300));
    assert_eq!(c.stats().bytes_by_kind[ResourceKind::Image.index()], w(300));
    let evs: Vec<_> = c.drain_events().collect();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].reason, InvalidationReason::Reloaded);
}

#[test]
fn explicit_remove_is_silent_invalidate_is_not() {
    let mut c = BoundedCache::new(CacheConfig::lru(10_000));
    c.insert(k(1), ResourceKind::Network, Blob(1));
    c.insert(k(2), ResourceKind::Network, Blob(1));
    assert_eq!(c.remove(k(1)), Some(Blob(1)));
    assert_eq!(c.pending_events(), 0);
    assert!(c.invalidate(k(2), InvalidationReason::Expired));
    assert!(!c.invalidate(k(2), InvalidationReason::Expired));
    assert_eq!(
        c.drain_events().next().map(|e| e.reason),
        Some(InvalidationReason::Expired)
    );
    assert_eq!(c.used_bytes(), 0);
}

#[test]
fn shrinking_budget_evicts_immediately() {
    let mut c = BoundedCache::new(CacheConfig::lru(w(10) * 10));
    for i in 0..10 {
        c.insert(k(i), ResourceKind::Glyph, Blob(10));
    }
    let n = c.set_budget(w(10) * 3);
    assert_eq!(n, 7);
    assert_eq!(c.len(), 3);
    assert!(c.used_bytes() <= c.budget_bytes());
    assert!(
        c.contains(k(7)) && c.contains(k(8)) && c.contains(k(9)),
        "newest survive"
    );
}

#[test]
fn clear_emits_one_event_per_entry() {
    let mut c = BoundedCache::new(CacheConfig::lru(100_000));
    for i in 0..5 {
        c.insert(k(i), ResourceKind::Image, Blob(10));
    }
    assert_eq!(c.clear(), 5);
    assert!(c.is_empty());
    assert_eq!(c.used_bytes(), 0);
    assert_eq!(c.stats().bytes_by_kind, [0; 4]);
    let mut seen = Vec::new();
    c.flush_to(&mut |e: InvalidationEvent| seen.push(e.key));
    assert_eq!(seen, (0..5).map(k).collect::<Vec<_>>(), "oldest first");
}

#[test]
fn hit_and_miss_counters() {
    let mut c = BoundedCache::new(CacheConfig::lru(10_000));
    c.insert(k(1), ResourceKind::Image, Blob(1));
    c.get(k(1));
    c.get(k(2));
    c.peek(k(1));
    let s = c.stats();
    assert_eq!((s.hits, s.misses), (1, 1));
}

/// Runs a random workload and checks the hard invariants after every call.
fn random_workload(policy: EvictionPolicy, seed: u64) -> Vec<InvalidationEvent> {
    let budget = 64 * 1024;
    let mut c = BoundedCache::new(CacheConfig {
        budget_bytes: budget,
        policy,
    });
    let mut rng = XorShift(seed);
    let mut all_events = Vec::new();
    let mut evicted_events = 0u64;

    for step in 0..20_000 {
        let key = k(rng.below(300));
        match rng.below(10) {
            0..=4 => {
                // Mostly small, sometimes huge (some larger than the budget).
                let size = if rng.below(50) == 0 {
                    rng.below(budget as u64 * 2) as usize
                } else {
                    rng.below(4096) as usize
                };
                let kind = ResourceKind::ALL[rng.below(4) as usize];
                c.insert(key, kind, Blob(size));
            }
            5..=7 => {
                c.get(key);
            }
            8 => {
                c.invalidate(key, InvalidationReason::Expired);
            }
            _ => {
                if rng.below(200) == 0 {
                    let nb = 16 * 1024 + rng.below(budget as u64) as usize;
                    c.set_budget(nb);
                }
            }
        }

        let s = c.stats();
        assert!(
            s.used_bytes <= s.budget_bytes,
            "step {step}: used {} > budget {}",
            s.used_bytes,
            s.budget_bytes
        );
        assert_eq!(
            s.bytes_by_kind.iter().sum::<usize>(),
            s.used_bytes,
            "step {step}: per-kind sum"
        );
        assert_eq!(s.entries, c.order.len(), "step {step}: index in sync");

        for ev in c.drain_events() {
            if ev.reason == InvalidationReason::Evicted {
                evicted_events += 1;
            }
            all_events.push(ev);
        }
    }
    assert_eq!(
        evicted_events,
        c.stats().evictions,
        "exactly one event per eviction"
    );
    all_events
}

#[test]
fn budget_never_exceeded_lru() {
    random_workload(EvictionPolicy::Lru, 0x9E37_79B9_7F4A_7C15);
}

#[test]
fn budget_never_exceeded_lfu() {
    random_workload(EvictionPolicy::Lfu, 0xD1B5_4A32_D192_ED03);
}

#[test]
fn eviction_order_is_deterministic() {
    for policy in [EvictionPolicy::Lru, EvictionPolicy::Lfu] {
        let a = random_workload(policy, 42);
        let b = random_workload(policy, 42);
        assert!(!a.is_empty());
        assert_eq!(a, b, "{policy:?}: same ops must give same events");
    }
}

#[test]
fn arc_values_are_weighed_by_content() {
    let mut c: BoundedCache<Arc<Vec<u8>>> = BoundedCache::new(CacheConfig::lru(10_000));
    let v = Arc::new(vec![0u8; 1000]);
    c.insert(k(1), ResourceKind::Image, Arc::clone(&v));
    assert!(c.used_bytes() >= 1000 + ENTRY_OVERHEAD);
}
