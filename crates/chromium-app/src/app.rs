//! The window: tabs, what happens to them, and when they rest.

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::anyhow;
use paint::image::Image;
use paint::paint::{Canvas, FontRasterizer, PaintCommand};
use softbuffer::{Context, Surface};
use windows::Win32::Foundation::HWND;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorIcon, Fullscreen, Theme, Window, WindowId};

use crate::address::normalize;
use crate::bar::{Bar, Hit, Label};
use crate::engine::{Engine, Event, Id, News, Page, Popup};
use crate::frame::{self, Item};
use crate::keys::{shortcut, Command, Mods};
use crate::rest::{self, Hidden, Rest, Step};
use crate::store::{bare, is_web, Place, Store};
use crate::{pages, shield, Args};

/// Sites on the page of a new tab.
const TILES: usize = 8;
/// Closed tabs that can be opened again.
const CLOSED: usize = 25;
const LITE: &str = "rusty-browser-lite.exe";

#[derive(Clone)]
enum Load {
    Address(String),
    History,
    Problem(String),
}

#[derive(Default)]
struct Tab {
    id: Id,
    /// Empty: the page of a new tab, which is drawn by us.
    url: String,
    title: String,
    icon: Option<Arc<Image>>,
    loading: bool,
    back: bool,
    forward: bool,
    /// `None` while the tab rests, or has nothing open.
    page: Option<Page>,
    creating: bool,
    /// To be opened as soon as there is a page.
    pending: Option<Load>,
    popup: Option<Popup>,
    /// Shows one of our own pages, which may give orders.
    ours: bool,
    hidden: Option<Instant>,
    rest: Rest,
    check: Option<Instant>,
    /// The page came, and not an error in its place.
    opened: bool,
    dirty: bool,
    downloading: bool,
    /// Last address written in the history.
    recorded: String,
}

impl Tab {
    fn is_start(&self) -> bool {
        self.url.is_empty() && self.page.is_none() && !self.creating && self.pending.is_none()
    }

    fn name(&self) -> &str {
        match (&*self.title, &*self.url) {
            ("", "") => "Nova guia",
            ("", url) => bare(url),
            (title, _) => title,
        }
    }
}

enum State {
    Off,
    Starting,
    On(Engine),
}

struct Screen {
    window: Rc<Window>,
    handle: HWND,
    surface: Surface<Rc<Window>, Rc<Window>>,
}

struct App {
    send: crate::engine::Send,
    data: PathBuf,
    addresses: Vec<String>,
    screen: Option<Screen>,
    engine: State,
    /// The blocker was asked to be on or off: pages may load.
    shielded: bool,
    reload_after: bool,
    last_crash: Option<Instant>,
    store: Store,
    tabs: Vec<Tab>,
    active: usize,
    last_id: Id,
    closed: Vec<Place>,
    bar: Bar,
    painted: Vec<PaintCommand>,
    pointer: (f32, f32),
    modifiers: ModifiersState,
    dragging: bool,
    selecting: bool,
    last_click: Option<Instant>,
    full: bool,
    minimized: bool,
    /// Another window hides all of this one: pages do not draw.
    covered: bool,
    /// When to see whether that changed.
    look: Option<Instant>,
    quit: bool,
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let base = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let data = args
        .data
        .or_else(|| Some(base("LOCALAPPDATA")?.join("rusty-browser")))
        .ok_or_else(|| anyhow!("não há uma pasta para guardar os dados; use --data"))?;
    let events = EventLoop::<Event>::with_user_event().build()?;
    let proxy: EventLoopProxy<Event> = events.create_proxy();
    let mut app = App {
        send: Rc::new(move |e| {
            let _ = proxy.send_event(e);
        }),
        store: Store::open(&data),
        data,
        addresses: args.addresses,
        screen: None,
        engine: State::Off,
        shielded: false,
        reload_after: false,
        last_crash: None,
        tabs: Vec::new(),
        active: 0,
        last_id: 0,
        closed: Vec::new(),
        bar: Bar::default(),
        painted: Vec::new(),
        pointer: (-1.0, -1.0),
        modifiers: ModifiersState::empty(),
        dragging: false,
        selecting: false,
        last_click: None,
        full: false,
        minimized: false,
        covered: false,
        look: None,
        quit: false,
    };
    events.run_app(&mut app)?;
    Ok(())
}

