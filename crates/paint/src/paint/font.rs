//! System fonts: found by CSS family, read from disk on first use, and
//! rasterized through a bounded glyph cache.

use ab_glyph::{Font, FontVec, ScaleFont};
use bounded_cache::{BoundedCache, CacheConfig, CacheStats, Weigh};
use lite_common::{ResourceKey, ResourceKind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// Default byte budget of the glyph cache (8 MiB).
pub const DEFAULT_GLYPH_CACHE_BUDGET: usize = 8 * 1024 * 1024;

struct Family {
    /// CSS names, in lower case.
    names: &'static [&'static str],
    /// Files of the regular, bold, italic and bold italic faces, best first.
    files: [&'static [&'static str]; 4],
}

/// The first one is used when nothing else is known.
static FAMILIES: &[Family] = &[
    Family {
        names: &[
            "sans-serif",
            "arial",
            "helvetica",
            "helvetica neue",
            "liberation sans",
        ],
        files: [
            &[
                "arial.ttf",
                "Arial.ttf",
                "LiberationSans-Regular.ttf",
                "DejaVuSans.ttf",
                "Helvetica.ttc",
                "tahoma.ttf",
            ],
            &[
                "arialbd.ttf",
                "Arial Bold.ttf",
                "LiberationSans-Bold.ttf",
                "DejaVuSans-Bold.ttf",
            ],
            &[
                "ariali.ttf",
                "Arial Italic.ttf",
                "LiberationSans-Italic.ttf",
                "DejaVuSans-Oblique.ttf",
            ],
            &[
                "arialbi.ttf",
                "Arial Bold Italic.ttf",
                "LiberationSans-BoldItalic.ttf",
                "DejaVuSans-BoldOblique.ttf",
            ],
        ],
    },
    Family {
        names: &[
            "monospace",
            "ui-monospace",
            "consolas",
            "menlo",
            "monaco",
            "sfmono-regular",
            "sf mono",
            "cascadia code",
            "cascadia mono",
            "fira code",
            "jetbrains mono",
        ],
        files: [
            &[
                "consola.ttf",
                "Menlo.ttc",
                "LiberationMono-Regular.ttf",
                "DejaVuSansMono.ttf",
                "cour.ttf",
            ],
            &[
                "consolab.ttf",
                "LiberationMono-Bold.ttf",
                "DejaVuSansMono-Bold.ttf",
                "courbd.ttf",
            ],
            &[
                "consolai.ttf",
                "LiberationMono-Italic.ttf",
                "DejaVuSansMono-Oblique.ttf",
                "couri.ttf",
            ],
            &[
                "consolaz.ttf",
                "LiberationMono-BoldItalic.ttf",
                "DejaVuSansMono-BoldOblique.ttf",
                "courbi.ttf",
            ],
        ],
    },
    Family {
        names: &[
            "serif",
            "times new roman",
            "times",
            "ui-serif",
            "liberation serif",
        ],
        files: [
            &[
                "times.ttf",
                "Times New Roman.ttf",
                "LiberationSerif-Regular.ttf",
                "DejaVuSerif.ttf",
            ],
            &[
                "timesbd.ttf",
                "Times New Roman Bold.ttf",
                "LiberationSerif-Bold.ttf",
                "DejaVuSerif-Bold.ttf",
            ],
            &[
                "timesi.ttf",
                "Times New Roman Italic.ttf",
                "LiberationSerif-Italic.ttf",
            ],
            &[
                "timesbi.ttf",
                "Times New Roman Bold Italic.ttf",
                "LiberationSerif-BoldItalic.ttf",
            ],
        ],
    },
    Family {
        names: &[
            "system-ui",
            "ui-sans-serif",
            "segoe ui",
            "segoe ui web (west european)",
            "-apple-system",
            "blinkmacsystemfont",
        ],
        files: [
            &["segoeui.ttf"],
            &["segoeuib.ttf"],
            &["segoeuii.ttf"],
            &["segoeuiz.ttf"],
        ],
    },
    Family {
        names: &["courier new", "courier"],
        files: [
            &["cour.ttf"],
            &["courbd.ttf"],
            &["couri.ttf"],
            &["courbi.ttf"],
        ],
    },
    Family {
        names: &["verdana", "geneva", "dejavu sans"],
        files: [
            &["verdana.ttf", "Verdana.ttf"],
            &["verdanab.ttf"],
            &["verdanai.ttf"],
            &["verdanaz.ttf"],
        ],
    },
    Family {
        names: &["georgia"],
        files: [
            &["georgia.ttf", "Georgia.ttf"],
            &["georgiab.ttf"],
            &["georgiai.ttf"],
            &["georgiaz.ttf"],
        ],
    },
    Family {
        names: &["tahoma"],
        files: [&["tahoma.ttf", "Tahoma.ttf"], &["tahomabd.ttf"], &[], &[]],
    },
    Family {
        names: &["trebuchet ms"],
        files: [
            &["trebuc.ttf"],
            &["trebucbd.ttf"],
            &["trebucit.ttf"],
            &["trebucbi.ttf"],
        ],
    },
    Family {
        names: &["calibri"],
        files: [
            &["calibri.ttf"],
            &["calibrib.ttf"],
            &["calibrii.ttf"],
            &["calibriz.ttf"],
        ],
    },
    Family {
        names: &["cambria"],
        files: [
            &["cambria.ttc"],
            &["cambriab.ttf"],
            &["cambriai.ttf"],
            &["cambriaz.ttf"],
        ],
    },
    Family {
        names: &["impact"],
        files: [&["impact.ttf", "Impact.ttf"], &[], &[], &[]],
    },
    Family {
        names: &["comic sans ms", "cursive"],
        files: [
            &["comic.ttf"],
            &["comicbd.ttf"],
            &["comici.ttf"],
            &["comicz.ttf"],
        ],
    },
];

