//! In-memory cache with a **hard byte budget**.
//!
//! * `used_bytes() <= budget_bytes()` holds after every public call.
//! * Eviction is deterministic: it is driven by an ordered index
//!   (`BTreeMap`), never by `HashMap` iteration order, so the same sequence of
//!   operations always evicts the same keys in the same order.
//! * Every entry that leaves the cache without the caller asking for it
//!   (eviction, replacement) produces one [`InvalidationEvent`]. Events go into
//!   an internal queue that the owner drains once per frame and forwards to the
//!   renderer, which turns them into *partial* damage (see `incremental-render`).
//!
//! Two policies are available:
//! * [`EvictionPolicy::Lru`]: least recently used goes first.
//! * [`EvictionPolicy::Lfu`]: LFU with dynamic aging (LFU-DA). Priority is
//!   `frequency + L`, where `L` is the priority of the last evicted entry, so
//!   items that were popular long ago eventually age out.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub use lite_common::{ResourceKey, ResourceKind};

/// Fixed bookkeeping cost charged per entry on top of the value's own weight
/// (hash map slot, ordering node, metadata). An estimate, kept conservative so
/// the budget is not exceeded in practice.
pub const ENTRY_OVERHEAD: usize = 96;

/// Size of a value in bytes, as it really sits in memory (heap included).
pub trait Weigh {
    fn weight_bytes(&self) -> usize;
}

impl Weigh for Vec<u8> {
    fn weight_bytes(&self) -> usize {
        self.capacity()
    }
}

impl Weigh for Box<[u8]> {
    fn weight_bytes(&self) -> usize {
        self.len()
    }
}

impl<T: Weigh + ?Sized> Weigh for Arc<T> {
    /// Charged in full: the cache cannot know whether other owners exist, and
    /// over-counting is the safe side of a hard budget.
    fn weight_bytes(&self) -> usize {
        (**self).weight_bytes()
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug, Default)]
pub enum EvictionPolicy {
    #[default]
    Lru,
    Lfu,
}

#[derive(Copy, Clone, Debug)]
pub struct CacheConfig {
    pub budget_bytes: usize,
    pub policy: EvictionPolicy,
}

