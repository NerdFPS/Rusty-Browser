//! Blocker of adverts and trackers.
//!
//! It is a Chromium extension that only has a list of addresses. Chromium
//! itself checks it, inside its network process: no request passes through
//! this program and no script runs, so it costs almost nothing.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub const NAME: &str = "Rusty Shield";
const HOSTS: &str = include_str!("shield.txt");

fn hosts() -> impl Iterator<Item = &'static str> {
    let lines = HOSTS.lines().map(str::trim);
    lines.filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Write the extension, and return where it is.
pub fn install(data: &Path) -> std::io::Result<PathBuf> {
    let dir = data.join("shield");
    std::fs::create_dir_all(&dir)?;
    let manifest = format!(
        r#"{{"manifest_version":3,"name":"{NAME}","version":"{}","permissions":["declarativeNetRequest"],"declarative_net_request":{{"rule_resources":[{{"id":"rules","enabled":true,"path":"rules.json"}}]}}}}"#,
        env!("CARGO_PKG_VERSION"),
    );
    write_if_new(&dir.join("manifest.json"), &manifest)?;
    write_if_new(&dir.join("rules.json"), &rules())?;
    Ok(dir)
}

/// One rule for the whole list. A site can still use its own servers.
fn rules() -> String {
    let mut list = String::new();
    for host in hosts() {
        let comma = if list.is_empty() { "" } else { "," };
        let _ = write!(list, "{comma}\"{host}\"");
    }
    format!(
        r#"[{{"id":1,"action":{{"type":"block"}},"condition":{{"domainType":"thirdParty","requestDomains":[{list}]}}}}]"#
    )
}

fn write_if_new(path: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_clean() {
        let mut seen = std::collections::HashSet::new();
        for h in hosts() {
            let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || ".-".contains(c);
            assert!(h.contains('.') && h.chars().all(ok), "{h}");
            assert!(seen.insert(h), "{h} twice");
        }
        assert!(seen.len() > 100);
        assert!(!rules().contains(",]"));
    }
}
