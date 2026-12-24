//! From what the user types to an address.

/// An address, a file of this computer, or a search.
pub fn normalize(input: &str) -> String {
    let input = input.trim();
    let schemes = [
        "https://",
        "http://",
        "file:///",
        "about:",
        "edge://",
        "view-source:",
    ];
    if input.is_empty() || schemes.iter().any(|s| input.starts_with(s)) {
        return input.to_string();
    }
    let path = std::path::Path::new(input);
    if path.is_absolute() && path.exists() {
        return file(input);
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or("");
    let name = host.split(':').next().unwrap_or("");
    if name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok() {
        return format!("http://{input}");
    }
    let end = name.rsplit('.').next().unwrap_or("");
    let is_site = name.contains('.')
        && !name.starts_with('.')
        && end.len() >= 2
        && end.chars().all(char::is_alphabetic)
        && !input.contains(char::is_whitespace);
    if is_site {
        return format!("https://{input}");
    }
    format!("https://www.google.com/search?q={}", encode(input, b""))
}

fn file(path: &str) -> String {
    format!("file:///{}", encode(&path.replace('\\', "/"), b"/:"))
}

fn encode(text: &str, plain: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || plain.contains(&b) {
            out.push(b.into());
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_searches() {
        assert_eq!(normalize(" youtube.com "), "https://youtube.com");
        assert_eq!(normalize("localhost:80/a"), "http://localhost:80/a");
        assert_eq!(normalize("about:blank"), "about:blank");
        assert_eq!(
            normalize("javascript:alert(1)"),
            "https://www.google.com/search?q=javascript%3Aalert%281%29"
        );
        assert_eq!(normalize("1.5"), "https://www.google.com/search?q=1.5");
        assert_eq!(
            normalize("ação & x"),
            "https://www.google.com/search?q=a%C3%A7%C3%A3o%20%26%20x"
        );
        assert_eq!(file("C:\\a b\\c.html"), "file:///C:/a%20b/c.html");
    }
}
