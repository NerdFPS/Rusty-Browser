// Ported from Falco (MIT, github.com/poxk/Falco), file: src/image/mod.rs
//! Image loading — fetches images from HTTP URLs or decodes data: URLs,
//! caches them, and provides RGBA pixel data to the painter.
//!
//! Supported formats: PNG, JPEG, GIF (first frame), BMP, WebP.
//! Supported sources: `http://`, `https://`, `data:image/png;base64,...`,
//! and local file paths (relative to the page's base URL).

use crate::paint::ImageSource;
use bounded_cache::{
    BoundedCache, CacheConfig, CacheStats, InsertOutcome, InvalidationSink, Weigh,
};
use lite_common::{ResourceKey, ResourceKind};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Default byte budget of the global image cache (64 MiB).
pub const DEFAULT_IMAGE_CACHE_BUDGET: usize = 64 * 1024 * 1024;

/// A loaded image — RGBA pixel data + dimensions.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>, // RGBA, row-major
}

impl Weigh for Image {
    fn weight_bytes(&self) -> usize {
        self.pixels.capacity() + std::mem::size_of::<Image>()
    }
}

/// Global image cache — keyed by `ResourceKey::from_url(resolved_url)`, with a
/// hard byte budget (LRU). Prevents re-fetching/re-decoding the same image.
static IMAGE_CACHE: LazyLock<Mutex<BoundedCache<Arc<Image>>>> = LazyLock::new(|| {
    Mutex::new(BoundedCache::new(CacheConfig::lru(
        DEFAULT_IMAGE_CACHE_BUDGET,
    )))
});

fn image_cache() -> MutexGuard<'static, BoundedCache<Arc<Image>>> {
    IMAGE_CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// Base URL of the page this thread is working on.
    static BASE_URL: RefCell<Arc<str>> = RefCell::new("".into());
}

/// Set the base URL of the page being laid out on this thread.
pub fn set_base_url(url: &str) {
    BASE_URL.with(|b| *b.borrow_mut() = url.into());
}

/// See [`set_base_url`].
pub fn get_base_url() -> Arc<str> {
    BASE_URL.with(|b| Arc::clone(&b.borrow()))
}

/// Load an image from a URL or data: URI. Uses the global cache.
/// Returns `None` if the image cannot be loaded or decoded.
pub fn load_image(src: &str, base_url: &str) -> Option<Arc<Image>> {
    let resolved = resolve_url(src, base_url);
    load_resolved(ResourceKey::from_url(&resolved), &resolved, base_url).map(|(img, _)| img)
}

/// Cache lookup, then load and insert. The flag says whether the image is in
/// the cache now (`false`: larger than the whole budget).
fn load_resolved(key: ResourceKey, url: &str, page: &str) -> Option<(Arc<Image>, bool)> {
    // A hit clones only the Arc, never the pixels.
    if let Some(img) = image_cache().get(key) {
        return Some((Arc::clone(img), true));
    }
    // Load without holding the cache lock: may do network I/O.
    let image = if url.starts_with("data:") {
        load_data_url(url)
    } else if is_remote(url) {
        load_http_url(url, page)
    } else {
        load_local_file(url)
    }?;
    loader().sizes.insert(key, (image.width, image.height));
    let image = Arc::new(reduce(image));
    let outcome = image_cache().insert(key, ResourceKind::Image, Arc::clone(&image));
    Some((image, outcome != InsertOutcome::TooLarge))
}

/// Get an image from the cache, or make it and keep it there.
pub(crate) fn cached(key: ResourceKey, make: impl FnOnce() -> Option<Image>) -> Option<Arc<Image>> {
    if let Some(img) = image_cache().get(key) {
        return Some(Arc::clone(img));
    }
    let image = Arc::new(make()?);
    image_cache().insert(key, ResourceKind::Image, Arc::clone(&image));
    Some(image)
}

/// Halve a photo until it is not much larger than a screen: more pixels would
/// only take room in the cache.
fn reduce(mut image: Image) -> Image {
    const MAX_PIXELS: u64 = 3_000_000;
    while u64::from(image.width) * u64::from(image.height) > MAX_PIXELS
        && image.width.min(image.height) > 1
    {
        let (w, h) = (image.width as usize / 2, image.height as usize / 2);
        let row = image.width as usize * 4;
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let i = y * 2 * row + x * 8;
                for c in i..i + 4 {
                    let p = |i: usize| u16::from(image.pixels[i]);
                    let sum = p(c) + p(c + 4) + p(c + row) + p(c + row + 4);
                    pixels.push((sum / 4) as u8);
                }
            }
        }
        image = Image {
            width: w as u32,
            height: h as u32,
            pixels,
        };
    }
    image
}

