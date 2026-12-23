//! Network: HTTP(S) requests with redirects, cookies and cache, and text
//! decoding. Started from Falco (MIT, github.com/poxk/Falco).

pub mod cache;
pub mod cookies;

use anyhow::Context;
use std::io::Read;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use url::Url;

/// Looks like a common browser: many servers refuse anything else.
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) RustLiteBrowser/0.1 Safari/537.36";

const MAX_REDIRECTS: usize = 15;

/// Largest response body accepted, compressed or not (64 MiB): an endless or
/// "zip bomb" response must not exhaust memory.
const MAX_BODY: u64 = 64 * 1024 * 1024;

/// What a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// A page that will be shown.
    Navigate,
    /// Style sheet, script or image of a page.
    Resource,
    /// Made by a script of the page.
    Script,
}

#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub url: &'a str,
    pub method: &'a str,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub purpose: Purpose,
    /// The page that asks. Its site decides whether cookies are sent.
    pub page: Option<&'a str>,
    /// Send and store cookies at all.
    pub cookies: bool,
}

impl<'a> Request<'a> {
    pub fn get(url: &'a str, purpose: Purpose, page: Option<&'a str>) -> Self {
        Self {
            url,
            method: "GET",
            headers: Vec::new(),
            body: None,
            purpose,
            page,
            cookies: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    /// After redirects: what relative links resolve against.
    pub url: String,
    pub status: u16,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Arc<[u8]>,
    /// Some of the way was through another origin than the one of the page.
    pub crossed: bool,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(n, _)| n == name);
        found.map(|(_, v)| v.as_str())
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body as text. `html`: look for the encoding in `<meta>`, too.
    pub fn text(&self, html: bool) -> String {
        decode(&self.body, self.header("content-type"), html)
    }
}

fn agent() -> &'static ureq::Agent {
    // Shared: connections are reused.
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .user_agent(USER_AGENT)
            .build()
    });
    &AGENT
}

/// Make a request and follow its redirects. An HTTP error status is not an
/// `Err`: its page may be worth showing.
pub fn send(request: &Request) -> anyhow::Result<Arc<Response>> {
    let mut url = Url::parse(request.url).context("endereço inválido")?;
    let mut method = request.method.to_ascii_uppercase();
    let mut body = request.body.clone();
    let mut headers = request.headers.clone();
    let page = request.page.and_then(|p| Url::parse(p).ok());
    let from = |url: &Url| page.as_ref().is_none_or(|p| p.origin() == url.origin());
    let cacheable =
        method == "GET" && request.headers.is_empty() && request.purpose != Purpose::Navigate;
    // Separate for each site: what one loaded says nothing to the others.
    let name = format!(
        "{} {}",
        page.as_ref()
            .map_or("", |p| site(p.host_str().unwrap_or(""))),
        request.url
    );
    if let Some(hit) = cacheable.then(|| cache::get(&name)).flatten() {
        return Ok(hit);
    }
    let mut crossed = false;
    for _ in 0..=MAX_REDIRECTS {
        anyhow::ensure!(
            matches!(url.scheme(), "http" | "https") && url.has_host(),
            "protocolo não suportado: {}",
            url.scheme()
        );
        crossed |= !from(&url);
        let same_site = page
            .as_ref()
            .is_none_or(|p| site(p.host_str().unwrap_or("")) == site(url.host_str().unwrap_or("")));
        let mut r = agent().request_url(&method, &url);
        for (n, v) in default_headers(request, page.as_ref(), &url, &method) {
            r = r.set(n, &v);
        }
        for (n, v) in &headers {
            r = r.set(n, v);
        }
        // From another site, only when the user follows a link.
        let cookies = request.cookies
            && (same_site || (request.purpose == Purpose::Navigate && method == "GET"));
        if let Some(c) = cookies.then(|| cookies::header_for(url.as_str())).flatten() {
            r = r.set("Cookie", &c);
        }
        let sent = match &body {
            Some(b) => r.send_bytes(b),
            None => r.call(),
        };
        let response = match sent {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(e)) => {
                anyhow::bail!(
                    "{}",
                    e.message().map_or(e.kind().to_string(), str::to_string)
                )
            }
        };
        if request.cookies && (same_site || request.purpose == Purpose::Navigate) {
            for c in response.all("set-cookie") {
                cookies::set_from_header(url.as_str(), c);
            }
        }
        let status = response.status();
        if let (301 | 302 | 303 | 307 | 308, Some(to)) = (status, response.header("location")) {
            let mut next = url.join(to).context("redirecionamento inválido")?;
            if next.fragment().is_none() {
                next.set_fragment(url.fragment());
            }
            if next.origin() != url.origin() {
                // Meant for the first server only.
                headers.retain(|(n, _)| !n.eq_ignore_ascii_case("authorization"));
            }
            if status == 303 || (status < 303 && method == "POST") {
                method = "GET".into();
                body = None;
            }
            url = next;
            continue;
        }
        let headers = response
            .headers_names()
            .into_iter()
            .map(|n| {
                let all = response.all(&n).join(", ");
                (n.to_ascii_lowercase(), all)
            })
            .collect();
        let mut bytes = read_limited(response.into_reader())?;
        // Files sent as they are, compressed (`.svgz`).
        if bytes.starts_with(&[0x1f, 0x8b]) && url.path().ends_with(".svgz") {
            bytes = read_limited(flate2::read::GzDecoder::new(&bytes[..]))?;
        }
        let response = Arc::new(Response {
            url: url.into(),
            status,
            headers,
            body: bytes.into(),
            crossed,
        });
        if cacheable && response.ok() {
            cache::put(&name, Arc::clone(&response));
        }
        return Ok(response);
    }
    anyhow::bail!("redirecionamentos demais")
}