impl CacheConfig {
    pub const fn lru(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            policy: EvictionPolicy::Lru,
        }
    }

    pub const fn lfu(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            policy: EvictionPolicy::Lfu,
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum InvalidationReason {
    /// Removed to make room under the budget.
    Evicted,
    /// Replaced by a new value under the same key.
    Reloaded,
    /// Removed by [`BoundedCache::invalidate`] (e.g. HTTP freshness expired).
    Expired,
    /// Became available after being painted as a placeholder. Never emitted by
    /// the cache itself: the background loader's owner sends it.
    Loaded,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct InvalidationEvent {
    pub key: ResourceKey,
    pub kind: ResourceKind,
    pub reason: InvalidationReason,
}

/// Receiver of invalidation events. Implemented by the render side.
pub trait InvalidationSink {
    fn resource_invalidated(&mut self, event: InvalidationEvent);
}

impl<F: FnMut(InvalidationEvent)> InvalidationSink for F {
    fn resource_invalidated(&mut self, event: InvalidationEvent) {
        self(event)
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum InsertOutcome {
    Inserted {
        evicted: usize,
    },
    Replaced {
        evicted: usize,
    },
    /// The value alone exceeds the budget. Nothing was changed: the cache is
    /// not flushed to make room for something that can never fit.
    TooLarge,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug, Default)]
pub struct CacheStats {
    pub used_bytes: usize,
    pub budget_bytes: usize,
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
    pub insertions: u64,
    pub evictions: u64,
    pub rejected: u64,
    /// Bytes per [`ResourceKind`], indexed by [`ResourceKind::index`].
    pub bytes_by_kind: [usize; 4],
}

/// `(priority, tick)`: smallest goes first. `tick` is unique, so keys never
/// collide and ties are broken by age.
type OrderKey = (u64, u64);

struct Entry<V> {
    value: V,
    kind: ResourceKind,
    weight: usize,
    freq: u64,
    order: OrderKey,
}

pub struct BoundedCache<V: Weigh> {
    cfg: CacheConfig,
    map: HashMap<ResourceKey, Entry<V>>,
    order: BTreeMap<OrderKey, ResourceKey>,
    used: usize,
    tick: u64,
    /// LFU-DA aging floor.
    age_floor: u64,
    stats: CacheStats,
    events: Vec<InvalidationEvent>,
}

impl<V: Weigh> BoundedCache<V> {
    pub fn new(cfg: CacheConfig) -> Self {
        Self {
            cfg,
            map: HashMap::new(),
            order: BTreeMap::new(),
            used: 0,
            tick: 0,
            age_floor: 0,
            stats: CacheStats {
                budget_bytes: cfg.budget_bytes,
                ..CacheStats::default()
            },
            events: Vec::new(),
        }
    }

    pub fn budget_bytes(&self) -> usize {
        self.cfg.budget_bytes
    }

    pub fn used_bytes(&self) -> usize {
        self.used
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn contains(&self, key: ResourceKey) -> bool {
        self.map.contains_key(&key)
    }

    /// Look up and mark as used. Returns a reference: no clone.
    pub fn get(&mut self, key: ResourceKey) -> Option<&V> {
        let Self {
            map,
            order,
            tick,
            age_floor,
            cfg,
            stats,
            ..
        } = self;
        match map.get_mut(&key) {
            Some(e) => {
                stats.hits += 1;
                order.remove(&e.order);
                e.freq = e.freq.saturating_add(1);
                *tick += 1;
                e.order = priority(cfg.policy, e.freq, *age_floor, *tick);
                order.insert(e.order, key);
                Some(&e.value)
            }
            None => {
                stats.misses += 1;
                None
            }
        }
    }

    /// Look up without touching recency, frequency or hit statistics.
    pub fn peek(&self, key: ResourceKey) -> Option<&V> {
        self.map.get(&key).map(|e| &e.value)
    }

    /// Insert, evicting as needed **before** the value is stored, so the
    /// budget is never exceeded, not even transiently.
    pub fn insert(&mut self, key: ResourceKey, kind: ResourceKind, value: V) -> InsertOutcome {
        let weight = value.weight_bytes().saturating_add(ENTRY_OVERHEAD);
        if weight > self.cfg.budget_bytes {
            self.stats.rejected += 1;
            return InsertOutcome::TooLarge;
        }

        let replaced = match self.remove_entry(key) {
            Some(old) => {
                self.events.push(InvalidationEvent {
                    key,
                    kind: old.kind,
                    reason: InvalidationReason::Reloaded,
                });
                true
            }
            None => false,
        };

        let evicted = self.evict_until(self.cfg.budget_bytes - weight);

        self.tick += 1;
        let order = priority(self.cfg.policy, 1, self.age_floor, self.tick);
        self.order.insert(order, key);
        self.map.insert(
            key,
            Entry {
                value,
                kind,
                weight,
                freq: 1,
                order,
            },
        );
        self.used += weight;
        self.stats.bytes_by_kind[kind.index()] += weight;
        self.stats.insertions += 1;
        debug_assert!(self.used <= self.cfg.budget_bytes);

        if replaced {
            InsertOutcome::Replaced { evicted }
        } else {
            InsertOutcome::Inserted { evicted }
        }
    }

    /// Remove at the caller's request. No event: the caller already knows.
    pub fn remove(&mut self, key: ResourceKey) -> Option<V> {
        self.remove_entry(key).map(|e| e.value)
    }

    /// Remove and emit an event with `reason` (e.g. `Expired`). Returns
    /// whether the key was present.
    pub fn invalidate(&mut self, key: ResourceKey, reason: InvalidationReason) -> bool {
        match self.remove_entry(key) {
            Some(e) => {
                self.events.push(InvalidationEvent {
                    key,
                    kind: e.kind,
                    reason,
                });
                true
            }
            None => false,
        }
    }

    /// Change the budget; shrinking evicts immediately. Returns how many
    /// entries were evicted.
    pub fn set_budget(&mut self, budget_bytes: usize) -> usize {
        self.cfg.budget_bytes = budget_bytes;
        self.stats.budget_bytes = budget_bytes;
        self.evict_until(budget_bytes)
    }

    /// Evict everything (in deterministic order), emitting events.
    pub fn clear(&mut self) -> usize {
        self.evict_until(0)
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            used_bytes: self.used,
            entries: self.map.len(),
            ..self.stats
        }
    }

    /// Pending events, oldest first. Drain once per frame.
    pub fn drain_events(&mut self) -> std::vec::Drain<'_, InvalidationEvent> {
        self.events.drain(..)
    }

    /// Forward every pending event to `sink`, oldest first.
    pub fn flush_to<S: InvalidationSink + ?Sized>(&mut self, sink: &mut S) -> usize {
        let n = self.events.len();
        for ev in self.events.drain(..) {
            sink.resource_invalidated(ev);
        }
        n
    }

    pub fn pending_events(&self) -> usize {
        self.events.len()
    }

    fn remove_entry(&mut self, key: ResourceKey) -> Option<Entry<V>> {
        let e = self.map.remove(&key)?;
        self.order.remove(&e.order);
        self.used -= e.weight;
        self.stats.bytes_by_kind[e.kind.index()] -= e.weight;
        Some(e)
    }

    fn evict_until(&mut self, limit: usize) -> usize {
        let mut n = 0;
        while self.used > limit {
            let Some((order, key)) = self.order.pop_first() else {
                break;
            };
            let e = self
                .map
                .remove(&key)
                .expect("order index and map are kept in sync");
            self.used -= e.weight;
            self.stats.bytes_by_kind[e.kind.index()] -= e.weight;
            if self.cfg.policy == EvictionPolicy::Lfu {
                self.age_floor = order.0;
            }
            self.stats.evictions += 1;
            self.events.push(InvalidationEvent {
                key,
                kind: e.kind,
                reason: InvalidationReason::Evicted,
            });
            n += 1;
        }
        n
    }
}

fn priority(policy: EvictionPolicy, freq: u64, age_floor: u64, tick: u64) -> OrderKey {
    match policy {
        EvictionPolicy::Lru => (0, tick),
        EvictionPolicy::Lfu => (age_floor.saturating_add(freq), tick),
    }
}

#[cfg(test)]
mod tests;
