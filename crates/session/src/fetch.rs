//! Requests made by scripts, with the rules about other origins.

use std::sync::Arc;

use anyhow::{bail, ensure};
use net::{Purpose, Request, Response};

use crate::host::origin;

pub(crate) struct Call {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub credentials: String,
    pub mode: String,
    /// Address of the page.
    pub page: String,
}

pub struct Answer {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Arc<[u8]>,
}

/// Only the browser says these.
fn is_forbidden(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "accept-charset",
        "accept-encoding",
        "access-control-request-headers",
        "access-control-request-method",
        "connection",
        "content-length",
        "cookie",
        "cookie2",
        "date",
        "dnt",
        "expect",
        "host",
        "keep-alive",
        "origin",
        "referer",
        "set-cookie",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "user-agent",
        "via",
    ];
    NAMES.contains(&name) || name.starts_with("proxy-") || name.starts_with("sec-")
}

/// Headers that a form could have sent, too.
fn is_simple(name: &str, value: &str) -> bool {
    match name {
        "accept" | "accept-language" | "content-language" => value.len() <= 128,
        "content-type" => {
            let kind = value.split(';').next().unwrap_or("").trim();
            [
                "application/x-www-form-urlencoded",
                "multipart/form-data",
                "text/plain",
            ]
            .iter()
            .any(|k| kind.eq_ignore_ascii_case(k))
        }
        _ => false,
    }
}

fn words(list: Option<&str>) -> impl Iterator<Item = String> + '_ {
    let all = list.unwrap_or("").split(',');
    all.map(|w| w.trim().to_ascii_lowercase())
}

/// Whether the server lets this page read the response.
fn allowed(r: &Response, page: &str, credentials: bool) -> bool {
    let is_true = r.header("access-control-allow-credentials") == Some("true");
    match r.header("access-control-allow-origin").map(str::trim) {
        Some("*") => !credentials,
        Some(o) => o == page && (is_true || !credentials),
        None => false,
    }
}

pub(crate) fn call(mut c: Call) -> anyhow::Result<Answer> {
    if let Some(bytes) = paint::image::data_url(&c.url) {
        let kind = c.url[5..].split([',', ';']).next().unwrap_or("");
        return Ok(Answer {
            status: 200,
            headers: vec![("content-type".into(), kind.into())],
            body: bytes.into(),
            url: c.url,
        });
    }
    ensure!(net::is_url(&c.url), "endereço não permitido");
    ensure!(
        !matches!(&*c.method, "CONNECT" | "TRACE" | "TRACK"),
        "método não permitido"
    );
    c.headers.retain(|(n, _)| !is_forbidden(n));
    let page = origin(&c.page);
    let cross = page != origin(&c.url);
    let credentials = match &*c.credentials {
        "include" => true,
        "omit" => false,
        _ => !cross,
    };
    ensure!(!cross || c.mode != "same-origin", "outra origem");
    let simple = matches!(&*c.method, "GET" | "HEAD" | "POST")
        && c.headers.iter().all(|(n, v)| is_simple(n, v));
    let opaque = cross && c.mode == "no-cors";
    ensure!(!opaque || simple, "requisição não permitida sem CORS");
    if cross && !simple {
        preflight(&c, &page, credentials)?;
    }
    let r = net::send(&Request {
        method: &c.method,
        headers: c.headers,
        body: c.body,
        cookies: credentials,
        ..Request::get(&c.url, Purpose::Script, Some(&c.page))
    })?;
    let cross = cross || r.crossed;
    if opaque || (cross && c.mode == "no-cors") {
        return Ok(Answer {
            status: 0,
            url: String::new(),
            headers: Vec::new(),
            body: Arc::new([]),
        });
    }
    if cross && !allowed(&r, &page, credentials) {
        bail!("bloqueado pela política de CORS: {}", c.url);
    }
    let exposed: Vec<String> = words(r.header("access-control-expose-headers")).collect();
    let visible = |n: &str| {
        let safe = [
            "cache-control",
            "content-language",
            "content-length",
            "content-type",
            "expires",
            "last-modified",
            "pragma",
        ];
        !n.starts_with("set-cookie")
            && (!cross
                || safe.contains(&n)
                || exposed.iter().any(|e| e == n || (e == "*" && !credentials)))
    };
    let headers = r.headers.iter().filter(|(n, _)| visible(n));
    Ok(Answer {
        status: r.status,
        url: r.url.split('#').next().unwrap_or("").to_string(),
        headers: headers.cloned().collect(),
        body: Arc::clone(&r.body),
    })
}

/// Ask the server whether it expects such a request from another site.
fn preflight(c: &Call, page: &str, credentials: bool) -> anyhow::Result<()> {
    let special: Vec<&str> = c
        .headers
        .iter()
        .filter(|(n, v)| !is_simple(n, v))
        .map(|(n, _)| n.as_str())
        .collect();
    let mut headers = vec![("Access-Control-Request-Method".into(), c.method.clone())];
    if !special.is_empty() {
        headers.push(("Access-Control-Request-Headers".into(), special.join(",")));
    }
    let r = net::send(&Request {
        method: "OPTIONS",
        headers,
        cookies: false,
        ..Request::get(&c.url, Purpose::Script, Some(&c.page))
    })?;
    let has = |name: &str, wanted: &str| {
        words(r.header(name)).any(|w| {
            w == wanted.to_ascii_lowercase()
                || (w == "*" && !credentials && wanted != "authorization")
        })
    };
    let method = matches!(&*c.method, "GET" | "HEAD" | "POST")
        || has("access-control-allow-methods", &c.method);
    let named = special
        .iter()
        .all(|n| has("access-control-allow-headers", n));
    ensure!(
        r.ok() && allowed(&r, page, credentials) && method && named,
        "bloqueado pela política de CORS: {}",
        c.url
    );
    Ok(())
}
