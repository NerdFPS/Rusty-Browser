// Started from Falco (MIT, github.com/poxk/Falco), file: src/net/cookies.rs
//! Cookie jar, shared by all pages.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Limits against pages that fill the jar.
const MAX_COOKIES: usize = 3000;
const MAX_SIZE: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
struct Cookie {
    name: String,
    value: String,
    domain: String,
    /// Not sent to subdomains.
    host_only: bool,
    path: String,
    secure: bool,
    http_only: bool,
    /// Seconds since 1970; `None` lasts until the browser is closed.
    expires: Option<u64>,
}

static JAR: Mutex<Vec<Cookie>> = Mutex::new(Vec::new());

fn jar() -> MutexGuard<'static, Vec<Cookie>> {
    let mut jar = JAR.lock().unwrap_or_else(PoisonError::into_inner);
    let now = now();
    jar.retain(|c| c.expires.is_none_or(|e| e > now));
    jar
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

struct Target {
    host: String,
    path: String,
    secure: bool,
}

fn target(url: &str) -> Option<Target> {
    let url = url::Url::parse(url).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    Some(Target {
        secure: url.scheme() == "https" || crate::is_local(&host),
        path: url.path().to_string(),
        host,
    })
}

fn cookies_for(url: &str, scripts: bool) -> Option<String> {
    let t = target(url)?;
    let jar = jar();
    let mut found: Vec<&Cookie> = jar
        .iter()
        .filter(|c| {
            (c.domain == t.host || (!c.host_only && is_subdomain(&t.host, &c.domain)))
                && path_matches(&t.path, &c.path)
                && (!c.secure || t.secure)
                && !(scripts && c.http_only)
        })
        .collect();
    // The most specific path first, as servers expect.
    found.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    let list: Vec<String> = found
        .iter()
        .map(|c| match c.name.as_str() {
            "" => c.value.clone(),
            name => format!("{name}={}", c.value),
        })
        .collect();
    (!list.is_empty()).then(|| list.join("; "))
}

/// Value of the `Cookie` header for a URL.
pub fn header_for(url: &str) -> Option<String> {
    cookies_for(url, false)
}

/// `document.cookie`: without the ones hidden from scripts.
pub fn for_scripts(url: &str) -> String {
    cookies_for(url, true).unwrap_or_default()
}

/// Assignment to `document.cookie`.
pub fn set_from_script(url: &str, text: &str) {
    store(url, text, true);
}

/// Store a `Set-Cookie` header of a response from `url`.
pub fn set_from_header(url: &str, header: &str) {
    store(url, header, false);
}

fn store(url: &str, text: &str, script: bool) {
    let Some(t) = target(url).filter(|_| text.len() <= MAX_SIZE) else {
        return;
    };
    if text.contains(|c: char| c.is_control() && c != '\t') {
        return;
    }
    let mut parts = text.split(';').map(str::trim);
    let first = parts.next().unwrap_or("");
    let (name, value) = first.split_once('=').unwrap_or(("", first));
    if name.is_empty() && value.is_empty() {
        return;
    }
    let mut c = Cookie {
        name: name.trim().to_string(),
        value: value.trim().to_string(),
        domain: t.host.clone(),
        host_only: true,
        path: default_path(&t.path),
        secure: false,
        http_only: false,
        expires: None,
    };
    let mut max_age = None;
    for part in parts {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "domain" => {
                let d = value.trim_start_matches('.').to_ascii_lowercase();
                if d.is_empty() || d == t.host {
                    c.host_only = d.is_empty();
                    continue;
                }
                // Not of another site, nor of a whole country.
                if !is_subdomain(&t.host, &d) || is_public_suffix(&d) {
                    return;
                }
                c.domain = d;
                c.host_only = false;
            }
            "path" if value.starts_with('/') => c.path = value.to_string(),
            "secure" => c.secure = true,
            "httponly" => c.http_only = true,
            "max-age" => max_age = value.parse::<i64>().ok(),
            "expires" => c.expires = parse_date(value),
            _ => {}
        }
    }
    if let Some(age) = max_age {
        c.expires = Some(now().saturating_add_signed(age));
    }
    let safe = match c.name.to_ascii_lowercase() {
        n if n.starts_with("__host-") => c.secure && c.host_only && c.path == "/",
        n if n.starts_with("__secure-") => c.secure,
        _ => true,
    };
    if !safe || (c.secure && !t.secure) || (script && c.http_only) {
        return;
    }
    let mut jar = jar();
    let same = |o: &Cookie| o.name == c.name && o.domain == c.domain && o.path == c.path;
    if script && jar.iter().any(|o| same(o) && o.http_only) {
        return;
    }
    jar.retain(|o| !same(o));
    // One that already expired is how sites delete it.
    if c.expires.is_none_or(|e| e > now()) {
        if jar.len() >= MAX_COOKIES {
            jar.remove(0);
        }
        jar.push(c);
    }
}

fn is_subdomain(host: &str, domain: &str) -> bool {
    host.strip_suffix(domain)
        .is_some_and(|rest| rest.ends_with('.'))
        && host.parse::<std::net::IpAddr>().is_err()
}

