//! State of the tab, shared by the event loop and the functions that scripts
//! call. It lives in the thread of the tab; nobody holds it while a script
//! runs, because the script will want it.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use boa_engine::JsObject;
use core_dom::document::{Document, Id, ROOT};

use lite_engine::{Hit, Page, RenderedPage};
use url::Url;

use crate::jobs::Pool;
use crate::overlay::Overlay;
use crate::{Input, Output};

/// One place the user was at.
pub(crate) struct Entry {
    pub url: String,
    /// JSON given to `pushState`.
    pub state: String,
    pub scroll: f32,
    /// Which loaded document it belongs to.
    pub document: u64,
}

/// What to do later, in order.
pub(crate) enum Task {
    Event(Id, &'static str),
    /// Load a page.
    Navigate(Navigation),
    Submit {
        form: Id,
        by: Option<Id>,
    },
    Focus(Id),
    Go(i32),
    ImportMap(String),
    Reload,
    Restore {
        from: String,
        moved: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Push,
    Replace,
    /// Go to an entry of the history that exists.
    Traverse(usize),
}

#[derive(Debug, Clone)]
pub(crate) struct Navigation {
    pub url: String,
    pub action: Action,
    /// Body of a form and its type.
    pub body: Option<(Vec<u8>, String)>,
    /// Asked by the page, not by the user in the address bar.
    pub by_page: bool,
}

impl Navigation {
    pub fn to(url: impl Into<String>, action: Action, by_page: bool) -> Self {
        Self {
            url: url.into(),
            action,
            body: None,
            by_page,
        }
    }
}

pub(crate) struct Timer {
    pub id: u32,
    pub repeat: Option<Duration>,
}

/// A `<script>` waiting for its turn.
pub(crate) struct Script {
    pub id: Id,
    pub module: bool,
    /// Where it comes from; empty if it is in the page.
    pub url: String,
    /// `None` while it is on its way, then the text, if there is one.
    pub text: Option<Option<String>>,
    /// The script of the page that has to run before this one.
    pub after: Option<Id>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
pub(crate) enum Stage {
    Loading,
    Interactive,
    Complete,
}

pub(crate) struct Host {
    pub page: Page,
    pub focus: Option<Id>,
    /// Value of the focused field when it got the focus.
    pub focus_value: String,
    pub hover: Option<Id>,
    /// Where the mouse button went down, and where text is being selected.
    pub pressed: Option<Id>,
    pub selecting: bool,
    pub scroll: f32,
    /// Asked by a script; done after the next layout.
    pub scroll_wanted: Option<f32>,
    pub height: u32,
    pub hits: Vec<Hit>,
    pub fixed_hits: Vec<Hit>,
    pub overlay: Option<Overlay>,
    pub visible: bool,

    /// Version of the document in the last frame.
    pub shown: Option<u64>,
    pub dirty: bool,
    pub next_frame: Instant,
    pub watching: bool,
    pub check_watchers: bool,

    pub entry: Option<JsObject>,
    pub listening: HashSet<String>,
    pub started: HashSet<Id>,
    /// Dynamic scripts that must keep their order.
    pub ordered: HashSet<Id>,
    pub svg: HashSet<Id>,
    pub queue: VecDeque<Script>,
    pub ordered_queue: VecDeque<Script>,
    /// Scripts that run as soon as they arrive.
    pub anytime: Vec<Script>,
    pub stage: Stage,
    pub current: Option<Id>,
    pub written: String,
    pub timers: BTreeMap<(Instant, u32), Timer>,
    pub last_timer: u32,
    pub tasks: VecDeque<Task>,
    pub sheets_asked: HashSet<String>,
    /// Images that a script wants to know about.
    pub images: HashMap<Id, String>,
    pub imports: Vec<(String, String)>,
    pub session_storage: HashMap<String, BTreeMap<String, String>>,

    pub history: Vec<Entry>,
    pub at: usize,
    pub document: u64,
    /// Loads started; only the last one counts.
    pub load: u64,
    pub referrer: String,
    pub opened: Instant,

    pub pool: Rc<Pool>,
    pub inbox: Rc<Receiver<Input>>,
    /// Inputs that arrived while something else was awaited.
    pub stash: VecDeque<Input>,
    pub sender: Sender<Input>,
    pub out: Rc<dyn Fn(Output)>,
    pub stop: Arc<AtomicBool>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    /// How many calls into scripts are on the stack.
    pub(crate) static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Do something with the state. Never run a script inside of `f`.
pub(crate) fn host<T>(f: impl FnOnce(&mut Host) -> T) -> T {
    HOST.with_borrow_mut(|h| f(h.as_mut().expect("the tab is open")))
}

pub(crate) fn install(h: Host) {
    HOST.set(Some(h));
}

pub(crate) fn uninstall() {
    // Dropped after the cell is free again.
    let old = HOST.take();
    drop(old);
}

impl Host {
    /// Which of the scripts without an order can run now.
    pub fn next_anytime(&self) -> Option<usize> {
        let blocked =
            |s: &Script| s.after.is_some() && self.queue.iter().any(|q| Some(q.id) == s.after);
        self.anytime
            .iter()
            .position(|s| s.text.is_some() && !blocked(s))
    }

    pub fn new(
        inbox: Rc<Receiver<Input>>,
        sender: Sender<Input>,
        out: Rc<dyn Fn(Output)>,
        stop: Arc<AtomicBool>,
        viewport: (u32, u32),
    ) -> Self {
        let now = Instant::now();
        Self {
            page: Page::new(Document::new(), "about:blank", viewport),
            focus: None,
            focus_value: String::new(),
            hover: None,
            pressed: None,
            selecting: false,
            scroll: 0.0,
            scroll_wanted: None,
            height: 0,
            hits: Vec::new(),
            fixed_hits: Vec::new(),
            overlay: None,
            visible: true,
            shown: None,
            dirty: false,
            next_frame: now,
            watching: false,
            check_watchers: false,
            entry: None,
            listening: HashSet::new(),
            started: HashSet::new(),
            ordered: HashSet::new(),
            svg: HashSet::new(),
            queue: VecDeque::new(),
            ordered_queue: VecDeque::new(),
            anytime: Vec::new(),
            stage: Stage::Complete,
            current: None,
            written: String::new(),
            timers: BTreeMap::new(),
            last_timer: 0,
            tasks: VecDeque::new(),
            sheets_asked: HashSet::new(),
            images: HashMap::new(),
            imports: Vec::new(),
            session_storage: HashMap::new(),
            history: Vec::new(),
            at: 0,
            document: 0,
            load: 0,
            referrer: String::new(),
            opened: now,
            pool: Rc::new(Pool::new()),
            inbox,
            stash: VecDeque::new(),
            sender,
            out,
            stop,
        }
    }

    pub fn doc(&mut self) -> &mut Document {
        &mut self.page.document
    }

    pub fn send(&self, o: Output) {
        (self.out)(o);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Show another document in place of the current one.
    pub fn replace_page(&mut self, page: Page) {
        self.page = page;
        self.document += 1;
        self.focus = None;
        self.focus_value.clear();
        self.hover = None;
        self.pressed = None;
        self.selecting = false;
        self.scroll = 0.0;
        self.scroll_wanted = None;
        self.hits.clear();
        self.fixed_hits.clear();
        self.overlay = None;
        self.shown = None;
        self.dirty = true;
        self.next_frame = Instant::now();
        self.watching = false;
        self.check_watchers = false;
        self.entry = None;
        self.listening.clear();
        self.started.clear();
        self.ordered.clear();
        self.svg.clear();
        self.queue.clear();
        self.ordered_queue.clear();
        self.anytime.clear();
        self.stage = Stage::Loading;
        self.current = None;
        self.written.clear();
        self.timers.clear();
        self.tasks.clear();
        self.sheets_asked.clear();
        self.images.clear();
        self.imports.clear();
        self.opened = Instant::now();
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty || self.shown != Some(self.page.document.version())
    }

    /// The page and what floats over it, ready to be shown.
    pub fn render(&mut self) -> RenderedPage {
        let started = Instant::now();
        let mut frame = self.page.render();
        self.shown = Some(self.page.document.version());
        self.dirty = false;
        self.height = frame.height;
        self.hits.clone_from(&frame.hits);
        self.fixed_hits.clone_from(&frame.fixed.hits);
        if let Some(o) = &mut self.overlay {
            o.render_into(&mut frame, self.page.viewport);
        }
        // Scripts that change the page all the time do not get all the time.
        let cost = started.elapsed();
        self.next_frame = Instant::now() + (cost * 3).max(Duration::from_millis(16));
        if self.watching {
            self.check_watchers = true;
        }
        frame
    }

    pub fn max_scroll(&self) -> f32 {
        self.height.saturating_sub(self.page.viewport.1) as f32
    }

    pub fn add_timer(&mut self, wait: f64, repeat: bool) -> u32 {
        self.last_timer += 1;
        // Nobody sees a hidden tab: once in a second is enough.
        let least = match (self.visible, repeat) {
            (false, _) => 1000.0,
            (true, true) => 4.0,
            (true, false) => 0.0,
        };
        let wait = if wait.is_finite() { wait } else { 0.0 };
        let wait = Duration::from_secs_f64(wait.clamp(least, 2_000_000_000.0) / 1000.0);
        let timer = Timer {
            id: self.last_timer,
            repeat: repeat.then_some(wait),
        };
        let at = Instant::now() + wait;
        self.timers.insert((at, self.last_timer), timer);
        self.last_timer
    }

    /// Address of the page as scripts see it.
    pub fn address(&self) -> String {
        public(&self.page.url)
    }

    pub fn origin(&self) -> String {
        origin(&self.address())
    }

    /// Absolute address, in any scheme. Empty if it is not one.
    pub fn resolve(&self, href: &str) -> String {
        let href = href.trim();
        let url = self.page.resolve(href);
        if url.is_empty() {
            return Url::parse(href).map_or(String::new(), String::from);
        }
        // `Z:/a.html` or `mailto:x` in a local page.
        match Url::parse(href) {
            Ok(u) if u.scheme().len() > 1 => u.into(),
            _ => match Url::parse(&public(&url)) {
                Ok(u) => u.into(),
                Err(_) => public(&url),
            },
        }
    }

    pub fn is_svg(&self, id: Id) -> bool {
        let d = &self.page.document;
        let mut nodes = d.ancestors(id);
        let first = nodes.next();
        if first.is_some_and(|n| d.tag(n) == "svg" || self.svg.contains(&n)) {
            return true;
        }
        for n in nodes {
            match d.tag(n) {
                "svg" => return true,
                "foreignObject" | "body" | "" => return false,
                _ => {}
            }
        }
        false
    }

    /// Notice the handlers written in the HTML under `root`.
    pub fn note_handlers(&mut self, root: Id) {
        let d = &self.page.document;
        for n in std::iter::once(root).chain(d.descendants(root)) {
            for name in d.element(n).into_iter().flat_map(|e| e.attrs.keys()) {
                if let Some(event) = name.strip_prefix("on") {
                    if !self.listening.contains(event) {
                        self.listening.insert(event.to_string());
                    }
                }
            }
        }
    }

    /// Scripts in `root` will not run: they came from `innerHTML`.
    pub fn silence(&mut self, root: Id) {
        let d = &self.page.document;
        let scripts = d.descendants(root).filter(|n| d.tag(*n) == "script");
        self.started.extend(scripts);
    }

    /// The nearest element that is one, starting at a node.
    pub fn element_at(&self, id: Id) -> Option<Id> {
        let d = &self.page.document;
        if !d.exists(id) {
            return None;
        }
        d.ancestors(id).find(|n| d.element(*n).is_some())
    }

    pub fn page_element(&self) -> Option<Id> {
        self.page.document.find_tag(ROOT, "html")
    }

    pub fn is_page(&self, id: Id) -> bool {
        matches!(self.page.document.tag(id), "html" | "body")
    }

    /// Border box in the window.
    pub fn rect(&mut self, id: Id) -> Option<[f32; 4]> {
        let up = self.scroll;
        let connected = self.page.document.is_connected(id);
        let p = self.page.place(id).filter(|_| connected)?;
        let y = if p.fixed { p.rect.y } else { p.rect.y - up };
        Some([p.rect.x, y, p.rect.width, p.rect.height])
    }
}

/// `Z:/a.html` as `file:///Z:/a.html`.
pub(crate) fn public(url: &str) -> String {
    if net::is_url(url) || url.contains("://") || url.starts_with("about:") {
        url.to_string()
    } else {
        format!("file:///{}", url.trim_start_matches('/'))
    }
}

pub(crate) fn origin(url: &str) -> String {
    match Url::parse(url).map(|u| u.origin()) {
        Ok(o) if o.is_tuple() => o.ascii_serialization(),
        _ => "null".to_string(),
    }
}
