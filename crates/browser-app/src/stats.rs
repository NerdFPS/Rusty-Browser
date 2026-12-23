//! `--stats` telemetry.

use std::time::{Duration, Instant};

use bounded_cache::CacheStats;
use incremental_render::DamageStats;
use paint::paint::FontRasterizer;

/// Frame times kept for the percentiles.
const SAMPLES: usize = 1024;

pub struct Telemetry {
    enabled: bool,
    frame_us: Vec<u32>,
    next: usize,
    last_print: Instant,
}

impl Telemetry {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            frame_us: Vec::new(),
            next: 0,
            last_print: Instant::now(),
        }
    }

    /// Record a painted frame. Prints at most once per second, and only when
    /// painting, so telemetry never wakes an idle browser.
    pub fn frame(&mut self, time: Duration, damage: DamageStats, rasterizer: &FontRasterizer) {
        if !self.enabled {
            return;
        }
        let us = u32::try_from(time.as_micros()).unwrap_or(u32::MAX);
        if self.frame_us.len() < SAMPLES {
            self.frame_us.push(us);
        } else {
            self.frame_us[self.next] = us;
            self.next = (self.next + 1) % SAMPLES;
        }
        if self.last_print.elapsed() >= Duration::from_secs(1) {
            self.print(damage, rasterizer);
        }
    }

    pub fn print(&mut self, damage: DamageStats, rasterizer: &FontRasterizer) {
        if !self.enabled {
            return;
        }
        self.last_print = Instant::now();
        eprintln!("[stats] {}", self.report(damage, rasterizer));
    }

    fn report(&self, d: DamageStats, rasterizer: &FontRasterizer) -> String {
        let mut sorted = self.frame_us.clone();
        sorted.sort_unstable();
        format!(
            "quadros: {} totais, {} parciais ({:.0}%), área repintada {:.1}% | \
             tempo p50 {:.2} ms, p99 {:.2} ms | cache imagem {} | glyph {} | rede {}",
            d.full_frames,
            d.partial_frames,
            d.partial_ratio() * 100.0,
            d.area_ratio() * 100.0,
            percentile_ms(&sorted, 50),
            percentile_ms(&sorted, 99),
            cache(paint::image::image_cache_stats()),
            cache(rasterizer.glyph_cache_stats()),
            cache(net::cache::cache_stats()),
        )
    }
}

fn percentile_ms(sorted: &[u32], p: usize) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    f64::from(sorted[(sorted.len() - 1) * p / 100]) / 1000.0
}

fn cache(s: CacheStats) -> String {
    let mib = |b: usize| b as f64 / (1024.0 * 1024.0);
    format!(
        "{:.2}/{:.0} MiB, {} itens, {} despejos",
        mib(s.used_bytes),
        mib(s.budget_bytes),
        s.entries,
        s.evictions
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles() {
        let v: Vec<u32> = (1..=100).map(|i| i * 1000).collect();
        assert_eq!(percentile_ms(&v, 50), 50.0);
        assert_eq!(percentile_ms(&v, 99), 99.0);
        assert_eq!(percentile_ms(&[], 50), 0.0);
    }
}