fn is_remote(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Reference to a cached image, as stored in the display list. In deferred
/// mode a remote image is referenced without being loaded; otherwise the image
/// is loaded now and `None` means it is broken.
pub fn reference(src: &str, base_url: &str) -> Option<ImageSource> {
    let url: Arc<str> = resolve_url(src, base_url).into();
    let key = ResourceKey::from_url(&url);
    let mut l = loader();
    if l.deferred && is_remote(&url) {
        l.pages.insert(key, base_url.into());
    } else {
        drop(l);
        load_resolved(key, &url, base_url)?;
    }
    Some(ImageSource::Cached { key, url })
}

/// Natural size of an image, for layout. In deferred mode the size of a remote
/// image is unknown until it arrives (then see [`take_size_wanted`]).
pub fn natural_size(src: &str, base_url: &str) -> Option<(u32, u32)> {
    let url: Arc<str> = resolve_url(src, base_url).into();
    let key = ResourceKey::from_url(&url);
    {
        let mut l = loader();
        if let Some(size) = l.sizes.get(&key) {
            return Some(*size);
        }
        if l.deferred && is_remote(&url) {
            l.size_wanted.insert(key);
            // Not left to the painter: without a size there may be nothing
            // to paint.
            l.pages.insert(key, base_url.into());
            l.request(key, &url);
            return None;
        }
    }
    load_resolved(key, &url, base_url).map(|(img, _)| (img.width, img.height))
}

/// Whether a layout was done without the size of this image, which is known
/// now: the page needs a new layout. Answers `true` once per layout.
pub fn take_size_wanted(key: ResourceKey) -> bool {
    let mut l = loader();
    l.sizes.contains_key(&key) && l.size_wanted.remove(&key)
}

/// Pixels for painting. An evicted image is reloaded on the spot, except that
/// in deferred mode a remote one is queued (see [`take_requests`]) and `None`
/// is returned, so painting never waits for the network.
pub fn for_paint(key: ResourceKey, url: &Arc<str>) -> Option<Arc<Image>> {
    if let Some(img) = image_cache().get(key) {
        return Some(Arc::clone(img));
    }
    if is_remote(url) {
        let mut l = loader();
        if l.deferred {
            l.request(key, url);
            return None;
        }
    }
    load_resolved(key, url, &get_base_url()).map(|(img, _)| img)
}

/// A remote image that painting needs.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRequest {
    pub key: ResourceKey,
    pub url: Arc<str>,
    /// Address of the page that shows it.
    pub page: Arc<str>,
}

enum Attempt {
    InFlight,
    Loaded(Instant),
    /// Broken, or larger than the whole budget: not retried on this page.
    Failed,
}

/// An image evicted right after loading is not requested again before this,
/// so two images that cannot fit together do not reload each other forever.
const RELOAD_COOLDOWN: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Loader {
    deferred: bool,
    queue: Vec<ImageRequest>,
    attempts: HashMap<ResourceKey, Attempt>,
    /// Natural sizes of the images of this page. Outlives evictions, so a
    /// reload never changes the layout.
    sizes: HashMap<ResourceKey, (u32, u32)>,
    /// Images laid out before their size was known.
    size_wanted: HashSet<ResourceKey>,
    /// The page each image was last wanted by.
    pages: HashMap<ResourceKey, Arc<str>>,
}

impl Loader {
    fn request(&mut self, key: ResourceKey, url: &Arc<str>) {
        let wanted = match self.attempts.get(&key) {
            None => true,
            Some(Attempt::Loaded(at)) => at.elapsed() >= RELOAD_COOLDOWN,
            Some(Attempt::InFlight | Attempt::Failed) => false,
        };
        if wanted {
            self.attempts.insert(key, Attempt::InFlight);
            self.queue.push(ImageRequest {
                key,
                url: Arc::clone(url),
                page: self.pages.get(&key).cloned().unwrap_or_else(|| "".into()),
            });
        }
    }
}

static LOADER: LazyLock<Mutex<Loader>> = LazyLock::new(Mutex::default);

fn loader() -> MutexGuard<'static, Loader> {
    LOADER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Deferred mode: remote images are fetched by the application, through