/// Fonts for characters the chosen one lacks: `(first, last, file)`.
static FALLBACKS: &[(u32, u32, &str)] = &[
    (0x0E00, 0x0EFF, "LeelawUI.ttf"),
    (0x0900, 0x0DFF, "Nirmala.ttc"),
    (0x1100, 0x11FF, "malgun.ttf"),
    (0x2000, 0x2BFF, "seguisym.ttf"),
    (0x3000, 0x30FF, "YuGothM.ttc"),
    (0x3130, 0x318F, "malgun.ttf"),
    (0x3400, 0x9FFF, "msyh.ttc"),
    (0x3400, 0x9FFF, "YuGothM.ttc"),
    (0xAC00, 0xD7AF, "malgun.ttf"),
    (0xF900, 0xFFEF, "msyh.ttc"),
    (0x1F000, 0x1FAFF, "seguiemj.ttf"),
    (0, 0x10_FFFF, "segoeui.ttf"),
    (0, 0x10_FFFF, "seguisym.ttf"),
    (0, 0x10_FFFF, "seguiemj.ttf"),
    (0, 0x10_FFFF, "DejaVuSans.ttf"),
    (0, 0x10_FFFF, "Arial Unicode.ttf"),
    (0, 0x10_FFFF, "NotoSansCJK-Regular.ttc"),
];

const FOLDERS: &[&str] = &[
    "C:\\Windows\\Fonts",
    "/usr/share/fonts/truetype/liberation",
    "/usr/share/fonts/truetype/dejavu",
    "/usr/share/fonts/opentype/noto",
    "/usr/share/fonts/TTF",
    "/usr/share/fonts/dejavu",
    "/usr/share/fonts/liberation",
    "/System/Library/Fonts",
    "/System/Library/Fonts/Supplemental",
    "/Library/Fonts",
];

/// Font family of a run of text, chosen once from the CSS `font-family`.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
pub struct FontChoice(u8);

impl FontChoice {
    pub const SANS: Self = Self(0);
    pub const MONO: Self = Self(1);

    /// First family of the list there is a font for.
    pub fn from_family(list: &str) -> Self {
        for name in list.split(',') {
            let name = name.trim().trim_matches(['"', '\'']);
            let known = FAMILIES
                .iter()
                .position(|f| f.names.iter().any(|n| n.eq_ignore_ascii_case(name)));
            if let Some(i) = known {
                if i < 3 || find(FAMILIES[i].files[0]).is_some() {
                    return Self(i as u8);
                }
            }
        }
        Self::SANS
    }
}