fn decode(png: &[u8], side: u32) -> Option<Arc<Image>> {
    let icon = image::load_from_memory(png).ok()?;
    let icon = icon.resize_exact(side, side, image::imageops::FilterType::Triangle);
    Some(Arc::new(Image {
        width: side,
        height: side,
        pixels: icon.into_rgba8().into_raw(),
    }))
}

impl App {
    // ---- Tabs

    fn add_tab(&mut self, at: usize, url: &str, title: &str) -> usize {
        self.last_id += 1;
        let at = at.min(self.tabs.len());
        self.tabs.insert(
            at,
            Tab {
                id: self.last_id,
                url: url.to_string(),
                title: title.to_string(),
                ..Tab::default()
            },
        );
        if at <= self.active && self.tabs.len() > 1 {
            self.active += 1;
        }
        at
    }

    fn new_tab(&mut self) {
        let at = self.add_tab(self.tabs.len(), "", "");
        self.go_to(at);
    }

    fn go_to(&mut self, i: usize) {
        self.active = i.min(self.tabs.len() - 1);
        let tab = &mut self.tabs[self.active];
        let resting = tab.page.is_none() && !tab.creating && tab.pending.is_none();
        if resting && !tab.url.is_empty() {
            tab.pending = Some(Load::Address(tab.url.clone()));
        }
        self.show_address();
        self.pump(self.active);
        self.arrange();
        if self.tabs[self.active].is_start() {
            self.focus_bar();
        } else {
            self.focus_page();
        }
    }

    fn close(&mut self, i: usize) {
        let tab = self.tabs.remove(i);
        if is_web(&tab.url) {
            self.closed.push(Place {
                url: tab.url.clone(),
                title: tab.title.clone(),
            });
            let extra = self.closed.len().saturating_sub(CLOSED);
            self.closed.drain(..extra);
        }
        if let Some(p) = tab.popup {
            p.refuse();
        }
        if self.tabs.is_empty() {
            self.quit = true;
            self.save_session();
            return;
        }
        if i < self.active {
            self.active -= 1;
        } else if i == self.active {
            self.go_to(i);
        }
        self.arrange();
        self.save_session();
    }

    fn save_session(&self) {
        let open = self.tabs.iter().filter(|t| is_web(&t.url));
        let places: Vec<Place> = open
            .map(|t| Place {
                url: t.url.clone(),
                title: t.title.clone(),
            })
            .collect();
        self.store.save_session(&places);
    }

    fn open(&mut self, i: usize, load: Load) {
        let tab = &mut self.tabs[i];
        match &load {
            Load::Address(a) => tab.url = a.clone(),
            Load::History => tab.url = "rusty://history".into(),
            Load::Problem(_) => {}
        }
        tab.pending = Some(load);
        tab.loading = true;
        self.show_address();
        self.pump(i);
        self.arrange();
        if i == self.active {
            self.focus_page();
        }
    }

    /// Do what a tab waits for, if it can be done now.
    fn pump(&mut self, i: usize) {
        let tab = &mut self.tabs[i];
        if tab.pending.is_none() && tab.popup.is_none() {
            return;
        }
        if let Some(page) = &tab.page {
            if !self.shielded {
                return;
            }
            let Some(load) = tab.pending.take() else {
                return;
            };
            tab.ours = !matches!(load, Load::Address(_));
            match load {
                Load::Address(a) => {
                    if !page.open(&a) {
                        tab.ours = true;
                        page.open_html(&pages::problem(&format!("Endereço inválido: {a}")));
                    }
                }
                Load::History => page.open_html(&pages::history(&self.store)),
                Load::Problem(m) => page.open_html(&pages::problem(&m)),
            }
            return;
        }
        if tab.creating {
            return;
        }
        let Some(screen) = &self.screen else { return };
        match &self.engine {
            State::Starting => {}
            State::Off => {
                self.engine = State::Starting;
                let data = self.data.join("chromium");
                if let Err(e) = Engine::start(&data, Rc::clone(&self.send)) {
                    (self.send)(Event::Ready(Err(e)));
                }
            }
            State::On(engine) => {
                let send = Rc::clone(&self.send);
                tab.creating = engine.new_page(screen.handle, tab.id, send).is_ok();
            }
        }
    }

    fn pump_all(&mut self) {
        for i in 0..self.tabs.len() {
            self.pump(i);
        }
    }

