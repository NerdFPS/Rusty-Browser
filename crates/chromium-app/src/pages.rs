//! Pages made by the browser itself.

use std::fmt::Write as _;

use crate::store::Store;

/// Most lines of the history that are shown.
const MOST: usize = 500;

/// Titles and addresses come from the web: nothing in them is markup.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const STYLE: &str = "<meta charset=utf-8><meta http-equiv=Content-Security-Policy \
    content=\"default-src 'none'; style-src 'unsafe-inline'\"><style>\
    :root{color-scheme:light dark}body{font:15px 'Segoe UI',sans-serif;max-width:860px;\
    margin:32px auto;padding:0 16px}h1{font-size:22px}a{text-decoration:none;color:inherit}\
    li{list-style:none;padding:7px 10px;border-radius:8px;overflow:hidden;white-space:nowrap;\
    text-overflow:ellipsis}li:hover{background:#8883}ul{padding:0}small{opacity:.6}\
    .b{border:1px solid #8888;border-radius:16px;padding:6px 16px}</style>";

pub fn history(store: &Store) -> String {
    let mut out = format!(
        "<!doctype html><title>Histórico</title>{STYLE}<h1>Histórico</h1>\
         <a class=b href='rusty://clear-history'>Limpar histórico</a><ul>"
    );
    for p in store.history().take(MOST) {
        let (url, title) = (escape(&p.url), escape(&p.title));
        let _ = write!(
            out,
            "<li><a href=\"{url}\">{title} <small>{url}</small></a></li>"
        );
    }
    out.push_str("</ul>");
    out
}

pub fn problem(message: &str) -> String {
    let message = escape(message);
    format!("<!doctype html><title>Problema</title>{STYLE}<h1>Não deu para abrir</h1><p>{message}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn markup_is_shown_as_text() {
        assert_eq!(
            super::escape("<a href='x'>&\""),
            "&lt;a href=&#39;x&#39;&gt;&amp;&quot;"
        );
    }
}
