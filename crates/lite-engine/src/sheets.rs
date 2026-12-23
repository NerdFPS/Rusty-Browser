//! Which style sheets a page has, and loading them.

use crate::Page;
use core_dom::document::Id;
use css_style::css;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    /// Text of a `<style>`.
    Inline(String),
    /// Text of a sheet made by scripts, often shared by many shadow trees.
    Made(Rc<str>),
    /// Address of a linked or imported sheet.
    External(String),
}

/// How many sheets may import each other in a row.
const MAX_IMPORTS: u32 = 5;

/// The sheets of the document (`ROOT`) or of a shadow root.
pub(crate) fn sources(page: &Page, root: Id) -> Vec<Source> {
    let d = &page.document;
    let (w, h) = page.viewport;
    let mut out = Vec::new();
    for n in d.descendants(root) {
        let tag = d.tag(n);
        if !matches!(tag, "style" | "link") {
            continue;
        }
        let media = d.attr(n, "media").unwrap_or("");
        if !css::media_matches(media, w, h) {
            continue;
        }
        if tag == "link" {
            let rel = d.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
            let has = |word| rel.split_ascii_whitespace().any(|r| r == word);
            let usable = has("stylesheet") && !has("alternate") && d.attr(n, "disabled").is_none();
            if let Some(href) = d.attr(n, "href").filter(|h| usable && !h.is_empty()) {
                out.push(Source::External(page.resolve(href)));
            }
            continue;
        }
        let mut text = d.text_content(n);
        if let Some(more) = page.added_rules.get(&n) {
            text.push('\n');
            text.push_str(more);
        }
        if text.contains("@import") {
            for url in css::imports(&text, w, h) {
                out.push(Source::External(page.resolve(&url)));
            }
        }
        out.push(Source::Inline(text));
    }
    let adopted = page.adopted.get(&root).into_iter().flatten();
    out.extend(adopted.filter_map(|s| page.made.get(s).cloned().map(Source::Made)));
    out
}

/// Text of an external sheet, with the ones it imports before it, and with
/// addresses that do not depend on where it was.
pub fn load(
    url: &str,
    viewport: (u32, u32),
    fetch: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut out = String::new();
    append(url, viewport, fetch, 0, &mut out).then_some(out)
}

fn append(
    url: &str,
    viewport: (u32, u32),
    fetch: &dyn Fn(&str) -> Option<String>,
    depth: u32,
    out: &mut String,
) -> bool {
    let Some(text) = fetch(url) else {
        return false;
    };
    if depth < MAX_IMPORTS && text.contains("@import") {
        for import in css::imports(&text, viewport.0, viewport.1) {
            let import = paint::image::resolve_url_pub(&import, url);
            append(&import, viewport, fetch, depth + 1, out);
            out.push('\n');
        }
    }
    absolute_urls(&text, url, out);
    true
}

/// Copy a sheet, resolving each `url(...)` against its own address.
fn absolute_urls(text: &str, base: &str, out: &mut String) {
    let mut rest = text;
    while let Some(i) = rest.find("url(") {
        let (before, after) = rest.split_at(i + 4);
        out.push_str(before);
        let inner = after.trim_start();
        let quote = inner.chars().next().filter(|c| matches!(c, '"' | '\''));
        let (address, tail) = match quote {
            Some(q) => match inner[1..].find(q) {
                Some(end) => (&inner[1..=end], &inner[end + 2..]),
                None => (inner, ""),
            },
            None => {
                let end = inner.find(')').unwrap_or(inner.len());
                (inner[..end].trim_end(), &inner[end..])
            }
        };
        let own = address.is_empty() || address.starts_with(['#']) || address.starts_with("data:");
        let q = quote.unwrap_or('"');
        out.push(q);
        if own {
            out.push_str(address);
        } else {
            out.push_str(&paint::image::resolve_url_pub(address, base));
        }
        out.push(q);
        rest = tail;
    }
    out.push_str(rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_come_first_and_addresses_become_absolute() {
        let fetch = |url: &str| -> Option<String> {
            Some(match url {
                "http://a/css/x.css" => "@import 'b/y.css'; p{background:url(../i.png)}".into(),
                "http://a/css/b/y.css" => "q{background:url( 'j.png' )}".into(),
                _ => return None,
            })
        };
        let css = load("http://a/css/x.css", (800, 600), &fetch).unwrap();
        let (y, x) = (css.find("j.png").unwrap(), css.find("i.png").unwrap());
        assert!(y < x);
        assert!(css.contains("url('http://a/css/b/j.png' )"), "{css}");
        assert!(css.contains("url(\"http://a/i.png\")"), "{css}");
        assert!(load("http://a/none.css", (1, 1), &fetch).is_none());
    }
}
