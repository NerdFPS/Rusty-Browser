//! `localStorage` and `sessionStorage`, by origin.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

/// What one origin can keep, in bytes.
const QUOTA: usize = 5 * 1024 * 1024;

type Items = BTreeMap<String, String>;

static LOCAL: LazyLock<Mutex<HashMap<String, Items>>> = LazyLock::new(Mutex::default);

pub(crate) fn local() -> MutexGuard<'static, HashMap<String, Items>> {
    LOCAL.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn set(items: &mut Items, name: &str, value: &str) -> bool {
    let others = items.iter().filter(|(n, _)| *n != name);
    let used: usize = others.map(|(n, v)| n.len() + v.len()).sum();
    if used + name.len() + value.len() > QUOTA {
        return false;
    }
    items.insert(name.to_string(), value.to_string());
    true
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(c) => c,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// Remember what pages kept in earlier sessions.
pub fn load(file: &Path) {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut all = local();
    for line in text.lines() {
        let mut fields = line.split('\t').map(unescape);
        if let (Some(origin), Some(name), Some(value)) =
            (fields.next(), fields.next(), fields.next())
        {
            all.entry(origin).or_default().insert(name, value);
        }
    }
}

pub fn save(file: &Path) -> std::io::Result<()> {
    let mut out = String::new();
    for (origin, items) in local().iter() {
        for (name, value) in items {
            let line = [origin, name, value].map(|t| escape(t)).join("\t");
            out.push_str(&line);
            out.push('\n');
        }
    }
    std::fs::write(file, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_restart_and_has_a_limit() {
        let file = std::env::temp_dir().join(format!("lite-storage-{}", std::process::id()));
        let text = "a\\n\tb\nc\r";
        let mut items = Items::new();
        assert!(set(&mut items, "k", text));
        assert!(!set(&mut items, "g", &"x".repeat(QUOTA)));
        local().insert("http://teste".into(), items);
        save(&file).unwrap();
        local().clear();
        load(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(local()["http://teste"]["k"], text);
    }
}