    /// Put the page of the active tab in its place, and let the others rest.
    fn arrange(&mut self) {
        self.update_bar();
        let Some(screen) = &self.screen else { return };
        let size = screen.window.inner_size();
        let top = if self.full { 0 } else { self.top() };
        let now = Instant::now();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let Some(page) = &tab.page else { continue };
            if i == self.active && !self.minimized && !self.covered {
                let (w, h) = (size.width as i32, size.height as i32);
                page.place(0, top, w, h - top);
                if tab.hidden.take().is_some() {
                    page.show();
                }
                tab.rest = Rest::Awake;
                tab.check = None;
            } else if tab.hidden.is_none() {
                tab.hidden = Some(now);
                tab.check = Some(now);
                page.hide();
            }
        }
        self.repaint();
    }

    /// Hide the page if the window is covered, and still is after a while:
    /// changing windows with the keyboard covers it for a moment.
    fn look(&mut self, waited: bool) {
        let Some(screen) = &self.screen else { return };
        let covered = !self.minimized && frame::is_covered(screen.handle);
        let wait = if self.covered { 1 } else { 2 };
        self.look = covered.then(|| Instant::now() + Duration::from_secs(wait));
        if covered != self.covered && (waited || !covered) {
            self.covered = covered;
            self.arrange();
        }
    }

    /// Take the next step of the tabs whose time has come. Returns when to
    /// look again.
    fn rest(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let mut unloaded = false;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let due = tab.check.is_some_and(|t| t <= now);
            let (Some(page), Some(since), true) = (&tab.page, tab.hidden, due) else {
                continue;
            };
            let mut h = Hidden {
                since: now - since,
                rest: tab.rest,
                audible: false,
                keep: tab.dirty || tab.downloading || tab.ours || i == self.active,
            };
            let mut step = rest::next(h);
            if !matches!(step, Step::Wait(_) | Step::Never) && page.is_audible() {
                h.audible = true;
                step = rest::next(h);
            }
            tab.check = match step {
                Step::Ask => {
                    page.ask(tab.id, &self.send);
                    tab.rest = Rest::Asked;
                    Some(now)
                }
                Step::Suspend => {
                    page.suspend();
                    tab.rest = Rest::Suspended;
                    Some(now)
                }
                Step::Unload => {
                    tab.page = None;
                    tab.hidden = None;
                    tab.loading = false;
                    unloaded = true;
                    None
                }
                Step::Wait(until) => Some(since + until),
                Step::Never => None,
            };
        }
        if unloaded {
            self.repaint();
        }
        self.tabs.iter().filter_map(|t| t.check).min()
    }

    // ---- What the pages say

    fn news(&mut self, id: Id, news: News) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            if let News::Popup(p) = news {
                p.refuse();
            }
            return;
        };
        let active = i == self.active;
        let side = (16.0 * self.bar.scale).round() as u32;
        let tab = &mut self.tabs[i];
        match news {
            News::Address(url) => {
                if !tab.ours && url != "about:blank" {
                    tab.url = url;
                    if active && !self.bar.focused {
                        self.show_address();
                    }
                }
            }
            News::Title(title) => {
                tab.title = title;
                self.record(i);
            }
            News::Started(url) => {
                if is_web(&url) || url.starts_with("file:") {
                    // Out of our own page: it gives no more orders.
                    tab.ours = false;
                    if bare(&url).split('/').next() != bare(&tab.url).split('/').next() {
                        tab.icon = None;
                    }
                }
                tab.loading = true;
                tab.opened = false;
                tab.dirty = false;
            }
            News::Finished(opened) => {
                tab.loading = false;
                tab.opened = opened;
                self.record(i);
                self.save_session();
            }
            News::Ways { back, forward } => (tab.back, tab.forward) = (back, forward),
            News::Icon(png) => tab.icon = decode(&png, side),
            News::Popup(popup) => {
                let background = popup.background;
                let at = self.add_tab(i + 1, "", "");
                self.tabs[at].popup = Some(popup);
                self.tabs[at].loading = true;
                self.pump(at);
                if !background {
                    self.active = at;
                    self.show_address();
                }
                self.arrange();
            }
            News::FullScreen(on) => {
                if active {
                    self.set_full(on);
                }
            }
            News::Order(order) => {
                if tab.ours && order.starts_with("rusty://clear-history") {
                    self.store.clear_history();
                    self.open(i, Load::History);
                }
            }
            News::Download => tab.downloading = true,
            News::Answer(holds) => {
                tab.dirty = holds.typed;
                let idle = !holds.busy && !tab.loading && tab.rest == Rest::Asked;
                if let (true, Some(page)) = (idle, &tab.page) {
                    if !page.is_audible() {
                        page.suspend();
                        tab.rest = Rest::Suspended;
                        tab.check = Some(Instant::now());
                    }
                }
            }
            News::Close => self.close(i),
            News::Focused => {
                if active && self.bar.focused {
                    self.show_address();
                }
            }
            News::Crashed { everything: false } => {
                self.open(
                    i,
                    Load::Problem(
                        "A página parou de responder. Recarregue para tentar de novo.".into(),
                    ),
                );
            }
            News::Crashed { everything: true } => self.engine_died(),
        }
        self.repaint();
    }

    fn engine_died(&mut self) {
        if matches!(self.engine, State::Off) {
            return;
        }
        self.engine = State::Off;
        self.shielded = false;
        for tab in &mut self.tabs {
            tab.page = None;
            tab.creating = false;
            tab.loading = false;
            tab.hidden = None;
            tab.check = None;
        }
        // Once: if it dies again at once, trying forever helps nobody.
        let again = self
            .last_crash
            .is_some_and(|t| t.elapsed() < Duration::from_secs(30));
        self.last_crash = Some(Instant::now());
        if !again {
            self.go_to(self.active);
        }
    }

    fn record(&mut self, i: usize) {
        let tab = &mut self.tabs[i];
        if tab.opened && !tab.title.is_empty() && tab.url != tab.recorded {
            tab.recorded = tab.url.clone();
            self.store.visited(&tab.url, &tab.title);
        }
    }

    // ---- Toolbar

    fn show_address(&mut self) {
        let url = &self.tabs[self.active].url;
        self.bar.field.set(url);
        self.bar.focused = false;
        self.selecting = false;
    }

    fn focus_bar(&mut self) {
        self.bar.focused = true;
        self.bar.field.select_all();
        if let Some(s) = &self.screen {
            frame::focus(s.handle);
        }
    }

    fn focus_page(&mut self) {
        self.bar.focused = false;
        if let Some(p) = &self.tabs[self.active].page {
            p.focus();
        }
    }

    fn command(&mut self, command: Command) {
        let count = self.tabs.len();
        match command {
            Command::NewTab => self.new_tab(),
            Command::CloseTab => self.close(self.active),
            Command::ReopenTab => {
                if let Some(p) = self.closed.pop() {
                    let at = self.add_tab(self.active + 1, &p.url, &p.title);
                    self.go_to(at);
                }
            }
            Command::NextTab => self.go_to((self.active + 1) % count),
            Command::PreviousTab => self.go_to((self.active + count - 1) % count),
            Command::GoToTab(n) if n < count || n == usize::MAX => self.go_to(n),
            Command::GoToTab(_) => {}
            Command::Address => {
                if !self.full {
                    self.focus_bar();
                }
            }
            Command::Reload => {
                let tab = &self.tabs[self.active];
                match &tab.page {
                    Some(p) if tab.loading => p.stop(),
                    Some(p) if !tab.ours => p.reload(),
                    _ if tab.url == "rusty://history" => self.open(self.active, Load::History),
                    _ if tab.url.is_empty() => {}
                    _ => self.open(self.active, Load::Address(tab.url.clone())),
                }
            }
            Command::Back => self.with_page(Page::back),
            Command::Forward => self.with_page(Page::forward),
            Command::Bookmark => {
                let tab = &self.tabs[self.active];
                if is_web(&tab.url) {
                    self.store.toggle_bookmark(&tab.url, tab.name());
                    self.arrange();
                }
            }
            Command::History => {
                if !self.tabs[self.active].is_start() {
                    self.new_tab();
                }
                self.open(self.active, Load::History);
            }
            Command::Downloads => self.with_page(Page::downloads),
            Command::FullScreen => self.set_full(!self.full),
        }
        self.repaint();
    }

    fn with_page(&self, f: impl FnOnce(&Page)) {
        if let Some(p) = &self.tabs[self.active].page {
            f(p);
        }
    }

    fn set_full(&mut self, on: bool) {
        self.full = on;
        if let Some(s) = &self.screen {
            frame::set_full_screen(s.handle, on);
            let mode = on.then_some(Fullscreen::Borderless(None));
            s.window.set_fullscreen(mode);
        }
        self.arrange();
    }

    fn menu(&mut self) {
        let Some(screen) = &self.screen else { return };
        let entry = |id, label: &str, checked| Item::Entry {
            id,
            label: label.to_string(),
            checked,
        };
        let marked = self.store.is_bookmark(&self.tabs[self.active].url);
        let lite = self.lite().is_some();
        let mut items = vec![
            entry(1, "Nova guia\tCtrl+T", false),
            entry(2, "Reabrir guia fechada\tCtrl+Shift+T", false),
            Item::Line,
            entry(3, "Histórico\tCtrl+H", false),
            entry(4, "Downloads\tCtrl+J", false),
            entry(5, "Nos favoritos\tCtrl+D", marked),
            entry(6, "Tela cheia\tF11", false),
            Item::Line,
            entry(7, "Bloquear anúncios e rastreadores", self.store.shield),
        ];
        if lite {
            items.push(entry(8, "Abrir no modo leve", false));
        }
        items.extend([Item::Line, entry(9, "Sair", false)]);
        let at = |v: f32| (v * self.bar.scale) as i32;
        let (right, top) = (at(self.bar.width - 6.0), at(82.0));
        match frame::menu(screen.handle, right, top, &items) {
            Some(1) => self.command(Command::NewTab),
            Some(2) => self.command(Command::ReopenTab),
            Some(3) => self.command(Command::History),
            Some(4) => self.command(Command::Downloads),
            Some(5) => self.command(Command::Bookmark),
            Some(6) => self.command(Command::FullScreen),
            Some(7) => {
                self.store.shield = !self.store.shield;
                self.store.save_settings();
                self.reload_after = true;
                self.set_shield();
            }
            Some(8) => {
                let url = &self.tabs[self.active].url;
                if let Some(program) = self.lite() {
                    let url = is_web(url).then_some(url);
                    let _ = std::process::Command::new(program).args(url).spawn();
                }
            }
            Some(9) => {
                self.save_session();
                self.quit = true;
            }
            _ => {}
        }
    }

    /// The browser with the engine made in Rust, if it is there.
    fn lite(&self) -> Option<PathBuf> {
        let path = std::env::current_exe().ok()?.with_file_name(LITE);
        path.is_file().then_some(path)
    }

    /// Ask any page: it counts for all of them.
    fn set_shield(&self) {
        let Some(page) = self.tabs.iter().find_map(|t| t.page.as_ref()) else {
            return;
        };
        let dir = if self.store.shield {
            shield::install(&self.data).ok()
        } else {
            None
        };
        page.set_shield(dir.as_deref(), Rc::clone(&self.send));
    }

    // ---- Pointer and keyboard

    fn press(&mut self, button: MouseButton) {
        let (x, y) = self.pointer;
        let hit = self.bar.hit(x, y);
        if button == MouseButton::Middle {
            match hit {
                Hit::Tab(i) | Hit::CloseTab(i) => self.close(i),
                Hit::Bookmark(i) => {
                    let p = self.store.bookmarks[i].clone();
                    let at = self.add_tab(self.active + 1, &p.url, &p.title);
                    self.open(at, Load::Address(p.url));
                }
                _ => {}
            }
            return self.repaint();
        }
        if button != MouseButton::Left {
            return;
        }
        let double = self
            .last_click
            .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
        self.last_click = Some(Instant::now());
        match hit {
            Hit::Tab(i) => {
                if i != self.active {
                    self.go_to(i);
                }
                self.dragging = true;
            }
            Hit::CloseTab(i) => self.close(i),
            Hit::NewTab => self.new_tab(),
            Hit::Back => self.command(Command::Back),
            Hit::Forward => self.command(Command::Forward),
            Hit::Reload => self.command(Command::Reload),
            Hit::Star => self.command(Command::Bookmark),
            Hit::Downloads => self.command(Command::Downloads),
            Hit::Search => self.focus_bar(),
            Hit::Address(at) => {
                if !self.bar.focused || double {
                    self.focus_bar();
                } else {
                    self.bar.field.go(at, self.modifiers.shift_key());
                    self.selecting = true;
                }
            }
            Hit::Bookmark(i) => {
                let url = self.store.bookmarks[i].url.clone();
                self.open(self.active, Load::Address(url));
            }
            Hit::Tile(i) => {
                if let Some(p) = self.store.favorites(TILES).into_iter().nth(i) {
                    self.open(self.active, Load::Address(p.url));
                }
            }
            // These act when the button is released, as everywhere.
            Hit::Menu | Hit::Minimize | Hit::Maximize | Hit::Close | Hit::Nothing => {}
        }
        self.repaint();
    }

    fn release(&mut self) {
        let was_dragging = std::mem::take(&mut self.dragging);
        self.selecting = false;
        if was_dragging {
            return;
        }
        let Some(screen) = &self.screen else { return };
        match self.bar.hit(self.pointer.0, self.pointer.1) {
            Hit::Menu => self.menu(),
            Hit::Minimize => screen.window.set_minimized(true),
            Hit::Maximize => screen.window.set_maximized(!screen.window.is_maximized()),
            Hit::Close => {
                self.save_session();
                self.quit = true;
            }
            _ => {}
        }
        self.repaint();
    }

    fn point(&mut self, at: PhysicalPosition<f64>) {
        let scale = f64::from(self.bar.scale);
        self.pointer = ((at.x / scale) as f32, (at.y / scale) as f32);
        if self.dragging {
            let to = self.bar.place_of(self.pointer.0);
            if to != self.active {
                let tab = self.tabs.remove(self.active);
                self.tabs.insert(to, tab);
                self.active = to;
            }
        }
        if self.selecting {
            let at = self.bar.character(self.pointer.0);
            self.bar.field.go(at, true);
        }
        let hit = self.bar.hit(self.pointer.0, self.pointer.1);
        if let Some(s) = &self.screen {
            let text = matches!(hit, Hit::Address(_) | Hit::Search);
            s.window.set_cursor(if text {
                CursorIcon::Text
            } else {
                CursorIcon::Default
            });
        }
        // Moving along the text changes nothing that is seen.
        self.bar.over = Some(match hit {
            Hit::Address(_) => Hit::Nothing,
            hit => hit,
        });
        self.repaint();
    }

    fn key(&mut self, event: &KeyEvent) {
        let m = Mods {
            ctrl: self.modifiers.control_key(),
            shift: self.modifiers.shift_key(),
            alt: self.modifiers.alt_key(),
        };
        let plain = event.key_without_modifiers();
        if let Some(command) = code(&plain).and_then(|k| shortcut(k, m)) {
            return self.command(command);
        }
        if !self.bar.focused {
            return;
        }
        let field = &mut self.bar.field;
        match &plain {
            Key::Named(NamedKey::Enter) => {
                let typed = field.text().trim().to_string();
                if !typed.is_empty() {
                    let to = if m.ctrl && !typed.contains(['.', ' ']) {
                        format!("https://www.{typed}.com")
                    } else {
                        normalize(&typed)
                    };
                    if m.alt {
                        self.new_tab();
                    }
                    let load = match &*typed {
                        "rusty://history" => Load::History,
                        _ => Load::Address(to),
                    };
                    self.open(self.active, load);
                }
            }
            Key::Named(NamedKey::Escape) => {
                self.show_address();
                if self.tabs[self.active].is_start() {
                    self.focus_bar();
                } else {
                    self.focus_page();
                }
            }
            Key::Named(NamedKey::Backspace) => field.erase(false),
            Key::Named(NamedKey::Delete) => field.erase(true),
            Key::Named(NamedKey::ArrowLeft) => field.step(false, m.shift),
            Key::Named(NamedKey::ArrowRight) => field.step(true, m.shift),
            Key::Named(NamedKey::Home) => field.go(0, m.shift),
            Key::Named(NamedKey::End) => field.go(usize::MAX, m.shift),
            Key::Character(c) if m.ctrl && !m.alt => match &**c {
                "a" => field.select_all(),
                "c" | "x" => {
                    let text = field.selected().to_string();
                    if !text.is_empty() {
                        let copied = arboard::Clipboard::new().and_then(|mut b| b.set_text(text));
                        if c == "x" && copied.is_ok() {
                            field.insert("");
                        }
                    }
                }
                "v" => {
                    if let Ok(t) = arboard::Clipboard::new().and_then(|mut b| b.get_text()) {
                        field.insert(t.trim());
                    }
                }
                _ => {}
            },
            _ => {
                if let Some(t) = &event.text {
                    if t.chars().any(|c| !c.is_control()) {
                        field.insert(t);
                        if field.is_at_end() {
                            if let Some(rest) = self.store.complete(field.text()) {
                                field.suggest(&rest);
                            }
                        }
                    }
                }
            }
        }
        self.repaint();
    }

    // ---- Drawing

    /// First row of the page, in pixels.
    fn top(&self) -> i32 {
        (self.bar.bottom() * self.bar.scale).round() as i32
    }

    fn update_bar(&mut self) {
        let Some(screen) = &self.screen else { return };
        let size = screen.window.inner_size();
        let bar = &mut self.bar;
        bar.scale = screen.window.scale_factor() as f32;
        bar.width = size.width as f32 / bar.scale;
        bar.height = size.height as f32 / bar.scale;
        bar.maximized = screen.window.is_maximized();
        bar.active = self.active;
        let label = |t: &Tab| Label {
            title: t.name().to_string(),
            icon: t.icon.clone(),
            loading: t.loading,
            asleep: !t.url.is_empty() && !t.creating && t.page.is_none(),
        };
        bar.tabs = self.tabs.iter().map(label).collect();
        let tab = &self.tabs[self.active];
        (bar.back, bar.forward, bar.loading) = (tab.back, tab.forward, tab.loading);
        bar.starred = self.store.is_bookmark(&tab.url);
        let names = self.store.bookmarks.iter().map(|p| p.title.clone());
        bar.bookmarks = names.collect();
        if !tab.is_start() {
            bar.tiles = None;
        } else if bar.tiles.is_none() {
            let site = |p: &Place| bare(&p.url).split('/').next().unwrap_or("").to_string();
            bar.tiles = Some(self.store.favorites(TILES).iter().map(site).collect());
        }
        let (left, right, height) = bar.grip();
        let pixels = |v: f32| (v * bar.scale).round() as i32;
        frame::set_grip(pixels(left), pixels(right), pixels(height));
        screen
            .window
            .set_title(&format!("{} - Rusty Browser", tab.name()));
    }

    fn repaint(&mut self) {
        if self.quit || self.minimized || self.full {
            return;
        }
        self.update_bar();
        let commands = self.bar.draw();
        if commands != self.painted {
            self.painted = commands;
            self.present();
        }
    }

    fn present(&mut self) {
        let start = self.bar.tiles.is_some();
        let top = self.top();
        let Some(screen) = &mut self.screen else {
            return;
        };
        let size = screen.window.inner_size();
        // Only the bar, unless what is below it is also ours.
        let height = if start {
            size.height
        } else {
            size.height.min(top as u32)
        };
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(height)) else {
            return;
        };
        let Some(font) = FontRasterizer::shared() else {
            return;
        };
        let mut canvas = Canvas::new(w.get(), h.get());
        paint::paint::paint(&self.painted, &mut canvas, font);
        if screen.surface.resize(w, h).is_err() {
            return;
        }
        if let Ok(mut buffer) = screen.surface.buffer_mut() {
            for (to, p) in buffer.iter_mut().zip(canvas.pixels.as_chunks::<4>().0) {
                *to = u32::from_be_bytes([0, p[0], p[1], p[2]]);
            }
            let _ = buffer.present();
        }
    }

    fn open_window(&mut self, events: &ActiveEventLoop) -> anyhow::Result<()> {
        let window = Rc::new(
            events.create_window(
                Window::default_attributes()
                    .with_title("Rusty Browser")
                    .with_inner_size(LogicalSize::new(1240.0, 820.0))
                    .with_min_inner_size(LogicalSize::new(480.0, 320.0))
                    .with_visible(false),
            )?,
        );
        let RawWindowHandle::Win32(raw) = window.window_handle()?.as_raw() else {
            return Err(anyhow!("janela sem identificação"));
        };
        let handle = HWND(raw.hwnd.get() as *mut _);
        let context = Context::new(Rc::clone(&window)).map_err(|e| anyhow!("{e}"))?;
        let surface = Surface::new(&context, Rc::clone(&window)).map_err(|e| anyhow!("{e}"))?;
        self.bar.dark = window.theme() == Some(Theme::Dark);
        frame::attach(handle);
        let send = Rc::clone(&self.send);
        frame::watch(move || send(Event::Look));
        frame::set_dark(handle, self.bar.dark);
        self.screen = Some(Screen {
            window,
            handle,
            surface,
        });
        // The tabs of the last time come back asleep.
        for p in self.store.session() {
            self.add_tab(usize::MAX, &p.url, &p.title);
        }
        let first = self.tabs.len();
        for a in std::mem::take(&mut self.addresses) {
            let at = self.add_tab(usize::MAX, &a, "");
            self.tabs[at].pending = Some(Load::Address(a));
            self.tabs[at].loading = true;
        }
        if self.tabs.len() == first {
            self.add_tab(usize::MAX, "", "");
        }
        self.go_to(first);
        self.pump_all();
        if let Some(s) = &self.screen {
            s.window.set_visible(true);
        }
        self.present();
        Ok(())
    }
}