/// Domains under which anybody can register: `com`, `com.br`, `github.io`.
fn is_public_suffix(domain: &str) -> bool {
    let Some((name, top)) = domain.split_once('.') else {
        return true;
    };
    const SHARED: &[&str] = &[
        "github.io",
        "gitlab.io",
        "pages.dev",
        "workers.dev",
        "vercel.app",
        "netlify.app",
        "web.app",
        "firebaseapp.com",
        "herokuapp.com",
        "blogspot.com",
        "appspot.com",
    ];
    let country = top.len() == 2
        && matches!(
            name,
            "com" | "co" | "org" | "net" | "gov" | "gob" | "edu" | "ac" | "ne" | "or" | "go"
        );
    country || SHARED.contains(&domain)
}

fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => path[..i].to_string(),
    }
}

fn path_matches(request: &str, cookie: &str) -> bool {
    request
        .strip_prefix(cookie)
        .is_some_and(|rest| rest.is_empty() || cookie.ends_with('/') || rest.starts_with('/'))
}

/// `Wed, 21 Oct 2015 07:28:00 GMT`, and the variants servers use.
fn parse_date(text: &str) -> Option<u64> {
    let (mut day, mut month, mut year, mut time) = (None, None, None, None);
    for word in text.split([' ', ',', '-']).filter(|w| !w.is_empty()) {
        if word.contains(':') {
            let mut p = word.split(':').map(|n| n.parse::<u64>().ok());
            time = Some(p.next()?? * 3600 + p.next()?? * 60 + p.next()??);
        } else if let Ok(n) = word.parse::<u64>() {
            if day.is_none() {
                day = Some(n);
            } else if year.is_none() {
                year = Some(match n {
                    0..=69 => 2000 + n,
                    70..=99 => 1900 + n,
                    n => n,
                });
            }
        } else if month.is_none() && word.len() == 3 {
            const NAMES: &str = "janfebmaraprmayjunjulaugsepoctnovdec";
            let at = NAMES.find(&word.to_ascii_lowercase());
            month = at.filter(|i| i % 3 == 0).map(|i| i as u64 / 3 + 1);
        }
    }
    let (d, m, y) = (day?, month?, year?);
    if !(1970..=9999).contains(&y) || !(1..=31).contains(&d) {
        return Some(0);
    }
    // Days since 1970 of a date in the Gregorian calendar.
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (m * 306 + 5) / 10 + d - 1;
    Some(days.saturating_sub(719_468) * 86_400 + time?)
}

/// Remember the cookies of earlier sessions.
pub fn load(file: &Path) {
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    let mut all = jar();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [domain, path, name, value, expires, flags] = f[..] else {
            continue;
        };
        all.push(Cookie {
            name: name.into(),
            value: value.into(),
            domain: domain.into(),
            host_only: flags.contains('o'),
            path: path.into(),
            secure: flags.contains('s'),
            http_only: flags.contains('h'),
            expires: expires.parse().ok(),
        });
    }
}

/// Write the cookies that outlive the browser.
pub fn save(file: &Path) -> std::io::Result<()> {
    let mut out = String::new();
    for c in jar().iter() {
        let Some(expires) = c.expires else {
            continue;
        };
        let fields = [&c.domain, &c.path, &c.name, &c.value];
        if fields.iter().any(|f| f.contains(['\t', '\n', '\r'])) {
            continue;
        }
        for f in fields {
            out.push_str(f);
            out.push('\t');
        }
        out.push_str(&format!("{expires}\t"));
        for (flag, on) in [('o', c.host_only), ('s', c.secure), ('h', c.http_only)] {
            if on {
                out.push(flag);
            }
        }
        out.push('\n');
    }
    std::fs::write(file, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_sends_by_domain_path_and_security() {
        let url = "https://www.exemplo.com/loja/item";
        set_from_header(url, "a=1; Path=/; HttpOnly");
        set_from_header(url, "b=2; Domain=exemplo.com; Path=/loja; Secure");
        set_from_header(url, "c=3; Domain=outro.com");
        set_from_header(url, "d=4; Domain=com");
        assert_eq!(header_for(url).as_deref(), Some("b=2; a=1"));
        assert_eq!(for_scripts(url), "b=2");
        assert_eq!(header_for("https://exemplo.com/"), None);
        assert_eq!(
            header_for("https://m.exemplo.com/loja").as_deref(),
            Some("b=2")
        );
        assert_eq!(header_for("http://m.exemplo.com/loja"), None);
        assert_eq!(header_for("https://m.exemplo.com/lojas"), None);
        // A script cannot touch what is hidden from it.
        set_from_script(url, "a=9; Path=/");
        assert!(header_for(url).unwrap().contains("a=1"));
        set_from_header(url, "a=; Path=/; Max-Age=0");
        assert_eq!(header_for(url).as_deref(), Some("b=2"));

        let file = std::env::temp_dir().join(format!("lite-cookies-{}", std::process::id()));
        set_from_header("https://fica.com/", "k=v; Max-Age=1000");
        save(&file).unwrap();
        jar().clear();
        load(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(header_for("https://fica.com/x").as_deref(), Some("k=v"));
        assert_eq!(header_for(url), None);
    }

    #[test]
    fn dates() {
        assert_eq!(
            parse_date("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(1_445_412_480)
        );
        assert_eq!(parse_date("Thu, 01-Jan-1970 00:00:01 GMT"), Some(1));
        assert_eq!(parse_date("nunca"), None);
    }

    #[test]
    fn suffixes() {
        assert!(is_public_suffix("com") && is_public_suffix("com.br"));
        assert!(!is_public_suffix("uol.com.br") && !is_public_suffix("exemplo.com"));
    }
}
