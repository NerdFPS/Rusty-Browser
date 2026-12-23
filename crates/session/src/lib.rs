//! A browser tab: one live page with its scripts, forms and history. It runs
//! on a thread of its own, which sleeps while there is nothing to do, and
//! talks to the window with [`Input`] and [`Output`].

mod engine;
mod fetch;
mod forms;
mod host;
mod input;
mod jobs;
mod load;
mod natives;
mod overlay;
mod storage;

use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use boa_engine::{Context, JsString};
use core_dom::document::{Id, ROOT};
use lite_engine::{load_sheet, Page, RenderedPage};

use crate::engine::Js;
use crate::host::{host, Action, Entry, Host, Navigation, Stage, Task, DEPTH};
use crate::load::Arrived;
pub(crate) use crate::overlay::dialog;
pub use crate::storage::{load as load_storage, save as save_storage};

/// Layout and scripts recurse with the page. Reserved address space, not
/// committed memory.
const STACK: usize = 256 * 1024 * 1024;
const LOAD_STACK: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// A key, with the names that web pages use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPress {
    pub key: String,
    pub code: String,
    /// What it types.
    pub text: Option<String>,
    pub mods: Mods,
    pub down: bool,
    pub repeat: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mouse {
    Move,
    Down,
    Up,
}

pub enum Input {
    Navigate(String),
    Reload,
    /// So many pages forward, or back if negative.
    Go(i32),
    Resize(u32, u32),
    /// The tab is in front, or not.
    Visible(bool),
    Mouse {
        what: Mouse,
        /// [`lite_engine::Hit::uid`] of what is under the pointer.
        uid: Option<u32>,
        /// In the part of the window where the page is.
        x: f32,
        y: f32,
        /// As in web pages: 0 left, 1 middle, 2 right.
        button: u8,
        /// 2 for a double click, and so on.
        clicks: u8,
        mods: Mods,
    },
    /// Wheel over a [`lite_engine::Scroller`].
    Wheel {
        uid: u32,
        dx: f32,
        dy: f32,
    },
    Key(KeyPress),
    /// Answer to [`Output::PasteWanted`].
    Paste(String),
    /// The window scrolled the page.
    Scrolled(f32),
    /// An image arrived or failed. `relayout`: its size was not known.
    ImageReady {
        relayout: bool,
    },
    /// Run code in the page; [`Output::Ran`] says when it is over.
    Run(String),
    Close,

    // From the helper threads of the tab.
    #[doc(hidden)]
    Loaded {
        load: u64,
        to: Box<Asked>,
        arrived: Arrived,
    },
    #[doc(hidden)]
    Script {
        document: u64,
        id: Id,
        text: Option<String>,
    },
    #[doc(hidden)]
    Sheet {
        document: u64,
        url: String,
        css: Option<String>,
    },
    #[doc(hidden)]
    Fetched {
        document: u64,
        id: u32,
        answer: Result<fetch::Answer, String>,
    },
}

/// What a load was for.
#[doc(hidden)]
pub struct Asked(Navigation);

pub enum Output {
    Frame(Box<RenderedPage>),
    /// Answer to [`Input::Run`].
    Ran,
    /// A new document takes the place of the old one.
    NewPage,
    Url(String),
    Loading(bool),
    /// Whether there is somewhere to go back or forward to.
    History {
        back: bool,
        forward: bool,
    },
    ScrollTo(f32),
    OpenTab(String),
    Copy(String),
    PasteWanted,
    /// The page has no use for this key.
    Unhandled(KeyPress),
    Download {
        name: String,
        body: Arc<[u8]>,
    },
    /// [`paint::image::take_requests`] has something.
    ImagesWanted,
    /// A line of the console of the page.
    Console(String),
}

/// Handle of a tab. It ends when this is dropped.
pub struct Session {
    inbox: Sender<Input>,
    stop: Arc<AtomicBool>,
}