/// The key codes that shortcuts use.
fn code(key: &Key) -> Option<u32> {
    Some(match key {
        Key::Character(c) => {
            let c = c.chars().next().filter(char::is_ascii_alphanumeric)?;
            c.to_ascii_uppercase().into()
        }
        Key::Named(NamedKey::Tab) => 0x09,
        Key::Named(NamedKey::PageUp) => 0x21,
        Key::Named(NamedKey::PageDown) => 0x22,
        Key::Named(NamedKey::ArrowLeft) => 0x25,
        Key::Named(NamedKey::ArrowRight) => 0x27,
        Key::Named(NamedKey::F4) => 0x73,
        Key::Named(NamedKey::F5) => 0x74,
        Key::Named(NamedKey::F6) => 0x75,
        Key::Named(NamedKey::F11) => 0x7A,
        _ => return None,
    })
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.screen.is_none() {
            if let Err(e) = self.open_window(events) {
                eprintln!("Rusty Browser: {e:#}");
                events.exit();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
        if self.quit {
            return; // The tabs are gone; the engine still says goodbye.
        }
        match event {
            Event::Ready(Ok(engine)) => {
                self.engine = State::On(engine);
                self.pump_all();
            }
            Event::Ready(Err(e)) => {
                self.engine = State::Off;
                let tab = &mut self.tabs[self.active];
                tab.title = format!("Falta o WebView2 da Microsoft ({})", e.code());
                tab.pending = None;
                tab.loading = false;
                self.repaint();
            }
            Event::Created(id, result) => {
                let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
                    return;
                };
                let tab = &mut self.tabs[i];
                tab.creating = false;
                match result {
                    Ok(page) => {
                        if let Some(popup) = tab.popup.take() {
                            popup.open_in(&page);
                        }
                        tab.page = Some(page);
                        if self.shielded {
                            self.pump(i);
                        } else {
                            self.set_shield();
                        }
                        self.arrange();
                        if i == self.active && !self.bar.focused {
                            self.focus_page();
                        }
                    }
                    Err(e) => {
                        tab.title = format!("Não deu para abrir ({})", e.code());
                        tab.loading = false;
                        self.repaint();
                    }
                }
            }
            Event::Page(id, news) => self.news(id, news),
            Event::Key(command) => self.command(command),
            Event::Look => self.look(false),
            Event::Shield => {
                self.shielded = true;
                self.pump_all();
                if std::mem::take(&mut self.reload_after) {
                    self.with_page(Page::reload);
                }
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if self.quit {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                self.save_session();
                self.quit = true;
            }
            WindowEvent::Resized(size) => {
                self.minimized = size.width == 0 || size.height == 0;
                self.arrange();
            }
            WindowEvent::Moved(_) => self.with_page(Page::moved),
            WindowEvent::ScaleFactorChanged { .. } => self.arrange(),
            WindowEvent::RedrawRequested => {
                if !self.full && !self.minimized {
                    self.present();
                }
            }
            WindowEvent::ThemeChanged(theme) => {
                self.bar.dark = theme == Theme::Dark;
                if let Some(s) = &self.screen {
                    frame::set_dark(s.handle, self.bar.dark);
                }
                self.repaint();
            }
            WindowEvent::Focused(true) => {
                if !self.bar.focused {
                    self.focus_page();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.key(&event);
            }
            WindowEvent::CursorMoved { position, .. } => self.point(position),
            WindowEvent::CursorLeft { .. } => {
                self.bar.over = None;
                self.repaint();
            }
            WindowEvent::MouseInput { state, button, .. } => match state {
                ElementState::Pressed => self.press(button),
                ElementState::Released if button == MouseButton::Left => self.release(),
                ElementState::Released => {}
            },
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if self.quit {
            self.tabs.clear();
            events.exit();
            return;
        }
        // Without tabs to look after, it sleeps until something happens.
        if self.look.is_some_and(|t| t <= Instant::now()) {
            self.look(true);
        }
        let next = self.rest().into_iter().chain(self.look).min();
        events.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}