fn default_headers(
    request: &Request,
    page: Option<&Url>,
    url: &Url,
    method: &str,
) -> Vec<(&'static str, String)> {
    let mut h = vec![("Accept-Language", "pt-BR,pt;q=0.9,en;q=0.8".to_string())];
    if request.purpose == Purpose::Navigate {
        let accept = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
        h.push(("Accept", accept.into()));
        h.push(("Upgrade-Insecure-Requests", "1".into()));
        h.push(("Sec-Fetch-Mode", "navigate".into()));
        h.push(("Sec-Fetch-Dest", "document".into()));
    } else {
        h.push(("Accept", "*/*".into()));
    }
    let Some(page) = page.filter(|p| matches!(p.scheme(), "http" | "https")) else {
        return h;
    };
    let origin = page.origin().ascii_serialization();
    let same = page.origin() == url.origin();
    // Other sites only learn which site it was.
    if page.scheme() == "http" || url.scheme() == "https" {
        let mut full = page.clone();
        full.set_fragment(None);
        let _ = full.set_username("");
        let _ = full.set_password(None);
        h.push((
            "Referer",
            if same {
                full.into()
            } else {
                format!("{origin}/")
            },
        ));
    }
    let script = request.purpose == Purpose::Script;
    if (script && !same) || !matches!(method, "GET" | "HEAD") {
        h.push(("Origin", origin));
    }
    h
}

/// The part of a host name that one owner has: `a.b.com.br` is `b.com.br`.
pub fn site(host: &str) -> &str {
    if host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[') {
        return host;
    }
    let mut dots = host.rmatch_indices('.').map(|(i, _)| i);
    let (_, second, third) = (dots.next(), dots.next(), dots.next());
    let short = second.map_or(host, |i| &host[i + 1..]);
    // A two-letter country often has a level of its own.
    let country = short
        .split_once('.')
        .is_some_and(|(name, top)| top.len() == 2 && name.len() <= 3);
    if country && second.is_some() {
        third.map_or(host, |i| &host[i + 1..])
    } else {
        short
    }
}

/// This computer: as safe as an encrypted connection.
fn is_local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]") || host.ends_with(".localhost")
}

