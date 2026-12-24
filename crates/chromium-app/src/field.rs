//! The text of the address field, its caret and what is selected.

#[derive(Debug, Default)]
pub struct Field {
    text: String,
    /// In characters.
    pub caret: usize,
    /// Other end of the selection; the same as the caret if there is none.
    pub anchor: usize,
}

impl Field {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set(&mut self, text: &str) {
        self.text = text.to_string();
        self.caret = self.len();
        self.anchor = self.caret;
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte(&self, at: usize) -> usize {
        let place = self.text.char_indices().nth(at);
        place.map_or(self.text.len(), |(i, _)| i)
    }

    /// Selected characters.
    pub fn range(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn selected(&self) -> &str {
        let r = self.range();
        &self.text[self.byte(r.start)..self.byte(r.end)]
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.len();
    }

    pub fn is_at_end(&self) -> bool {
        self.range().end == self.len()
    }

    pub fn go(&mut self, to: usize, select: bool) {
        self.caret = to.min(self.len());
        if !select {
            self.anchor = self.caret;
        }
    }

    pub fn step(&mut self, forward: bool, select: bool) {
        let r = self.range();
        let to = match (forward, select || r.is_empty()) {
            (true, true) => self.caret + 1,
            (false, true) => self.caret.saturating_sub(1),
            // The selection ends, on that side of it.
            (true, false) => r.end,
            (false, false) => r.start,
        };
        self.go(to, select);
    }

    pub fn insert(&mut self, new: &str) {
        let new: String = new.chars().filter(|c| !c.is_control()).collect();
        let r = self.range();
        let bytes = self.byte(r.start)..self.byte(r.end);
        self.text.replace_range(bytes, &new);
        self.go(r.start + new.chars().count(), false);
    }

    pub fn erase(&mut self, forward: bool) {
        if self.range().is_empty() {
            self.step(forward, true);
        }
        self.insert("");
    }

    /// Add the rest of a known address, selected: typing goes over it.
    pub fn suggest(&mut self, rest: &str) {
        let at = self.len();
        self.text.push_str(rest);
        self.caret = at;
        self.anchor = self.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing() {
        let mut f = Field::default();
        f.set("ação");
        f.step(false, false);
        f.erase(false);
        assert_eq!(f.text(), "aço");
        f.select_all();
        f.insert("yo\n");
        assert_eq!((f.text(), f.caret), ("yo", 2));
        f.suggest("utube.com");
        assert_eq!((f.text(), f.selected()), ("youtube.com", "utube.com"));
        assert!(f.is_at_end());
        f.insert("g");
        assert_eq!(f.text(), "yog");
        f.go(0, false);
        f.erase(false);
        f.erase(true);
        assert_eq!(f.text(), "og");
        f.go(0, true);
        f.step(true, false);
        assert!(f.range().is_empty());
    }
}
