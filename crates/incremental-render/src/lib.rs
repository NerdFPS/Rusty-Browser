//! Partial repaint.
//!
//! * [`DamageTracker`] collects dirty rectangles in **document space**, clips
//!   them to the viewport, merges them, and hands one [`DamageFrame`] per
//!   frame to the painter. No damage means no frame: the app can skip paint
//!   and present entirely and sleep.
//! * [`ResourceUsageIndex`] remembers which nodes (with which bounds) use each
//!   cached resource. Layout/paint fill it.
//! * [`InvalidationBridge`] is the cache ↔ renderer contract: it receives
//!   `bounded_cache` events and marks **only the bounds of the affected nodes**
//!   as dirty, never the whole viewport.

#![forbid(unsafe_code)]

mod bridge;
mod damage;

pub use bridge::{EvictionDamage, InvalidationBridge, ResourceUsageIndex};
pub use damage::{DamageConfig, DamageFrame, DamageStats, DamageTracker};
pub use lite_common::{IntRect, NodeId, Rect};