/// [`take_requests`] and [`fulfil`], instead of blocking layout and paint.
pub fn set_deferred(deferred: bool) {
    loader().deferred = deferred;
}

/// Size of an image that was loaded before; `Some(None)` if it is broken.
pub fn known_size(src: &str, base_url: &str) -> Option<Option<(u32, u32)>> {
    let key = ResourceKey::from_url(&resolve_url(src, base_url));
    let l = loader();
    let failed = matches!(l.attempts.get(&key), Some(Attempt::Failed));
    match l.sizes.get(&key) {
        Some(size) => Some(Some(*size)),
        None => failed.then_some(None),
    }
}

/// Remote images wanted by layout or paint since the last call, without repeats.
pub fn take_requests() -> Vec<ImageRequest> {
    std::mem::take(&mut loader().queue)
}

/// Load a requested image into the cache (blocking: call it off the UI
/// thread). Returns whether it can be painted now.
pub fn fulfil(request: &ImageRequest) -> bool {
    let ok = matches!(
        load_resolved(request.key, &request.url, &request.page),
        Some((_, true))
    );
    let attempt = if ok {
        Attempt::Loaded(Instant::now())
    } else {
        Attempt::Failed
    };
    loader().attempts.insert(request.key, attempt);
    ok
}

/// Change the byte budget of the global image cache (shrinking evicts now).
pub fn set_image_cache_budget(bytes: usize) {
    image_cache().set_budget(bytes);
}

/// Statistics of the global image cache.
pub fn image_cache_stats() -> CacheStats {
    image_cache().stats()
}

/// Forward pending image cache events to `sink`. Returns how many were sent.
pub fn flush_image_events<S: InvalidationSink + ?Sized>(sink: &mut S) -> usize {
    image_cache().flush_to(sink)
}

/// Resolve a URL relative to a base URL.
pub fn resolve_url_pub(src: &str, base: &str) -> String {
    resolve_url(src, base)
}

/// Resolve a URL relative to a base URL.
///
/// From a remote page only `http(s)` and `data:` results are possible: anything
/// else (`file:`, `C:/…`) becomes an empty string, which loads nothing, so a
/// web page can never read local files.
fn resolve_url(src: &str, base: &str) -> String {
    if is_remote(src) || src.starts_with("data:") {
        return src.to_string();
    }
    if src.starts_with('#') {
        return format!("{}{src}", base.split('#').next().unwrap_or(base));
    }
    if is_remote(base) {
        return url::Url::parse(base)
            .and_then(|b| b.join(src))
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(String::from)
            .unwrap_or_default();
    }
    if src.starts_with('/') {
        // Absolute path — resolve against base origin.
        if let Some(scheme_end) = base.find("://") {
            if let Some(path_start) = base[scheme_end + 3..].find('/') {
                return format!("{}{}", &base[..scheme_end + 3 + path_start], src);
            }
            return format!("{}{}", base, src);
        }
        return src.to_string();
    }
    // Relative path — append to base directory.
    match base.rfind('/') {
        Some(slash) => format!("{}{}", &base[..=slash], src),
        None => src.to_string(),
    }
}

/// Undo `%XX`.
fn unescape(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(b) = bytes.get(i) {
        let hex = bytes
            .get(i + 1..i + 3)
            .filter(|_| *b == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(*b));
        i += if hex.is_some() { 3 } else { 1 };
    }
    out
}

/// Content of a `data:` URL (e.g. `data:image/png;base64,iVBORw0KGgo...`).
pub fn data_url(url: &str) -> Option<Vec<u8>> {
    let (header, data) = url.strip_prefix("data:")?.split_once(',')?;
    let data = unescape(data);
    if !header.ends_with(";base64") {
        return Some(data);
    }
    use base64::{engine::general_purpose, Engine as _};
    let clean: Vec<u8> = data
        .into_iter()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    general_purpose::STANDARD_NO_PAD.decode(clean).ok()
}

fn load_data_url(url: &str) -> Option<Image> {
    decode_image_bytes(&data_url(url)?)
}

/// Fetch an image from an HTTP/HTTPS URL.
fn load_http_url(url: &str, page: &str) -> Option<Image> {
    let page = (!page.is_empty()).then_some(page);
    let request = net::Request::get(url, net::Purpose::Resource, page);
    let response = net::send(&request).ok()?;
    decode_image_bytes(&response.body)
}

