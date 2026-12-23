//! Primitive types shared by every crate of the browser.
//!
//! Nothing here allocates on its own except [`Interner`], which is meant to be
//! filled once per document and then queried with cheap [`Atom`] copies.

#![forbid(unsafe_code)]

mod geometry;
mod intern;

pub use geometry::{IntRect, Rect};
pub use intern::{Atom, Interner};

/// Index of a node in a document arena. Stable for the lifetime of a document.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct NodeId(pub u32);

/// Stable identity of a cached resource (image, font, glyph, network body).
///
/// Built from a deterministic hash so the same URL always maps to the same key,
/// which keeps eviction order reproducible across runs.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct ResourceKey(pub u64);

impl ResourceKey {
    /// FNV-1a over the bytes. Deterministic (no random seed), unlike `std`'s
    /// default hasher.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(fnv1a(0xcbf2_9ce4_8422_2325, bytes))
    }

    /// Key for a URL.
    pub fn from_url(url: &str) -> Self {
        Self::from_bytes(url.as_bytes())
    }

    /// Derive a key for a variant of this resource (e.g. a glyph at a size,
    /// an image decoded at a scale).
    pub fn variant(self, salt: u64) -> Self {
        Self(fnv1a(self.0, &salt.to_le_bytes()))
    }
}

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// What kind of data a [`ResourceKey`] points at. Used for per-kind statistics
/// and to decide how an invalidation affects rendering.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub enum ResourceKind {
    Image,
    Font,
    Glyph,
    Network,
}

impl ResourceKind {
    pub const ALL: [ResourceKind; 4] = [Self::Image, Self::Font, Self::Glyph, Self::Network];

    pub const fn index(self) -> usize {
        match self {
            Self::Image => 0,
            Self::Font => 1,
            Self::Glyph => 2,
            Self::Network => 3,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_key_is_deterministic() {
        assert_eq!(
            ResourceKey::from_url("https://a/b.png"),
            ResourceKey::from_url("https://a/b.png")
        );
        assert_ne!(
            ResourceKey::from_url("https://a/b.png"),
            ResourceKey::from_url("https://a/c.png")
        );
        let k = ResourceKey::from_url("font.ttf");
        assert_ne!(k.variant(12), k.variant(13));
        assert_eq!(k.variant(12), k.variant(12));
    }
}
