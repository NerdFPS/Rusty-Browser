//! Render pipeline: a live document in, a laid-out page or pixels out.

pub use core_dom;
pub use css_style;
pub use layout;
pub use lite_common;
pub use paint;

mod live;
mod sheets;

pub use layout::{Caret, Hit, Painted, Placed, Scroller};
pub use live::{closest, matches, query};
pub use paint::paint::paint_region;
pub use sheets::load as load_sheet;

use core_dom::document::{Document, Id, ROOT};
use css_style::css::{Sheets, Stylesheet};
use layout::Offsets;
use paint::paint::{Canvas, FontRasterizer, PaintCommand};
use sheets::Source;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Base URL used for relative resource resolution (matches the golden contract).
const BASE_URL: &str = "file:///golden/";
/// Height of the window, for pages that are not in one.
const VIEWPORT_HEIGHT: u32 = 800;

/// A laid-out page, ready to paint any region of it. Holds no pixels except
/// drawings: images live in the bounded cache.
#[derive(Default)]
pub struct RenderedPage {
    /// In page coordinates.
    pub commands: Vec<PaintCommand>,
    pub hits: Vec<Hit>,
    pub scrollers: Vec<Scroller>,
    /// Boxes that do not scroll with the page, in window coordinates.
    pub fixed: Painted,
    pub width: u32,
    pub height: u32,
    pub title: Option<String>,
}

/// A document, its style sheets, and where everything is.
pub struct Page {
    pub document: Document,
    /// Address of the page; see [`Page::base_url`].
    pub url: String,
    pub viewport: (u32, u32),
    pub offsets: Offsets,
    pub caret: Option<Caret>,
    /// Loaded external sheets by address; `None` if one is not available.
    pub sheets: HashMap<String, Option<String>>,
    /// Rules added to `<style>` elements by scripts.
    pub added_rules: HashMap<Id, String>,
    /// Text of the sheets made by scripts, and which of them each root uses.
    pub made: HashMap<u32, Rc<str>>,
    pub adopted: HashMap<Id, Vec<u32>>,
    styles: Sheets,
    /// Every sheet parsed, by what it was made of: shadow trees share them.
    parsed: HashMap<Vec<Source>, Arc<Stylesheet>>,
    /// Version of the document that `styles` is about, and its viewport.
    styled: Option<(u64, (u32, u32))>,
    places: HashMap<u32, Placed>,
    /// Version of the document that `places` is about, and its viewport.
    placed: Option<(u64, (u32, u32))>,
}

impl Page {
    pub fn new(document: Document, url: &str, viewport: (u32, u32)) -> Self {
        Self {
            document,
            url: url.to_string(),
            viewport,
            offsets: Offsets::new(),
            caret: None,
            sheets: HashMap::new(),
            added_rules: HashMap::new(),
            made: HashMap::new(),
            adopted: HashMap::new(),
            styles: Sheets::default(),
            parsed: HashMap::new(),
            styled: None,
            places: HashMap::new(),
            placed: None,
        }
    }

    pub fn from_html(html: &str, url: &str, viewport: (u32, u32)) -> Self {
        Self::new(core_dom::html::parse_document(html), url, viewport)
    }

    /// What relative addresses are relative to.
    pub fn base_url(&self) -> String {
        let base = self
            .document
            .find_tag(ROOT, "base")
            .and_then(|b| self.document.attr(b, "href"));
        match base.map(|href| paint::image::resolve_url_pub(href, &self.url)) {
            Some(url) if !url.is_empty() => url,
            _ => self.url.clone(),
        }
    }

    pub fn resolve(&self, href: &str) -> String {
        paint::image::resolve_url_pub(href.trim(), &self.base_url())
    }

    pub fn title(&self) -> Option<String> {
        let d = &self.document;
        let svg = |n: Id| d.ancestors(n).any(|a| d.tag(a) == "svg");
        let title = d
            .descendants(ROOT)
            .find(|n| d.tag(*n) == "title" && !svg(*n))?;
        let text = d.text_content(title);
        let words: Vec<&str> = text.split_whitespace().collect();
        (!words.is_empty()).then(|| words.join(" "))
    }

    /// Addresses of the sheets that the page uses and were not loaded yet.
    pub fn missing_sheets(&self) -> Vec<String> {
        let mut out = Vec::new();
        for root in std::iter::once(ROOT).chain(self.document.shadow_roots()) {
            for s in sheets::sources(self, root) {
                if let Source::External(url) = s {
                    if !self.sheets.contains_key(&url) && !out.contains(&url) {
                        out.push(url);
                    }
                }
            }
        }
        out
    }

    /// The sheets of the page as it is now.
    pub fn style_sheets(&mut self) -> &Sheets {
        let now = (self.document.version(), self.viewport);
        if self.styled == Some(now) {
            return &self.styles;
        }
        if self.styled.is_some_and(|(_, viewport)| viewport != now.1) {
            self.parsed.clear(); // Media queries depend on it.
        }
        let old = std::mem::take(&mut self.parsed);
        let mut styles = Sheets {
            document: self.parse(ROOT, &old),
            shadows: HashMap::new(),
        };
        let roots: Vec<Id> = self.document.shadow_roots().collect();
        for root in roots {
            if let Some(host) = self.document.host(root) {
                let sheet = self.parse(root, &old);
                styles.shadows.insert(host, sheet);
            }
        }
        self.styles = styles;
        self.styled = Some(now);
        &self.styles
    }

