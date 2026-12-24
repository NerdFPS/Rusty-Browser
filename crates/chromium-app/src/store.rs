//! What stays from one day to the next: bookmarks, history, open tabs and
//! settings. Small text files, one line for each thing, tabs between fields.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

const MAX_HISTORY: usize = 5000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub url: String,
    pub title: String,
}

#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    pub bookmarks: Vec<Place>,
    /// Oldest first.
    history: Vec<Place>,
    /// Times each address was opened.
    visits: HashMap<String, u32>,
    pub shield: bool,
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

fn read(path: &Path) -> Vec<Place> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let place = |line: &str| {
        let (url, title) = line.split_once('\t')?;
        Some(Place {
            url: url.to_string(),
            title: title.to_string(),
        })
    };
    text.lines().filter_map(place).collect()
}

/// Whole or not at all: a crash does not leave half a file.
fn write(path: &Path, text: &str) {
    let new = path.with_extension("new");
    if std::fs::write(&new, text).is_ok() {
        let _ = std::fs::rename(&new, path);
    }
}

fn lines<'a>(places: impl IntoIterator<Item = &'a Place>) -> String {
    let line = |p: &Place| format!("{}\t{}\n", clean(&p.url), clean(&p.title));
    places.into_iter().map(line).collect()
}

/// An address without the parts that nobody types.
pub fn bare(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.strip_prefix("www.").unwrap_or(rest)
}

pub fn is_web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

impl Store {
    pub fn open(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let mut history = read(&dir.join("history.tsv"));
        if history.len() > MAX_HISTORY {
            history.drain(..history.len() - MAX_HISTORY);
            write(&dir.join("history.tsv"), &lines(&history));
        }
        let mut visits = HashMap::new();
        for p in &history {
            *visits.entry(p.url.clone()).or_default() += 1;
        }
        let settings = std::fs::read_to_string(dir.join("settings.txt")).unwrap_or_default();
        Self {
            bookmarks: read(&dir.join("bookmarks.tsv")),
            history,
            visits,
            shield: !settings.lines().any(|l| l == "shield=off"),
            dir: dir.to_path_buf(),
        }
    }

    pub fn save_settings(&self) {
        let shield = if self.shield { "on" } else { "off" };
        write(
            &self.dir.join("settings.txt"),
            &format!("shield={shield}\n"),
        );
    }

    /// The tabs of the last time, to open them again.
    pub fn session(&self) -> Vec<Place> {
        read(&self.dir.join("session.tsv"))
    }

    pub fn save_session(&self, tabs: &[Place]) {
        write(&self.dir.join("session.tsv"), &lines(tabs));
    }

    pub fn visited(&mut self, url: &str, title: &str) {
        let last = self.history.last();
        if !is_web(url) || last.is_some_and(|p| p.url == url) {
            return;
        }
        let place = Place {
            url: clean(url),
            title: clean(title),
        };
        let path = self.dir.join("history.tsv");
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path);
        if let Ok(mut f) = file {
            let _ = f.write_all(lines([&place]).as_bytes());
        }
        *self.visits.entry(place.url.clone()).or_default() += 1;
        self.history.push(place);
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.visits.clear();
        write(&self.dir.join("history.tsv"), "");
    }

    /// Newest first.
    pub fn history(&self) -> impl Iterator<Item = &Place> {
        self.history.iter().rev()
    }

    pub fn is_bookmark(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|p| p.url == url)
    }

    pub fn toggle_bookmark(&mut self, url: &str, title: &str) {
        if self.is_bookmark(url) {
            self.bookmarks.retain(|p| p.url != url);
        } else {
            self.bookmarks.push(Place {
                url: url.to_string(),
                title: title.to_string(),
            });
        }
        write(&self.dir.join("bookmarks.tsv"), &lines(&self.bookmarks));
    }

    /// The sites opened most, one address for each.
    pub fn favorites(&self, most: usize) -> Vec<Place> {
        let mut sites: HashMap<&str, (u32, &Place)> = HashMap::new();
        for p in &self.history {
            let host = bare(&p.url).split('/').next().unwrap_or("");
            let shorter = |a: &Place, b: &Place| a.url.len() < b.url.len();
            let (n, best) = sites.entry(host).or_insert((0, p));
            *n += 1;
            if shorter(p, best) {
                *best = p;
            }
        }
        let mut all: Vec<_> = sites.into_values().collect();
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.url.cmp(&b.1.url)));
        all.into_iter().take(most).map(|(_, p)| p.clone()).collect()
    }

    /// The rest of an address that begins like this, from those opened before.
    pub fn complete(&self, typed: &str) -> Option<String> {
        if typed.len() < 2 || typed.contains(char::is_whitespace) {
            return None;
        }
        let typed = typed.to_lowercase();
        let mut best: Option<(u32, &str)> = None;
        for (url, n) in &self.visits {
            let bare = bare(url);
            // The site by itself comes before its pages.
            let host = bare.split('/').next().unwrap_or("");
            let found = if host.starts_with(&typed) { host } else { bare };
            let better = |(m, old): (u32, &str)| (*n, old.len()) > (m, found.len());
            if found.starts_with(&typed) && best.is_none_or(better) {
                best = Some((*n, found));
            }
        }
        best.map(|(_, found)| found[typed.len()..].to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_all_comes_back() {
        let dir = std::env::temp_dir().join(format!("rusty-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Store::open(&dir);
        assert!(s.shield);
        s.visited("https://www.youtube.com/watch?v=1", "Um\tvídeo\n");
        s.visited("https://www.youtube.com/", "YouTube");
        s.visited("https://www.youtube.com/", "YouTube");
        s.visited("https://yes.example/", "Sim");
        s.visited("rusty://history", "não entra");
        s.toggle_bookmark("https://a.example/", "A");
        s.shield = false;
        s.save_settings();
        s.save_session(&s.bookmarks.clone());

        let mut s = Store::open(&dir);
        assert!(!s.shield);
        assert_eq!(s.history().count(), 3);
        assert_eq!(s.history().last().unwrap().title, "Um vídeo ");
        assert_eq!(s.session(), s.bookmarks);
        assert_eq!(s.favorites(1)[0].url, "https://www.youtube.com/");
        assert_eq!(s.complete("yo").as_deref(), Some("utube.com"));
        assert_eq!(s.complete("youtube.com/w").as_deref(), Some("atch?v=1"));
        assert_eq!(s.complete("zz"), None);
        assert_eq!(s.complete("yo x"), None);
        s.toggle_bookmark("https://a.example/", "A");
        s.clear_history();
        let s = Store::open(&dir);
        assert!(s.bookmarks.is_empty() && s.history().next().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
