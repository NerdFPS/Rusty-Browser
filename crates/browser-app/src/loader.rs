//! Images on a small pool of threads, addresses, and files for the user.

use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use lite_common::ResourceKey;
use paint::image::ImageRequest;
use session::Output;

const IMAGE_THREADS: usize = 4;

/// What the other threads tell the window.
pub enum AppEvent {
    /// From the tab with this number.
    Tab(u64, Output),
    /// An image arrived, or will not.
    Image(ResourceKey),
}

pub struct Images {
    queue: Sender<ImageRequest>,
}

impl Images {
    pub fn start(send: impl Fn(AppEvent) + Clone + Send + 'static) -> std::io::Result<Self> {
        let (queue, rx) = channel::<ImageRequest>();
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..IMAGE_THREADS {
            let rx = Arc::clone(&rx);
            let send = send.clone();
            thread::Builder::new()
                .name(format!("image-loader-{i}"))
                .spawn(move || {
                    while let Some(request) = next(&rx) {
                        let work = AssertUnwindSafe(|| paint::image::fulfil(&request));
                        // A broken image is only not shown.
                        let _ = catch_unwind(work);
                        send(AppEvent::Image(request.key));
                    }
                })?;
        }
        Ok(Self { queue })
    }

    /// Start loading every image that was missed. Returns how many.
    pub fn request(&self) -> usize {
        let all = paint::image::take_requests();
        let n = all.len();
        for request in all {
            // Fails only if the threads are gone, i.e. on shutdown.
            let _ = self.queue.send(request);
        }
        n
    }
}

fn next(rx: &Mutex<Receiver<ImageRequest>>) -> Option<ImageRequest> {
    rx.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .recv()
        .ok()
}

/// Turn what the user typed into something loadable: a URL, an existing
/// local file (with forward slashes, so relative links resolve), or a search.
pub fn normalize_address(input: &str) -> String {
    let input = input.trim();
    if net::is_url(input) || input.is_empty() || input.starts_with("about:") {
        return input.to_string();
    }
    let path = input.strip_prefix("file:///").unwrap_or(input);
    if let Ok(full) = std::path::absolute(path) {
        if full.is_file() {
            return full.to_string_lossy().replace('\\', "/");
        }
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or("");
    let name = host.split(':').next().unwrap_or("");
    if name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok() {
        return format!("http://{input}");
    }
    let is_address = name.contains('.')
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !input.contains(char::is_whitespace);
    if is_address {
        return format!("https://{input}");
    }
    let mut query = String::new();
    for b in input.bytes() {
        match b {
            b' ' => query.push('+'),
            b if b.is_ascii_alphanumeric() => query.push(b.into()),
            b => query.push_str(&format!("%{b:02X}")),
        }
    }
    format!("https://html.duckduckgo.com/html/?q={query}")
}

/// Folder of the cookies and of what pages store.
pub fn profile() -> Option<PathBuf> {
    let base = match std::env::var_os("APPDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    let (dir, old) = (base.join("rusty-browser"), base.join("rust-lite-browser"));
    if !dir.exists() && old.is_dir() {
        // The name the browser had before. If it stays there, start afresh.
        let _ = std::fs::rename(old, &dir);
    }
    Some(dir)
}

pub fn downloads() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    let dir = home.map(|h| PathBuf::from(h).join("Downloads"));
    dir.filter(|d| d.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Write a new file, with another name if there is one with this.
pub fn save_new(dir: &Path, name: &str, body: &[u8]) -> std::io::Result<PathBuf> {
    let (stem, end) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    for i in 0..1000 {
        let name = match i {
            0 => name.to_string(),
            i => format!("{stem} ({i}){end}"),
        };
        let path = dir.join(name);
        match std::fs::File::create_new(&path) {
            Ok(mut f) => {
                f.write_all(body)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(normalize_address(" example.com "), "https://example.com");
        assert_eq!(normalize_address("http://a/b"), "http://a/b");
        assert_eq!(normalize_address("localhost:80/a"), "http://localhost:80/a");
        assert!(normalize_address("Cargo.toml").ends_with("/browser-app/Cargo.toml"));
        assert_eq!(
            normalize_address("pão e c++"),
            "https://html.duckduckgo.com/html/?q=p%C3%A3o+e+c%2B%2B"
        );
    }

    #[test]
    fn downloads_never_replace_a_file() {
        let dir = std::env::temp_dir().join(format!("lite-down-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = save_new(&dir, "a.txt", b"1").unwrap();
        let b = save_new(&dir, "a.txt", b"2").unwrap();
        assert!(b.ends_with("a (1).txt"));
        assert_eq!(std::fs::read(a).unwrap(), b"1");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
