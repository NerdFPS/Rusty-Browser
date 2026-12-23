use std::collections::HashMap;

/// Interned string handle: 4 bytes, `Copy`, compared by integer.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct Atom(u32);

/// String interner for tag names, attribute names and font families.
///
/// Each distinct string is stored once in a single `String` buffer; lookups
/// return an [`Atom`] so the hot paths (style matching, paint) never compare or
/// clone strings.
#[derive(Default, Debug)]
pub struct Interner {
    buf: String,
    spans: Vec<(u32, u32)>,
    map: HashMap<Box<str>, Atom>,
}

impl Interner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, s: &str) -> Atom {
        if let Some(&a) = self.map.get(s) {
            return a;
        }
        let start = self.buf.len() as u32;
        self.buf.push_str(s);
        let atom = Atom(self.spans.len() as u32);
        self.spans.push((start, s.len() as u32));
        self.map.insert(s.into(), atom);
        atom
    }

    /// Lookup without inserting.
    pub fn get(&self, s: &str) -> Option<Atom> {
        self.map.get(s).copied()
    }

    pub fn resolve(&self, atom: Atom) -> &str {
        let (start, len) = self.spans[atom.0 as usize];
        &self.buf[start as usize..(start + len) as usize]
    }

    pub fn len(&self) -> usize {
        self.spans.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_dedups_and_resolves() {
        let mut i = Interner::new();
        let a = i.intern("div");
        let b = i.intern("span");
        assert_eq!(i.intern("div"), a);
        assert_ne!(a, b);
        assert_eq!(i.resolve(b), "span");
        assert_eq!(i.get("p"), None);
        assert_eq!(i.len(), 2);
    }
}