/// Load an image from a local file path.
fn load_local_file(path: &str) -> Option<Image> {
    let bytes = std::fs::read(path).ok()?;
    decode_image_bytes(&bytes)
}

/// Decode raw image bytes (PNG, JPEG, GIF, BMP) into an Image.
fn decode_image_bytes(bytes: &[u8]) -> Option<Image> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(Image {
        width: w,
        height: h,
        pixels: rgba.into_raw(),
    })
}

/// Clear the global image cache and pending requests (called on page navigation).
pub fn clear_cache() {
    image_cache().clear();
    let mut l = loader();
    l.queue.clear();
    l.attempts.clear();
    l.sizes.clear();
    l.size_wanted.clear();
    l.pages.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_urls() {
        assert_eq!(
            resolve_url("/foo", "https://example.com/bar"),
            "https://example.com/foo"
        );
        assert_eq!(
            resolve_url("img.png", "https://example.com/page.html"),
            "https://example.com/img.png"
        );
        assert_eq!(
            resolve_url("https://other.com/x", "https://example.com"),
            "https://other.com/x"
        );
        assert_eq!(
            resolve_url("#anchor", "https://example.com/a#b"),
            "https://example.com/a#anchor"
        );
    }

    #[test]
    fn resolves_like_a_browser_and_never_to_local_files() {
        let base = "https://example.com/a/b.html?q=x/y";
        assert_eq!(
            resolve_url("//cdn.com/x.png", base),
            "https://cdn.com/x.png"
        );
        assert_eq!(resolve_url("../i.png", base), "https://example.com/i.png");
        assert_eq!(resolve_url("i.png", base), "https://example.com/a/i.png");
        assert_eq!(
            resolve_url("i.png", "https://example.com"),
            "https://example.com/i.png"
        );
        assert_eq!(resolve_url("file:///C:/secret.png", base), "");
        assert_eq!(resolve_url("C:/secret.png", base), "");
        assert_eq!(resolve_url("i.png", "C:/dir/p.html"), "C:/dir/i.png");
    }

    #[test]
    fn decodes_data_url() {
        // 1x1 PNG as base64.
        let url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==";
        let img = load_data_url(url);
        assert!(img.is_some());
        let img = img.unwrap();
        assert_eq!(img.width, 1);
        assert_eq!(img.height, 1);
        assert_eq!(img.pixels.len(), 4); // RGBA
    }

    fn png_data_url(width: u32, shade: u8) -> String {
        use base64::{engine::general_purpose, Engine as _};
        let img = image::RgbaImage::from_pixel(width, 10, image::Rgba([shade, 0, 0, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        format!(
            "data:image/png;base64,{}",
            general_purpose::STANDARD.encode(bytes.into_inner())
        )
    }

    // One test for everything that depends on the global budget and mode.
    #[test]
    fn budget_eviction_and_deferred_requests() {
        const BUDGET: usize = 3 * (100 * 10 * 4 + 200);
        clear_cache();
        set_image_cache_budget(BUDGET);

        let first = png_data_url(100, 0);
        for shade in 0..20 {
            assert!(load_image(&png_data_url(100, shade), "").is_some());
            assert!(image_cache_stats().used_bytes <= BUDGET);
        }
        assert!(image_cache_stats().evictions >= 17);

        // Evicted image: the display list reference still paints.
        let ImageSource::Cached { key, url } = reference(&first, "").unwrap() else {
            panic!("data: images live in the cache");
        };
        image_cache().remove(key);
        assert_eq!(for_paint(key, &url).unwrap().width, 100);

        // Larger than the budget: usable, never stored.
        assert!(load_image(&png_data_url(1000, 1), "").is_some());
        assert!(image_cache_stats().used_bytes <= BUDGET);

        // Deferred remote image: one request, no blocking load, no retry
        // after a failure.
        set_deferred(true);
        let remote = "http://127.0.0.1:1/x.png";
        let ImageSource::Cached { key, url } = reference(remote, "").unwrap() else {
            panic!("remote images live in the cache");
        };
        assert!(for_paint(key, &url).is_none());
        assert!(for_paint(key, &url).is_none());
        let requests = take_requests();
        assert_eq!(requests.len(), 1);
        assert!(!fulfil(&requests[0]));
        assert!(for_paint(key, &url).is_none());
        assert!(take_requests().is_empty());

        set_deferred(false);
        set_image_cache_budget(DEFAULT_IMAGE_CACHE_BUDGET);
        clear_cache();
    }
}
