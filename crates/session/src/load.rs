//! Getting a page and its style sheets, away from the thread of the tab.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use core_dom::document::Document;
use lite_engine::{load_sheet, Page};
use net::{Purpose, Request, Response};

use crate::engine::load_text;
use crate::host::Navigation;

/// Sheets loaded at the same time.
const SHEETS: usize = 6;

pub struct Loaded {
    pub url: String,
    pub document: Document,
    pub sheets: HashMap<String, Option<String>>,
}

pub enum Arrived {
    Page(Box<Loaded>),
    File {
        name: String,
        body: Arc<[u8]>,
    },
    /// The server has nothing to show: the page stays.
    Nothing,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

pub(crate) fn load(to: &Navigation, page: &str, viewport: (u32, u32)) -> Arrived {
    match get(to, page) {
        Ok(Got::Html(html, url)) => Arrived::Page(Box::new(prepare(&html, url, viewport))),
        Ok(Got::File(name, body)) => Arrived::File { name, body },
        Ok(Got::Nothing) => Arrived::Nothing,
        Err(e) => {
            let url = to.url.clone();
            let html = error_page(&url, &format!("{e:#}"));
            Arrived::Page(Box::new(prepare(&html, url, viewport)))
        }
    }
}

pub(crate) fn error_page(url: &str, message: &str) -> String {
    format!(
        "<title>Erro</title><body style=\"font-family:sans-serif;max-width:600px;margin:60px auto\">\
         <h1>Não foi possível abrir a página</h1><p>{}</p><p>{}</p>",
        escape(url),
        escape(message)
    )
}

fn prepare(html: &str, url: String, viewport: (u32, u32)) -> Loaded {
    let mut page = Page::from_html(html, &url, viewport);
    let mut missing = page.missing_sheets();
    while !missing.is_empty() {
        let rest = missing.split_off(missing.len().min(SHEETS));
        let loaded: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = missing
                .iter()
                .map(|u| s.spawn(|| load_sheet(u, viewport, &|u| load_text(u, &url))))
                .collect();
            jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
        });
        page.sheets.extend(missing.into_iter().zip(loaded));
        missing = rest;
    }
    Loaded {
        url,
        document: page.document,
        sheets: page.sheets,
    }
}

enum Got {
    Html(String, String),
    File(String, Arc<[u8]>),
    Nothing,
}

fn image_page(url: &str) -> String {
    format!(
        "<title>{0}</title><body style=\"margin:0;background:#222;text-align:center\">\
         <img src=\"{0}\" style=\"max-width:100%\">",
        escape(url)
    )
}

fn text_page(text: &str) -> String {
    format!(
        "<body><pre style=\"white-space:pre-wrap;overflow-wrap:anywhere\">{}</pre>",
        escape(text)
    )
}

fn get(to: &Navigation, page: &str) -> anyhow::Result<Got> {
    if to.url.is_empty() || to.url == "about:blank" {
        return Ok(Got::Html(String::new(), "about:blank".into()));
    }
    if !net::is_url(&to.url) {
        return local(&to.url);
    }
    let mut request = Request::get(
        &to.url,
        Purpose::Navigate,
        to.by_page.then_some(page).filter(|p| net::is_url(p)),
    );
    if let Some((body, kind)) = &to.body {
        request.method = "POST";
        request.headers = vec![("Content-Type".into(), kind.clone())];
        request.body = Some(body.clone());
    }
    let r = net::send(&request)?;
    if matches!(r.status, 204 | 205) {
        return Ok(Got::Nothing);
    }
    Ok(show(&r))
}

fn show(r: &Response) -> Got {
    let kind = r.header("content-type").unwrap_or("");
    let kind = kind
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let disposition = r.header("content-disposition").unwrap_or("");
    let attached = disposition
        .trim()
        .to_ascii_lowercase()
        .starts_with("attachment");
    let page = |html: String| Got::Html(html, r.url.clone());
    match &*kind {
        _ if attached => Got::File(file_name(&r.url, disposition), Arc::clone(&r.body)),
        "text/html" | "application/xhtml+xml" => page(r.text(true)),
        "" => {
            let text = r.text(true);
            if text.trim_start().starts_with('<') {
                page(text)
            } else {
                page(text_page(&text))
            }
        }
        k if k.starts_with("image/") => page(image_page(&r.url)),
        k if k.starts_with("text/")
            || k.ends_with("json")
            || k.ends_with("xml")
            || k.ends_with("javascript") =>
        {
            page(text_page(&r.text(false)))
        }
        // An error is not a file.
        _ if !r.ok() => page(error_page(
            &r.url,
            &format!("O servidor respondeu {}.", r.status),
        )),
        _ => Got::File(file_name(&r.url, disposition), Arc::clone(&r.body)),
    }
}

fn local(url: &str) -> anyhow::Result<Got> {
    let path = url.split(['#', '?']).next().unwrap_or(url);
    let kind = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    let kind = kind.to_ascii_lowercase();
    let html = match &*kind {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" => {
            std::fs::metadata(path)?;
            image_page(path)
        }
        "txt" | "json" | "md" | "css" | "js" | "log" | "csv" | "rs" | "toml" => {
            text_page(&net::read_file(path)?)
        }
        _ => net::read_file(path)?,
    };
    Ok(Got::Html(html, url.to_string()))
}

/// A name for a file that is safe to create in a folder.
fn file_name(url: &str, disposition: &str) -> String {
    let given = disposition.split(';').find_map(|p| {
        let (name, value) = p.split_once('=')?;
        let value = value.trim().trim_matches('"');
        match name.trim().to_ascii_lowercase().as_str() {
            "filename" => Some(value.to_string()),
            _ => None,
        }
    });
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or("").to_string();
    let name: String = given
        .unwrap_or(last)
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c))
        .take(120)
        .collect();
    let name = name.trim_matches(['.', ' ']);
    // Names of devices, on Windows.
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
    match name {
        "" => "arquivo".into(),
        n if device => format!("_{n}"),
        n => n.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_stay_in_their_folder() {
        let name = |d: &str| file_name("https://a.com/x/b.zip?c=/d", d);
        assert_eq!(name("attachment"), "b.zip");
        assert_eq!(name("attachment; filename=\"../../c:d.exe\""), "cd.exe");
        assert_eq!(name("attachment; filename=\"..\""), "arquivo");
        assert_eq!(name("attachment; filename=nul.txt"), "_nul.txt");
    }
}