/// Text of a style sheet, script or drawing; `None` if there is none.
pub fn fetch_text(url: &str, page: &str) -> Option<String> {
    let r = send(&Request::get(url, Purpose::Resource, Some(page))).ok()?;
    r.ok().then(|| r.text(false))
}

/// Text in the encoding that it says it has, or else that it seems to have.
pub fn decode(bytes: &[u8], content_type: Option<&str>, html: bool) -> String {
    fn label(text: &str) -> Option<&'static encoding_rs::Encoding> {
        let lower = text.to_ascii_lowercase();
        let rest = lower
            .split_once("charset")?
            .1
            .trim_start()
            .strip_prefix('=')?;
        let name = rest
            .trim_start()
            .trim_start_matches(['"', '\''])
            .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '>' | '/'))
            .next()?;
        encoding_rs::Encoding::for_label(name.as_bytes())
    }
    let head = || {
        let start = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).into_owned();
        // A page cannot say in one-byte characters that it is not in them.
        label(&start).map(|e| e.output_encoding())
    };
    let known = encoding_rs::Encoding::for_bom(bytes)
        .map(|(e, _)| e)
        .or_else(|| label(content_type?))
        .or_else(|| html.then(head).flatten());
    let encoding = known.unwrap_or_else(|| {
        if std::str::from_utf8(bytes).is_ok() {
            encoding_rs::UTF_8
        } else {
            encoding_rs::WINDOWS_1252
        }
    });
    encoding.decode(bytes).0.into_owned()
}

/// Read a local text file.
pub fn read_file(path: &str) -> anyhow::Result<String> {
    Ok(decode(&std::fs::read(path)?, None, true))
}

fn read_limited(reader: impl Read) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_BODY + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_BODY,
        "resposta com mais de {MAX_BODY} bytes"
    );
    Ok(bytes)
}

/// Decide whether `s` is the URL of something on the web.
pub fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn encodings() {
        let latin = b"<meta charset=\"iso-8859-1\">a\xe7\xe3o";
        assert!(decode(latin, None, true).ends_with("ação"));
        assert_eq!(decode("ação".as_bytes(), None, true), "ação");
        assert_eq!(decode(b"a\xe7\xe3o", None, false), "ação");
        let sjis = decode(b"\x82\xa0", Some("text/html; charset=Shift_JIS"), true);
        assert_eq!(sjis, "あ");
    }

    #[test]
    fn sites() {
        for (host, expected) in [
            ("www.exemplo.com", "exemplo.com"),
            ("a.b.uol.com.br", "uol.com.br"),
            ("exemplo.com", "exemplo.com"),
            ("localhost", "localhost"),
            ("10.0.0.1", "10.0.0.1"),
        ] {
            assert_eq!(site(host), expected);
        }
    }

    /// Answers each connection with the next response; returns the requests.
    fn serve(answers: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head += &line;
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                seen.push(head + "\n" + &String::from_utf8(body).unwrap());
                stream.write_all(answer.as_bytes()).unwrap();
            }
            seen
        });
        (base, thread)
    }

    #[test]
    fn posts_follow_redirects_with_cookies() {
        let end = "Connection: close\r\n";
        let (base, server) = serve(vec![
            format!(
                "HTTP/1.1 302 Found\r\nLocation: /fim\r\nSet-Cookie: s=1; Path=/\r\n\
                 Set-Cookie: t=2; Path=/\r\nContent-Length: 0\r\n{end}\r\n"
            ),
            format!("HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\n{end}\r\nnada"),
        ]);
        let url = format!("{base}/entrar#x");
        let r = send(&Request {
            method: "POST",
            body: Some(b"a=1".to_vec()),
            ..Request::get(&url, Purpose::Navigate, None)
        })
        .unwrap();
        assert_eq!((r.status, &*r.text(true)), (404, "nada"));
        assert_eq!(r.url, format!("{base}/fim#x"));
        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("POST /entrar ") && seen[0].ends_with("a=1"));
        assert!(seen[1].starts_with("GET /fim ") && seen[1].contains("s=1; t=2"));
    }
}