fn path_of(file: &str) -> Option<PathBuf> {
    FOLDERS
        .iter()
        .map(|f| PathBuf::from(f).join(file))
        .find(|p| p.is_file())
}

fn find(files: &[&str]) -> Option<PathBuf> {
    files.iter().find_map(|f| path_of(f))
}

/// Bytes of the file of the default font, for SVG text.
pub fn default_font_data() -> Option<Vec<u8>> {
    std::fs::read(find(FAMILIES[0].files[0])?).ok()
}

/// A font file in memory.
struct Face {
    font: FontVec,
    /// Advances of U+0000..U+0100 at size 1.
    advances: [f32; 256],
    /// Styles the file does not have, drawn by distorting the regular one.
    fake_bold: bool,
    fake_italic: bool,
}

impl Face {
    fn load(path: Option<PathBuf>, fake_bold: bool, fake_italic: bool) -> Option<Self> {
        let font = FontVec::try_from_vec(std::fs::read(path?).ok()?).ok()?;
        let mut advances = [0.0; 256];
        for (c, a) in (0u8..=255).zip(advances.iter_mut()) {
            *a = unit_advance(&font, char::from(c));
        }
        Some(Self {
            font,
            advances,
            fake_bold,
            fake_italic,
        })
    }

    fn unit_advance(&self, c: char) -> f32 {
        match self.advances.get(c as usize) {
            Some(a) => *a,
            None => unit_advance(&self.font, c),
        }
    }
}

type Slot = OnceLock<Option<Face>>;

/// A rasterized glyph — alpha mask + offset.
pub struct Glyph {
    pub width: i32,
    pub height: i32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub mask: Vec<u8>,
}

impl Weigh for Glyph {
    fn weight_bytes(&self) -> usize {
        self.mask.capacity() + std::mem::size_of::<Glyph>()
    }
}

/// Fonts in use, with a bounded cache of rasterized glyphs.
pub struct FontRasterizer {
    /// Four per family: regular, bold, italic, bold italic.
    faces: Vec<Slot>,
    fallbacks: Vec<Slot>,
    glyphs: Mutex<BoundedCache<Arc<Glyph>>>,
}

/// Cache key of a glyph: char, font, size (bit pattern), bold, italic.
fn glyph_key(c: char, size: f32, font: FontChoice, bold: bool, italic: bool) -> ResourceKey {
    let mut bytes = [0u8; 11];
    bytes[0..4].copy_from_slice(&u32::from(c).to_le_bytes());
    bytes[4] = font.0;
    bytes[5..9].copy_from_slice(&size.to_bits().to_le_bytes());
    bytes[9] = u8::from(bold);
    bytes[10] = u8::from(italic);
    ResourceKey::from_bytes(&bytes)
}

impl FontRasterizer {
    /// Fails if there is no usable font at all.
    pub fn new() -> anyhow::Result<Self> {
        let r = Self {
            faces: (0..FAMILIES.len() * 4).map(|_| Slot::new()).collect(),
            fallbacks: FALLBACKS.iter().map(|_| Slot::new()).collect(),
            glyphs: Mutex::new(BoundedCache::new(CacheConfig::lfu(
                DEFAULT_GLYPH_CACHE_BUDGET,
            ))),
        };
        anyhow::ensure!(
            r.face(FontChoice::SANS, false, false).is_some(),
            "no font found"
        );
        Ok(r)
    }