impl Session {
    /// `out` is called from the thread of the tab.
    pub fn start(viewport: (u32, u32), out: impl Fn(Output) + Send + 'static) -> io::Result<Self> {
        let (inbox, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, flag) = (inbox.clone(), Arc::clone(&stop));
        std::thread::Builder::new()
            .name("tab".into())
            .stack_size(STACK)
            .spawn(move || {
                let (rx, out) = (Rc::new(rx), Rc::new(out));
                host::install(Host::new(Rc::clone(&rx), sender, out, flag, viewport));
                Tab::default().run(&rx);
                host::uninstall();
            })?;
        Ok(Self { inbox, stop })
    }

    pub fn send(&self, input: Input) {
        if matches!(
            input,
            Input::Navigate(_) | Input::Reload | Input::Go(_) | Input::Close
        ) {
            // Whatever runs now is of a page that the user leaves.
            self.stop.store(true, Ordering::Relaxed);
        }
        // Fails only if the thread is gone, i.e. it failed.
        let _ = self.inbox.send(input);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.send(Input::Close);
    }
}

#[derive(Default)]
struct Tab {
    engine: Option<Context>,
    /// The page has scripts, and the engine for them is not there yet.
    engine_wanted: bool,
    /// `<meta http-equiv=refresh>`
    refresh: Option<(Instant, String)>,
}

impl Drop for Tab {
    fn drop(&mut self) {
        host(|h| h.entry.take());
        drop(self.engine.take());
    }
}

pub(crate) fn tell_history(h: &Host) {
    h.send(Output::History {
        back: h.at > 0,
        forward: h.at + 1 < h.history.len(),
    });
}