    /// The sheet of one tree, parsed only if there is none like it.
    fn parse(&mut self, root: Id, old: &HashMap<Vec<Source>, Arc<Stylesheet>>) -> Arc<Stylesheet> {
        let sources = sheets::sources(self, root);
        if let Some(s) = self.parsed.get(&sources).or_else(|| old.get(&sources)) {
            let s = Arc::clone(s);
            self.parsed.insert(sources, Arc::clone(&s));
            return s;
        }
        let (w, h) = self.viewport;
        let mut sheet = Stylesheet::default();
        for s in &sources {
            match s {
                Source::Inline(css) => sheet.add(css, w, h),
                Source::Made(css) => sheet.add(css, w, h),
                Source::External(url) => {
                    if let Some(Some(css)) = self.sheets.get(url) {
                        sheet.add(css, w, h);
                    }
                }
            }
        }
        let sheet = Arc::new(sheet);
        self.parsed.insert(sources, Arc::clone(&sheet));
        sheet
    }

    /// An external sheet arrived.
    pub fn sheet_loaded(&mut self, url: String, css: Option<String>) {
        self.sheets.insert(url, css);
        self.parsed.clear();
        self.styled = None;
        self.document.touch();
    }

    fn boxes<T>(&mut self, f: impl FnOnce(&mut layout::LayoutBox) -> T) -> T {
        paint::image::set_base_url(&self.base_url());
        let (w, h) = self.viewport;
        css_style::set_viewport(w as f32, h as f32);
        self.style_sheets();
        let node = self.document.to_node();
        let style = css_style::style::build_style_tree(&node, &self.styles);
        let mut root = layout::build_layout_tree(&style, w as f32);
        drop(style);
        drop(node);
        layout::apply_scroll(&mut root, &self.offsets);
        self.places.clear();
        layout::collect_places(&root, false, &mut self.places);
        self.placed = Some((self.document.version(), self.viewport));
        f(&mut root)
    }

    /// Lay the page out and paint it into commands.
    pub fn render(&mut self) -> RenderedPage {
        let caret = self.caret;
        let (painted, fixed, height) = self.boxes(|root| {
            let height = layout::page_height(root);
            let (page, fixed) = layout::paint_page(root, caret);
            (page, fixed, height)
        });
        RenderedPage {
            commands: painted.commands,
            hits: painted.hits,
            scrollers: painted.scrollers,
            fixed,
            width: self.viewport.0,
            height: (height.ceil() as u32).max(400),
            title: self.title(),
        }
    }

    /// Which character of a text field is at a point of the page.
    pub fn char_at(&mut self, field: Caret, x: f32, y: f32) -> usize {
        self.boxes(|root| layout::char_at(root, field, x, y))
            .unwrap_or(0)
    }

    /// Where an element is now. Lays the page out only if it changed.
    pub fn place(&mut self, id: Id) -> Option<Placed> {
        if self.placed != Some((self.document.version(), self.viewport)) {
            self.boxes(|_| ());
        }
        if let Some(p) = self.places.get(&id) {
            return Some(*p);
        }
        // An inline element whose content all has boxes of its own.
        let d = &self.document;
        let mut all: Option<Placed> = None;
        for p in d
            .all_descendants(id)
            .iter()
            .filter_map(|n| self.places.get(n))
        {
            let Some(a) = &mut all else {
                all = Some(*p);
                continue;
            };
            let (x, y) = (a.rect.x.min(p.rect.x), a.rect.y.min(p.rect.y));
            let right = a.rect.right().max(p.rect.right());
            let bottom = a.rect.bottom().max(p.rect.bottom());
            a.rect = layout::Rect::new(x, y, right - x, bottom - y);
            a.inner = a.rect;
        }
        all.map(|p| Placed {
            scroll: (0.0, 0.0),
            room: (0.0, 0.0),
            ..p
        })
    }

    /// Whether the pointer entering or leaving an element changes its looks.
    pub fn reacts_to_hover(&mut self, id: Id) -> bool {
        self.style_sheets();
        self.document.element(id).is_some()
            && self.styles.reacts_to_hover(live::Live {
                document: &self.document,
                id,
            })
    }
}

/// Where a page comes from and how to get its external stylesheets.
pub struct PageSource<'a> {
    pub html: &'a str,
    pub base_url: &'a str,
    /// Resolved stylesheet URL to CSS text; `None` if unavailable.
    pub fetch_css: &'a dyn Fn(&str) -> Option<String>,
}

/// Parse, style and lay out `source` at `width` pixels, without scripts.
pub fn layout_source(source: &PageSource, width: u32) -> RenderedPage {
    let mut page = Page::from_html(source.html, source.base_url, (width, VIEWPORT_HEIGHT));
    for url in page.missing_sheets() {
        let css = load_sheet(&url, page.viewport, source.fetch_css);
        page.sheet_loaded(url, css);
    }
    page.render()
}

/// Lay out a self-contained HTML string (no external stylesheets).
pub fn layout_page(html: &str, width: u32) -> RenderedPage {
    layout_source(
        &PageSource {
            html,
            base_url: BASE_URL,
            fetch_css: &|_| None,
        },
        width,
    )
}

/// Renders `html` at `width` pixels wide into a freshly allocated canvas.
pub fn render_html(html: &str, width: u32, rasterizer: &FontRasterizer) -> Canvas {
    let page = layout_page(html, width);
    let mut canvas = Canvas::new(page.width, page.height);
    paint::paint::paint(&page.commands, &mut canvas, rasterizer);
    paint::paint::paint(&page.fixed.commands, &mut canvas, rasterizer);
    canvas
}