    /// Process-wide rasterizer: every user shares one glyph cache. `None` if
    /// no system font could be loaded.
    pub fn shared() -> Option<&'static FontRasterizer> {
        static SHARED: OnceLock<Option<FontRasterizer>> = OnceLock::new();
        SHARED.get_or_init(|| FontRasterizer::new().ok()).as_ref()
    }

    fn face(&self, choice: FontChoice, bold: bool, italic: bool) -> Option<&Face> {
        let family = usize::from(choice.0);
        let style = usize::from(bold) + 2 * usize::from(italic);
        let face = self.faces[family * 4 + style].get_or_init(|| {
            let files = &FAMILIES[family].files;
            // The style itself, or else what comes closest to it.
            [style, usize::from(bold), 0].into_iter().find_map(|have| {
                let fake_italic = italic && have < 2;
                Face::load(find(files[have]), bold && have % 2 == 0, fake_italic)
            })
        });
        match face {
            Some(f) => Some(f),
            None if family != 0 => self.face(FontChoice::SANS, bold, italic),
            None => None,
        }
    }

    /// The face to draw `c` with: the chosen one, or any that has it.
    fn face_for(&self, c: char, choice: FontChoice, bold: bool, italic: bool) -> Option<&Face> {
        let own = self.face(choice, bold, italic)?;
        if own.font.glyph_id(c).0 != 0 {
            return Some(own);
        }
        // Joiners and variation selectors are never drawn.
        if c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}')
        {
            return None;
        }
        let code = u32::from(c);
        FALLBACKS
            .iter()
            .zip(&self.fallbacks)
            .filter(|((first, last, _), _)| (*first..=*last).contains(&code))
            .filter_map(|((_, _, file), slot)| {
                slot.get_or_init(|| Face::load(path_of(file), false, false))
                    .as_ref()
            })
            .find(|f| f.font.glyph_id(c).0 != 0)
    }

    fn glyph_cache(&self) -> MutexGuard<'_, BoundedCache<Arc<Glyph>>> {
        self.glyphs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Statistics of the glyph cache.
    pub fn glyph_cache_stats(&self) -> CacheStats {
        self.glyph_cache().stats()
    }

    /// Change the glyph cache byte budget (shrinking evicts immediately).
    pub fn set_glyph_cache_budget(&self, bytes: usize) {
        let mut cache = self.glyph_cache();
        cache.set_budget(bytes);
        // Glyph events never affect rendering: drop them so the queue cannot grow.
        cache.drain_events().for_each(drop);
    }

    /// How far the pen moves after `c`. Layout measures with this and painting
    /// moves by this, so text is exactly as wide as the room made for it.
    /// 0 for characters no font has (they are not painted).
    pub fn advance(&self, c: char, size: f32, font: FontChoice, bold: bool, italic: bool) -> f32 {
        let Some(own) = self.face(font, bold, italic) else {
            return 0.0;
        };
        let unit = own.unit_advance(c);
        if unit > 0.0 {
            return unit * size + if own.fake_bold { size / 24.0 } else { 0.0 };
        }
        if (c as usize) < 0x80 {
            return 0.0;
        }
        self.face_for(c, font, bold, italic)
            .map_or(0.0, |f| f.unit_advance(c) * size)
    }

    /// Sum of the advances of `text`.
    pub fn text_width(
        &self,
        text: &str,
        size: f32,
        font: FontChoice,
        bold: bool,
        italic: bool,
    ) -> f32 {
        text.chars()
            .map(|c| self.advance(c, size, font, bold, italic))
            .sum()
    }

    /// Rasterize through the glyph cache: a hit returns the very same `Arc`.
    /// `None`, which is not cached, if there is nothing to draw.
    pub fn rasterize_cached(
        &self,
        c: char,
        size: f32,
        font: FontChoice,
        bold: bool,
        italic: bool,
    ) -> Option<Arc<Glyph>> {
        let key = glyph_key(c, size, font, bold, italic);
        if let Some(g) = self.glyph_cache().get(key) {
            return Some(Arc::clone(g));
        }
        // Rasterize outside the lock.
        let glyph = Arc::new(rasterize(self.face_for(c, font, bold, italic)?, c, size)?);
        let mut cache = self.glyph_cache();
        cache.insert(key, ResourceKind::Glyph, Arc::clone(&glyph));
        cache.drain_events().for_each(drop);
        Some(glyph)
    }
}