/// Next input. Several moves in a row are one.
fn next_input(rx: &Receiver<Input>, until: Option<Instant>) -> Option<Input> {
    let stashed = host(|h| {
        h.stash.extend(rx.try_iter());
        loop {
            let first = h.stash.pop_front()?;
            let same = |next: &Input| match (&first, next) {
                (Input::Scrolled(_), Input::Scrolled(_))
                | (Input::Resize(..), Input::Resize(..)) => true,
                (Input::Mouse { what: a, .. }, Input::Mouse { what: b, .. }) => {
                    (*a, *b) == (Mouse::Move, Mouse::Move)
                }
                _ => false,
            };
            if !h.stash.front().is_some_and(same) {
                return Some(first);
            }
        }
    });
    if stashed.is_some() {
        return stashed;
    }
    match until {
        None => rx.recv().ok(),
        Some(t) => rx
            .recv_timeout(t.saturating_duration_since(Instant::now()))
            .ok(),
    }
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

impl Tab {
    fn js(&mut self) -> Js<'_> {
        Js(self.engine.as_mut())
    }

    fn run(&mut self, rx: &Receiver<Input>) {
        loop {
            let input = next_input(rx, self.wake());
            if matches!(input, Some(Input::Close)) {
                self.leave();
                return;
            }
            let turn = AssertUnwindSafe(|| {
                if let Some(input) = input {
                    self.handle(input);
                }
                self.work();
            });
            if catch_unwind(turn).is_err() {
                // The engine may be in any state: the page goes on without.
                host(|h| {
                    h.entry = None;
                    h.queue.clear();
                    h.anytime.clear();
                    h.ordered_queue.clear();
                    h.timers.clear();
                    h.send(Output::Console("error: o motor falhou".into()));
                });
                std::mem::forget(self.engine.take());
                self.engine_wanted = false;
                DEPTH.set(0);
            }
        }
    }

    /// When there is something to do even if nothing arrives.
    fn wake(&self) -> Option<Instant> {
        host(|h| {
            let now = Instant::now();
            let front = |q: &std::collections::VecDeque<host::Script>| {
                q.front().is_some_and(|s| s.text.is_some())
            };
            // Nothing left to wait for before the next stage of the load.
            let advance = match h.stage {
                Stage::Loading => h.queue.is_empty(),
                Stage::Interactive => {
                    h.queue.is_empty() && h.anytime.is_empty() && h.ordered_queue.is_empty()
                }
                Stage::Complete => false,
            };
            let ready = self.engine_wanted
                || advance
                || !h.tasks.is_empty()
                || h.check_watchers
                || (h.visible && h.scroll_wanted.is_some())
                || (self.engine.is_some()
                    && (front(&h.queue) || front(&h.ordered_queue) || h.next_anytime().is_some()));
            if ready {
                return Some(now);
            }
            let timer = h.timers.keys().next().map(|(t, _)| *t);
            let frame = (h.visible && h.is_dirty()).then_some(h.next_frame);
            let refresh = self.refresh.as_ref().map(|(t, _)| *t);
            [timer, frame, refresh].into_iter().flatten().min()
        })
    }

    fn handle(&mut self, input: Input) {
        match input {
            Input::Navigate(url) => {
                host(|h| h.stop.store(false, Ordering::Relaxed));
                self.navigate(Navigation::to(url, Action::Push, false));
            }
            Input::Reload => self.reload(),
            Input::Go(n) => self.go(n),
            Input::Resize(w, height) => {
                let changed = host(|h| {
                    let old = std::mem::replace(&mut h.page.viewport, (w, height));
                    h.dirty |= old != (w, height);
                    h.overlay = None;
                    old != (w, height)
                });
                if changed {
                    self.js().call("resized", &[]);
                }
            }
            Input::Visible(on) => {
                let changed = host(|h| std::mem::replace(&mut h.visible, on) != on);
                if changed {
                    if on {
                        host(|h| h.dirty = true);
                    }
                    self.js().fire(
                        Some(ROOT),
                        "visibilitychange",
                        "event",
                        "{\"bubbles\":true}",
                    );
                }
            }
            Input::Mouse {
                what,
                uid,
                x,
                y,
                button,
                clicks,
                mods,
            } => {
                let p = input::Pointer {
                    what,
                    uid,
                    x,
                    y,
                    button,
                    clicks,
                    mods,
                };
                input::mouse(&mut self.js(), &p);
            }
            Input::Wheel { uid, dx, dy } => host(|h| {
                if uid & overlay::OVER == 0 {
                    if h.page.document.exists(uid) {
                        if let Some(p) = h.page.place(uid) {
                            natives::set_scroll(h, uid, p.scroll.0 + dx, p.scroll.1 + dy);
                        }
                    }
                } else if let Some(o) = &mut h.overlay {
                    let id = uid & !overlay::OVER;
                    if let Some(p) = o.page.place(id) {
                        let to = |now: f32, by: f32, room: f32| (now + by).clamp(0.0, now + room);
                        let to = (to(p.scroll.0, dx, p.room.0), to(p.scroll.1, dy, p.room.1));
                        o.page.offsets.insert(id, to);
                        o.page.document.touch();
                        h.dirty = true;
                    }
                }
            }),
            Input::Key(k) => input::key(&mut self.js(), k),
            Input::Paste(text) => input::paste(&mut self.js(), &text),
            Input::Scrolled(y) => {
                let moved = host(|h| {
                    h.check_watchers |= h.watching;
                    let floating = matches!(
                        h.overlay.as_ref().map(|o| &o.what),
                        Some(overlay::What::Options(_) | overlay::What::Bubble)
                    );
                    if floating && h.scroll != y {
                        h.overlay = None;
                        h.dirty = true;
                    }
                    std::mem::replace(&mut h.scroll, y) != y
                });
                if moved {
                    self.js()
                        .fire(Some(ROOT), "scroll", "event", "{\"bubbles\":true}");
                }
            }
            Input::ImageReady { relayout } => self.image_ready(relayout),
            Input::Run(code) => {
                if !code.is_empty() {
                    let url = host(|h| h.address());
                    self.js().run(&code, &url, false, None);
                }
                host(|h| h.send(Output::Ran));
            }
            Input::Close => {}
            Input::Loaded { load, to, arrived } => {
                if load == host(|h| h.load) {
                    self.arrived(to.0, arrived);
                }
            }
            Input::Script { document, id, text } => host(|h| {
                if document == h.document {
                    let all = h.queue.iter_mut().chain(&mut h.ordered_queue);
                    let mut all = all.chain(&mut h.anytime);
                    if let Some(s) = all.find(|s| s.id == id) {
                        s.text = Some(text);
                    }
                }
            }),
            Input::Sheet { document, url, css } => host(|h| {
                if document == h.document {
                    let event = if css.is_some() { "load" } else { "error" };
                    let d = &h.page.document;
                    let links = d.descendants(ROOT).filter(|n| {
                        d.tag(*n) == "link"
                            && d.attr(*n, "href").is_some_and(|l| h.page.resolve(l) == url)
                    });
                    h.tasks.extend(links.map(|l| Task::Event(l, event)));
                    h.page.sheet_loaded(url, css);
                }
            }),
            Input::Fetched {
                document,
                id,
                answer,
            } => {
                if document == host(|h| h.document) {
                    if let Some(context) = &mut self.engine {
                        let args = natives::answer(id, &answer, context);
                        self.js().call("fetched", &args);
                    }
                }
            }
        }
    }

    fn image_ready(&mut self, relayout: bool) {
        let known: Vec<(Id, bool)> = host(|h| {
            h.dirty |= relayout;
            let base = h.page.base_url();
            let known: Vec<(Id, bool)> = h
                .images
                .iter()
                .filter_map(|(id, src)| Some((*id, paint::image::known_size(src, &base)?)))
                .map(|(id, size)| (id, size.is_some()))
                .collect();
            for (id, _) in &known {
                h.images.remove(id);
            }
            known
        });
        for (id, good) in known {
            let event = if good { "load" } else { "error" };
            self.js().fire(Some(id), event, "event", "");
        }
    }

    /// Everything that does not need an input.
    fn work(&mut self) {
        // First what the user sees.
        self.show();
        // Before the tasks: an import map needs it.
        self.start_engine();
        self.run_tasks();
        self.run_script();
        self.run_timers();
        self.want_sheets();
        self.show();
        if host(|h| std::mem::take(&mut h.check_watchers)) {
            self.js().call("laidOut", &[]);
        }
        let due = self.refresh.take_if(|(t, _)| *t <= Instant::now());
        if let Some((_, url)) = due {
            self.navigate(Navigation::to(url, Action::Replace, true));
        }
    }

    fn show(&mut self) {
        host(|h| {
            if !h.visible {
                return;
            }
            let now = Instant::now();
            let scroll = h.scroll_wanted.is_some() && h.stage != Stage::Loading;
            if h.is_dirty() && (now >= h.next_frame || scroll) {
                let frame = h.render();
                h.send(Output::Frame(Box::new(frame)));
            }
            if let Some(y) = h.scroll_wanted.take_if(|_| scroll) {
                let y = y.min(h.max_scroll()).round();
                if y != h.scroll {
                    h.scroll = y;
                    h.send(Output::ScrollTo(y));
                    h.tasks.push_back(Task::Event(ROOT, "scroll"));
                    h.check_watchers |= h.watching;
                }
            }
        });
    }

    fn run_tasks(&mut self) {
        // Those that these add are for the next turn.
        for _ in 0..host(|h| h.tasks.len()) {
            let Some(task) = host(|h| h.tasks.pop_front()) else {
                return;
            };
            match task {
                Task::Event(id, name) => {
                    let init = if id == ROOT { "{\"bubbles\":true}" } else { "" };
                    self.js().fire(Some(id), name, "event", init);
                }
                Task::Navigate(to) => self.navigate(to),
                Task::Submit { form, by } => forms::submit(&mut self.js(), form, by),
                Task::Focus(id) => input::focus(&mut self.js(), Some(id)),
                Task::Go(n) => self.go(n),
                Task::ImportMap(text) => {
                    let text = JsString::from(text.as_str());
                    self.js().call("importMap", &[text.into()]);
                }
                Task::Reload => self.reload(),
                Task::Restore { from, moved } => {
                    let args = [
                        JsString::from(from.as_str()).into(),
                        JsString::from(host(|h| h.address()).as_str()).into(),
                        moved.into(),
                    ];
                    self.js().call("popstate", &args);
                }
            }
        }
    }

    fn start_engine(&mut self) {
        if !self.engine_wanted {
            return;
        }
        self.engine_wanted = false;
        match engine::create() {
            Ok(context) => self.engine = Some(context),
            Err(e) => host(|h| h.send(Output::Console(format!("error: {e}")))),
        }
        let ids = host(|h| {
            let d = &h.page.document;
            let images = d.all_descendants(ROOT).into_iter();
            let images = images.filter(|n| d.tag(*n) == "img");
            let images = images.filter_map(|n| Some((n, d.attr(n, "src")?.to_string())));
            h.images.extend(images);
            h.started.iter().map(|n| (*n).into()).collect::<Vec<_>>()
        });
        if let Some(context) = &mut self.engine {
            let ids = boa_engine::object::builtins::JsArray::from_iter(ids, context);
            self.js().call("parsed", &[ids.into()]);
        }
    }

    /// Run one script, if there is one ready, and tell how far the page is.
    fn run_script(&mut self) {
        if self.engine.is_none() {
            // Nothing will run.
            let done = host(|h| {
                h.queue.clear();
                h.ordered_queue.clear();
                h.anytime.clear();
                let done = h.stage != Stage::Complete;
                h.stage = Stage::Complete;
                done
            });
            if done {
                host(|h| h.send(Output::Loading(false)));
            }
            return;
        }
        let next = host(|h| {
            for queue in [&mut h.queue, &mut h.ordered_queue] {
                if queue.front().is_some_and(|s| s.text.is_some()) {
                    return queue.pop_front();
                }
            }
            h.next_anytime().map(|i| h.anytime.remove(i))
        });
        if let Some(script) = next {
            return self.js().finish(script);
        }
        let stage = host(|h| {
            let waiting = !h.anytime.is_empty() || !h.ordered_queue.is_empty();
            h.stage = match h.stage {
                Stage::Loading if h.queue.is_empty() => Stage::Interactive,
                Stage::Interactive if !waiting && h.queue.is_empty() => Stage::Complete,
                _ => return None,
            };
            Some(h.stage)
        });
        if let Some(stage) = stage {
            let name = if stage == Stage::Complete {
                "complete"
            } else {
                "interactive"
            };
            self.js().call("ready", &[JsString::from(name).into()]);
            self.js().flush_written(None);
            if stage == Stage::Complete {
                host(|h| h.send(Output::Loading(false)));
            } else {
                // Look again at once.
                self.run_script();
            }
        }
    }

    fn run_timers(&mut self) {
        let now = Instant::now();
        let due: Vec<u32> = host(|h| {
            let mut due = Vec::new();
            while let Some(first) = h.timers.first_entry() {
                if first.key().0 > now {
                    break;
                }
                due.push(first.remove());
            }
            let ids = due.iter().map(|t| t.id).collect();
            for t in due {
                if let Some(every) = t.repeat {
                    h.timers.insert((now + every, t.id), t);
                }
            }
            ids
        });
        for id in due {
            self.js().call("timer", &[id.into()]);
            if host(|h| h.stopped()) {
                return;
            }
        }
    }

    fn want_sheets(&mut self) {
        host(|h| {
            if h.shown == Some(h.page.document.version()) && h.stage == Stage::Complete {
                return;
            }
            for url in h.page.missing_sheets() {
                if !h.sheets_asked.insert(url.clone()) {
                    continue;
                }
                let (page, viewport) = (h.page.url.clone(), h.page.viewport);
                let (sender, document) = (h.sender.clone(), h.document);
                h.pool.run(move || {
                    let css = load_sheet(&url, viewport, &|u| engine::load_text(u, &page));
                    let _ = sender.send(Input::Sheet { document, url, css });
                });
            }
        });
    }

    // ---- Navigation

    fn reload(&mut self) {
        host(|h| h.stop.store(false, Ordering::Relaxed));
        net::cache::clear();
        let url = host(|h| h.page.url.clone());
        self.load(Navigation::to(url, Action::Replace, false));
    }

    fn go(&mut self, by: i32) {
        host(|h| h.stop.store(false, Ordering::Relaxed));
        let target = host(|h| {
            if by == 0 {
                return None;
            }
            let at = usize::try_from(h.at as i64 + i64::from(by)).ok()?;
            let e = h.history.get(at)?;
            Some((at, e.url.clone(), e.document == h.document))
        });
        match target {
            None if by == 0 => self.reload(),
            None => {}
            Some((at, _, true)) => host(|h| {
                let (now, up) = (h.at, h.scroll);
                h.history[now].scroll = up;
                let from = h.address();
                h.at = at;
                h.page.url.clone_from(&h.history[at].url);
                h.scroll_wanted = Some(h.history[at].scroll);
                h.send(Output::Url(h.address()));
                tell_history(h);
                h.tasks.push_back(Task::Restore { from, moved: true });
            }),
            Some((at, url, false)) => self.load(Navigation::to(url, Action::Traverse(at), false)),
        }
    }

    fn navigate(&mut self, mut to: Navigation) {
        if let Some(code) = to.url.strip_prefix("javascript:") {
            if to.by_page {
                let code = code.to_string();
                input::run_link(&mut self.js(), &code);
            }
            return;
        }
        if let Some(path) = to.url.strip_prefix("file:///") {
            to.url = path.to_string();
        }
        let old = host(|h| h.page.url.clone());
        let web = net::is_url(&to.url);
        let path = std::path::Path::new(&to.url);
        if !web && to.url != "about:blank" && !path.is_absolute() {
            return; // Mail, telephone and the like.
        }
        if to.by_page && !web && net::is_url(&old) && to.url != "about:blank" {
            // The web has no business with the files of this computer.
            return;
        }
        let here = to.body.is_none()
            && to.url.contains('#')
            && without_fragment(&to.url) == without_fragment(&old);
        if !here {
            return self.load(to);
        }
        host(|h| {
            let from = h.address();
            if to.url != old {
                h.page.url.clone_from(&to.url);
                let entry = Entry {
                    url: to.url.clone(),
                    state: String::new(),
                    scroll: 0.0,
                    document: h.document,
                };
                if to.action == Action::Replace {
                    let at = h.at;
                    h.history[at] = entry;
                } else {
                    natives::push_entry(h, entry);
                }
                h.send(Output::Url(h.address()));
                tell_history(h);
                h.tasks.push_back(Task::Restore { from, moved: false });
            }
            scroll_to_fragment(h);
        });
    }

    fn load(&mut self, to: Navigation) {
        self.refresh = None;
        host(|h| {
            h.load += 1;
            let (load, page, viewport) = (h.load, h.page.url.clone(), h.page.viewport);
            let sender = h.sender.clone();
            h.send(Output::Loading(true));
            let asked = Box::new(Asked(to.clone()));
            let started = std::thread::Builder::new()
                .name("page-load".into())
                .stack_size(LOAD_STACK)
                .spawn(move || {
                    let get = AssertUnwindSafe(|| load::load(&to, &page, viewport));
                    let arrived = catch_unwind(get).unwrap_or(Arrived::Nothing);
                    let to = asked;
                    let _ = sender.send(Input::Loaded { load, to, arrived });
                });
            if started.is_err() {
                h.send(Output::Loading(false));
            }
        });
    }

    fn arrived(&mut self, to: Navigation, arrived: Arrived) {
        let loaded = match arrived {
            Arrived::Page(p) => *p,
            Arrived::File { name, body } => {
                return host(|h| {
                    h.send(Output::Loading(false));
                    h.send(Output::Download { name, body });
                });
            }
            Arrived::Nothing => return host(|h| h.send(Output::Loading(false))),
        };
        self.leave();
        host(|h| h.entry = None);
        if let Some(old) = self.engine.take() {
            drop(old);
            boa_engine::gc::force_collect();
        }
        let ids = host(|h| {
            let old = (h.address(), h.document);
            let mut page = Page::new(loaded.document, &loaded.url, h.page.viewport);
            page.sheets = loaded.sheets;
            h.replace_page(page);
            h.referrer = match (to.by_page, host::origin(&old.0)) {
                (true, o) if o == host::origin(&loaded.url) => old.0,
                (true, o) if o != "null" => o + "/",
                _ => String::new(),
            };
            let mut entry = Entry {
                url: loaded.url,
                state: String::new(),
                scroll: 0.0,
                document: h.document,
            };
            match to.action {
                Action::Push if !h.history.is_empty() => natives::push_entry(h, entry),
                Action::Traverse(at) if at < h.history.len() => {
                    let e = &h.history[at];
                    h.scroll_wanted = Some(e.scroll);
                    entry.state.clone_from(&e.state);
                    h.history[at] = entry;
                    h.at = at;
                }
                _ if h.history.is_empty() => h.history.push(entry),
                _ => {
                    let at = h.at;
                    h.history[at] = entry;
                }
            }
            h.send(Output::NewPage);
            h.send(Output::Url(h.address()));
            tell_history(h);
            let d = &h.page.document;
            let all = d.descendants(ROOT).filter(|n| d.tag(*n) == "script");
            all.collect::<Vec<Id>>()
        });
        self.refresh = host(|h| refresh_of(h));
        self.queue_scripts(ids);
        host(|h| {
            h.note_handlers(ROOT);
            let d = &h.page.document;
            let code = d.descendants(ROOT).any(|n| {
                let href = d.attr(n, "href").unwrap_or("");
                href.starts_with("javascript:")
            });
            self.engine_wanted =
                code || !h.listening.is_empty() || !h.queue.is_empty() || !h.anytime.is_empty();
            let auto = d
                .descendants(ROOT)
                .find(|n| d.attr(*n, "autofocus").is_some());
            if let Some(a) = auto {
                h.tasks.push_back(Task::Focus(a));
            }
            if h.scroll_wanted.is_none() && h.page.url.contains('#') {
                scroll_to_fragment(h);
            }
        });
    }

    /// The scripts of the page, in the order in which they will run.
    fn queue_scripts(&mut self, ids: Vec<Id>) {
        let mut deferred = Vec::new();
        let mut blocking = None;
        for id in ids {
            let has = |name: &str| host(|h| h.page.document.attr(id, name).is_some());
            let (external, defer, any) = (has("src"), has("defer"), has("async"));
            let Some(mut s) = engine::prepare(id) else {
                continue;
            };
            if any && (external || s.module) {
                // The page is not read further than a script that blocks it.
                s.after = blocking;
                host(|h| h.anytime.push(s));
            } else if s.module || (defer && external) {
                deferred.push(s);
            } else {
                blocking = Some(id);
                host(|h| h.queue.push_back(s));
            }
        }
        host(|h| h.queue.extend(deferred));
    }

    /// The document is about to go away.
    fn leave(&mut self) {
        for event in ["pagehide", "unload"] {
            self.js().fire(None, event, "event", "");
        }
    }
}

