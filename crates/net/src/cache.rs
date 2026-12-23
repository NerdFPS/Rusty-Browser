//! HTTP cache: responses in memory, under a hard byte budget (LRU).

use crate::Response;
use bounded_cache::{
    BoundedCache, CacheConfig, CacheStats, InvalidationEvent, InvalidationReason, Weigh,
};
use lite_common::{ResourceKey, ResourceKind};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Default byte budget of the network cache (32 MiB).
pub const DEFAULT_BUDGET: usize = 32 * 1024 * 1024;

/// How long a response that does not say is reused.
const DEFAULT_AGE: Duration = Duration::from_secs(300);

struct Entry {
    /// Compared on lookup: keys are 64-bit non-cryptographic hashes, so a
    /// hostile page could craft a URL that collides with another site's.
    name: Box<str>,
    response: Arc<Response>,
    until: Instant,
}

impl Weigh for Entry {
    fn weight_bytes(&self) -> usize {
        let headers = &self.response.headers;
        self.response.body.len()
            + self.name.len()
            + headers
                .iter()
                .map(|(n, v)| n.len() + v.len())
                .sum::<usize>()
            + std::mem::size_of::<Entry>()
    }
}

static CACHE: LazyLock<Mutex<BoundedCache<Entry>>> =
    LazyLock::new(|| Mutex::new(BoundedCache::new(CacheConfig::lru(DEFAULT_BUDGET))));

fn lock() -> MutexGuard<'static, BoundedCache<Entry>> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Get a response (shared, no copy). `None` if there is none or it is too
/// old; an old entry is removed and reported as `InvalidationReason::Expired`.
pub fn get(name: &str) -> Option<Arc<Response>> {
    let key = ResourceKey::from_url(name);
    let mut cache = lock();
    let entry = cache.get(key).filter(|e| *e.name == *name)?;
    if Instant::now() >= entry.until {
        cache.invalidate(key, InvalidationReason::Expired);
        return None;
    }
    Some(Arc::clone(&entry.response))
}

/// Store a response for as long as its headers allow.
pub fn put(name: &str, response: Arc<Response>) {
    let Some(age) = lifetime(response.header("cache-control")) else {
        return;
    };
    let entry = Entry {
        name: name.into(),
        response,
        until: Instant::now() + age,
    };
    lock().insert(ResourceKey::from_url(name), ResourceKind::Network, entry);
}

/// How long `Cache-Control` allows reusing a response without asking again.
fn lifetime(cache_control: Option<&str>) -> Option<Duration> {
    let Some(cc) = cache_control.map(str::to_ascii_lowercase) else {
        return Some(DEFAULT_AGE);
    };
    let mut parts = cc.split(',').map(str::trim);
    if parts.clone().any(|p| p == "no-store" || p == "no-cache") {
        return None;
    }
    let seconds = parts.find_map(|p| p.strip_prefix("max-age="));
    match seconds.and_then(|s| s.parse::<u64>().ok()) {
        // A year is as good as forever, and cannot overflow.
        Some(s) => Some(Duration::from_secs(s.min(31_536_000))),
        None => Some(DEFAULT_AGE),
    }
}

/// Clear the entire cache.
pub fn clear() {
    lock().clear();
}

/// Statistics of the network cache.
pub fn cache_stats() -> CacheStats {
    lock().stats()
}

/// Change the byte budget (shrinking evicts immediately).
pub fn set_budget(bytes: usize) {
    lock().set_budget(bytes);
}

/// Take the pending invalidation events (evicted / reloaded / expired).
pub fn drain_events() -> Vec<InvalidationEvent> {
    lock().drain_events().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(size: usize, cache_control: &str) -> Arc<Response> {
        Arc::new(Response {
            url: String::new(),
            status: 200,
            headers: vec![("cache-control".into(), cache_control.into())],
            body: vec![b'x'; size].into(),
            crossed: false,
        })
    }

    // One test: the cache is global to the process.
    #[test]
    fn budget_expiry_and_collisions() {
        set_budget(10_000);
        for i in 0..100 {
            put(&format!("https://e.com/{i}"), response(1000, ""));
            assert!(cache_stats().used_bytes <= 10_000);
        }
        let s = cache_stats();
        assert!(s.entries < 100 && s.evictions > 0);
        assert_eq!(get("https://e.com/99").unwrap().body.len(), 1000);
        set_budget(DEFAULT_BUDGET);
        clear();
        drain_events();

        put("https://e.com/x", response(3, "max-age=0"));
        assert!(get("https://e.com/x").is_none());
        let key = ResourceKey::from_url("https://e.com/x");
        assert!(drain_events()
            .iter()
            .any(|e| e.reason == InvalidationReason::Expired && e.key == key));

        put("https://a.com/", response(1, "private"));
        let key = ResourceKey::from_url("https://a.com/");
        let mut entry = lock().remove(key).unwrap();
        entry.name = "https://evil.com/".into();
        lock().insert(key, ResourceKind::Network, entry);
        assert!(get("https://a.com/").is_none());

        put("https://b.com/", response(1, "private, No-Store"));
        assert!(get("https://b.com/").is_none());
        clear();
        drain_events();
    }

    #[test]
    fn lifetimes() {
        assert_eq!(lifetime(None), Some(DEFAULT_AGE));
        assert_eq!(
            lifetime(Some("public, max-age=60")),
            Some(Duration::from_secs(60))
        );
        assert_eq!(lifetime(Some("no-cache")), None);
    }
}