fn rasterize(face: &Face, c: char, size: f32) -> Option<Glyph> {
    let font = &face.font;
    let glyph = font
        .glyph_id(c)
        .with_scale_and_position(em_scale(font, size), ab_glyph::point(0.0, 0.0));
    let outline = font.outline_glyph(glyph)?;
    let bounds = outline.px_bounds();
    let (width, height) = (bounds.width() as i32, bounds.height() as i32);
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut out = Glyph {
        width,
        height,
        offset_x: bounds.min.x as i32,
        offset_y: bounds.min.y as i32,
        mask: vec![0; (width * height) as usize],
    };
    outline.draw(|x, y, cov| {
        if let Some(p) = out.mask.get_mut((y as i32 * width + x as i32) as usize) {
            *p = (cov * 255.0) as u8;
        }
    });
    if face.fake_italic {
        // Lean right: the higher above the baseline, the further.
        let top = out.offset_y;
        let lean = |y: i32| (-(top + y) as f32 * 0.2).round() as i32;
        let least = lean(height - 1);
        out = redraw(&out, lean(0) - least, |y| {
            lean(y) - least..lean(y) - least + 1
        });
        out.offset_x += least;
    }
    if face.fake_bold {
        out = redraw(&out, 1, |_| 0..2);
    }
    Some(out)
}

/// Copy of `g`, `wider` pixels wider, with each row drawn at these offsets.
fn redraw(g: &Glyph, wider: i32, offsets: impl Fn(i32) -> std::ops::Range<i32>) -> Glyph {
    let width = g.width + wider;
    let mut mask = vec![0u8; (width * g.height) as usize];
    for y in 0..g.height {
        for x in 0..g.width {
            let v = g.mask[(y * g.width + x) as usize];
            for dx in offsets(y) {
                let p = &mut mask[(y * width + x + dx) as usize];
                *p = v.max(*p);
            }
        }
    }
    Glyph { width, mask, ..*g }
}

fn unit_advance(font: &FontVec, c: char) -> f32 {
    let id = font.glyph_id(c);
    if id.0 == 0 {
        return 0.0;
    }
    font.as_scaled(em_scale(font, 1.0)).h_advance(id)
}

/// A CSS font size is the size of the em square; `PxScale` is the distance
/// from ascent to descent, about 11% more in most fonts.
fn em_scale(font: &FontVec, size: f32) -> ab_glyph::PxScale {
    let em = font
        .units_per_em()
        .unwrap_or_else(|| font.height_unscaled());
    ab_glyph::PxScale::from(size * font.height_unscaled() / em)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_hit_returns_the_same_arc() {
        let r = FontRasterizer::new().expect("system font");
        let a = r.rasterize_cached('A', 16.0, FontChoice::SANS, false, false);
        let b = r.rasterize_cached('A', 16.0, FontChoice::SANS, false, false);
        assert!(Arc::ptr_eq(&a.unwrap(), &b.unwrap()));
        // Every part of the key matters.
        let n = r.glyph_cache_stats().entries;
        r.rasterize_cached('A', 17.0, FontChoice::SANS, false, false);
        r.rasterize_cached('A', 16.0, FontChoice::MONO, false, false);
        r.rasterize_cached('A', 16.0, FontChoice::SANS, true, false);
        r.rasterize_cached('A', 16.0, FontChoice::SANS, false, true);
        assert_eq!(r.glyph_cache_stats().entries, n + 4);
    }

    #[test]
    fn glyph_cache_respects_budget() {
        let r = FontRasterizer::new().expect("system font");
        r.set_glyph_cache_budget(20_000);
        for size in 10..40 {
            for c in 'a'..='z' {
                r.rasterize_cached(c, size as f32, FontChoice::SANS, false, false);
                assert!(r.glyph_cache_stats().used_bytes <= 20_000);
            }
        }
        assert!(r.glyph_cache_stats().evictions > 0);
    }

    #[test]
    fn families() {
        let f = FontChoice::from_family;
        assert_eq!(f("Nada, Arial, serif"), FontChoice::SANS);
        assert_eq!(f("\"Fira Code\", monospace"), FontChoice::MONO);
        assert_ne!(f("serif"), FontChoice::SANS);
        assert_eq!(f("Font Awesome"), FontChoice::SANS);
    }
}