fn scroll_to_fragment(h: &mut Host) {
    let name = h
        .page
        .url
        .split_once('#')
        .map_or("", |(_, f)| f)
        .to_string();
    let decoded = input::percent_decode(&name);
    let decoded = String::from_utf8_lossy(&decoded).into_owned();
    let d = &h.page.document;
    let anchor = |n: &Id| d.tag(*n) == "a" && d.attr(*n, "name") == Some(&decoded);
    let found = d
        .by_id(&name)
        .or_else(|| d.by_id(&decoded))
        .or_else(|| d.descendants(ROOT).find(anchor));
    match found {
        Some(id) => natives::scroll_into_view(h, id, "start"),
        None if name.is_empty() || name == "top" => h.scroll_wanted = Some(0.0),
        None => {}
    }
}

/// Where `<meta http-equiv=refresh>` leads, and when.
fn refresh_of(h: &Host) -> Option<(Instant, String)> {
    let d = &h.page.document;
    let meta = d.descendants(ROOT).find(|n| {
        let kind = d.attr(*n, "http-equiv").unwrap_or("");
        d.tag(*n) == "meta" && kind.eq_ignore_ascii_case("refresh")
    })?;
    let content = d.attr(meta, "content")?;
    let (wait, rest) = content.split_once([';', ',']).unwrap_or((content, ""));
    let wait: f32 = wait.trim().parse().ok()?;
    let rest = rest.trim();
    let url = match rest.get(..3) {
        Some(u) if u.eq_ignore_ascii_case("url") => rest[3..].trim_start().trim_start_matches('='),
        _ => rest,
    };
    let url = url.trim().trim_matches(['"', '\'']);
    let url = if url.is_empty() {
        h.page.url.clone()
    } else {
        h.resolve(url)
    };
    let wait = Duration::from_secs_f32(wait.clamp(0.0, 86_400.0));
    Some((Instant::now() + wait, url))
}
