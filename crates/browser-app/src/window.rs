//! The window. Sleeps until an event arrives (`ControlFlow::Wait`) and asks
//! for a redraw only if that event left something dirty: an idle page costs
//! no CPU.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::anyhow;
use lite_common::ResourceKey;
use lite_engine::css_style::style::CursorType;
use lite_engine::RenderedPage;
use paint::paint::FontRasterizer;
use session::{Input, KeyPress, Mods, Mouse, Output, Session};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Window, WindowId};

use crate::bar::{self, AddressBar, Hit, TabLabel};
use crate::loader::{self, normalize_address, AppEvent, Images};
use crate::stats::Telemetry;
use crate::view::View;

const LINE: i32 = 48;
const BLANK: &str = "about:blank";

struct Screen {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
}

struct Tab {
    id: u64,
    session: Session,
    view: View,
    url: String,
    loading: bool,
    back: bool,
    forward: bool,
    /// The next frame is of another document than the last.
    fresh: bool,
}

impl Tab {
    /// Tell the page where it is if that is not `before`.
    fn tell_scroll(&self, before: i32) {
        let now = self.view.scroll();
        if now != before {
            self.session.send(Input::Scrolled(now as f32));
        }
    }

    fn scroll_by(&mut self, dy: i32) {
        let before = self.view.scroll();
        self.view.scroll_by(dy);
        self.tell_scroll(before);
    }

    fn scroll_to(&mut self, y: i32) {
        let before = self.view.scroll();
        self.view.scroll_to(y);
        self.tell_scroll(before);
    }
}

/// The last press of a mouse button.
struct Press {
    at: (f64, f64),
    time: Instant,
    button: u8,
    clicks: u8,
    /// Where a selection of text begins, in the page.
    select_from: Option<(f64, f64)>,
}

struct App {
    screen: Option<Screen>,
    /// Set if the window could not be created or drawn.
    error: Option<anyhow::Error>,
    rasterizer: &'static FontRasterizer,
    images: Images,
    proxy: EventLoopProxy<AppEvent>,
    /// Never empty once the window is open.
    tabs: Vec<Tab>,
    active: usize,
    last_id: u64,
    size: (u32, u32),
    bar: AddressBar,
    /// The bar holds a text to look for in the page.
    finding: bool,
    start: String,
    cursor: (f64, f64),
    icon: CursorIcon,
    press: Option<Press>,
    held: bool,
    modifiers: ModifiersState,
    clipboard: Option<arboard::Clipboard>,
    console: bool,
    telemetry: Telemetry,
}

pub fn run(address: String, size: (u32, u32), stats: bool, console: bool) -> anyhow::Result<()> {
    let rasterizer = FontRasterizer::shared().ok_or_else(|| anyhow!("nenhuma fonte encontrada"))?;
    paint::image::set_deferred(true);
    let profile = loader::profile();
    if let Some(dir) = &profile {
        net::cookies::load(&dir.join("cookies.tsv"));
        session::load_storage(&dir.join("storage.tsv"));
    }
    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let to_window = proxy.clone();
    let images = Images::start(move |event| {
        // Fails only when the window is already closed.
        let _ = to_window.send_event(event);
    })?;
    let mut app = App {
        screen: None,
        error: None,
        rasterizer,
        images,
        proxy,
        tabs: Vec::new(),
        active: 0,
        last_id: 0,
        size,
        bar: AddressBar::default(),
        finding: false,
        start: address,
        cursor: (0.0, 0.0),
        icon: CursorIcon::Default,
        press: None,
        held: false,
        modifiers: ModifiersState::empty(),
        clipboard: None,
        console,
        telemetry: Telemetry::new(stats),
    };
    event_loop.run_app(&mut app)?;
    if let Some(tab) = app.tabs.get(app.active) {
        app.telemetry.print(tab.view.damage_stats(), rasterizer);
    }
    app.tabs.clear();
    if let Some(dir) = &profile {
        std::fs::create_dir_all(dir)?;
        net::cookies::save(&dir.join("cookies.tsv"))?;
        session::save_storage(&dir.join("storage.tsv"))?;
    }
    app.error.map_or(Ok(()), Err)
}

/// Size of the part of the window where the page is.
fn viewport((w, h): (u32, u32)) -> (u32, u32) {
    (w, h.saturating_sub(bar::HEIGHT.unsigned_abs()).max(1))
}

fn key_press(event: &KeyEvent, mods: Mods) -> KeyPress {
    let key = match &event.logical_key {
        Key::Character(c) => c.to_string(),
        Key::Named(NamedKey::Space) => " ".into(),
        // Named after those of web pages.
        Key::Named(named) => format!("{named:?}"),
        Key::Dead(_) => "Dead".into(),
        Key::Unidentified(_) => "Unidentified".into(),
    };
    KeyPress {
        key,
        code: match event.physical_key {
            PhysicalKey::Code(code) => format!("{code:?}"),
            PhysicalKey::Unidentified(_) => String::new(),
        },
        text: event.text.as_ref().map(|t| t.to_string()),
        mods,
        down: event.state == ElementState::Pressed,
        repeat: event.repeat,
    }
}

fn icon_of(cursor: CursorType) -> CursorIcon {
    match cursor {
        CursorType::Auto | CursorType::Default => CursorIcon::Default,
        CursorType::Pointer => CursorIcon::Pointer,
        CursorType::Text => CursorIcon::Text,
        CursorType::Wait => CursorIcon::Wait,
        CursorType::Crosshair => CursorIcon::Crosshair,
        CursorType::NotAllowed => CursorIcon::NotAllowed,
        CursorType::Help => CursorIcon::Help,
        CursorType::Move => CursorIcon::Move,
        CursorType::Grab => CursorIcon::Grab,
    }
}

impl App {
    fn open_window(&self, event_loop: &ActiveEventLoop) -> anyhow::Result<Screen> {
        let attributes = Window::default_attributes()
            .with_title("Rust Lite Browser")
            .with_inner_size(LogicalSize::new(self.size.0, self.size.1));
        let window = Rc::new(event_loop.create_window(attributes)?);
        let context = Context::new(Rc::clone(&window)).map_err(|e| anyhow!("{e}"))?;
        let surface = Surface::new(&context, Rc::clone(&window)).map_err(|e| anyhow!("{e}"))?;
        Ok(Screen { window, surface })
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: anyhow::Error) {
        self.error = Some(error);
        event_loop.exit();
    }

    fn mods(&self) -> Mods {
        Mods {
            ctrl: self.modifiers.control_key(),
            shift: self.modifiers.shift_key(),
            alt: self.modifiers.alt_key(),
        }
    }

    fn send(&self, input: Input) {
        if let Some(tab) = self.tabs.get(self.active) {
            tab.session.send(input);
        }
    }

    fn view(&mut self) -> Option<&mut View> {
        self.tabs.get_mut(self.active).map(|t| &mut t.view)
    }

    // Tabs.

    fn open_tab(&mut self, url: String, in_front: bool) -> anyhow::Result<()> {
        self.last_id += 1;
        let (id, proxy) = (self.last_id, self.proxy.clone());
        let session = Session::start(viewport(self.size), move |output| {
            let _ = proxy.send_event(AppEvent::Tab(id, output));
        })?;
        let blank = url == BLANK;
        session.send(Input::Navigate(url.clone()));
        let tab = Tab {
            id,
            session,
            view: View::new(self.size.0, self.size.1, bar::HEIGHT),
            url,
            loading: !blank,
            back: false,
            forward: false,
            fresh: true,
        };
        if !in_front && !self.tabs.is_empty() {
            tab.session.send(Input::Visible(false));
            self.tabs.push(tab);
            self.refresh_bar();
            return Ok(());
        }
        let at = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(at, tab);
        self.show_tab(at, at != 0);
        if blank {
            self.bar.focus();
            self.refresh_bar();
        }
        Ok(())
    }

    /// Bring a tab to the front. `others`: there is another one there now.
    fn show_tab(&mut self, i: usize, others: bool) {
        if others && i != self.active {
            self.send(Input::Visible(false));
        }
        self.active = i;
        self.press = None;
        self.finding = false;
        let Some(tab) = self.tabs.get_mut(i) else {
            return;
        };
        tab.session.send(Input::Visible(true));
        tab.view.mark_full();
        self.bar.show(&tab.url);
        self.refresh_bar();
        self.refresh_title();
    }

    fn close_tab(&mut self, event_loop: &ActiveEventLoop, i: usize) {
        if self.tabs.len() <= 1 {
            return event_loop.exit();
        }
        self.tabs.remove(i);
        if i == self.active {
            self.show_tab(i.min(self.tabs.len() - 1), false);
        } else {
            self.active -= usize::from(i < self.active);
            self.refresh_bar();
        }
    }

    fn refresh_title(&mut self) {
        let (Some(screen), Some(tab)) = (&self.screen, self.tabs.get(self.active)) else {
            return;
        };
        let title = tab.view.title().unwrap_or(&tab.url);
        let title = format!("{title} - Rust Lite Browser");
        if screen.window.title() != title {
            screen.window.set_title(&title);
        }
    }

    fn refresh_bar(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        (self.bar.loading, self.bar.back, self.bar.forward) = (tab.loading, tab.back, tab.forward);
        let labels: Vec<TabLabel> = self
            .tabs
            .iter()
            .map(|t| TabLabel {
                title: match t.view.title().filter(|t| !t.is_empty()) {
                    Some(title) => title.to_string(),
                    None if t.url == BLANK => "Nova aba".into(),
                    None => t.url.clone(),
                },
                loading: t.loading,
            })
            .collect();
        let commands = self.bar.commands(self.size.0, &labels, self.active);
        self.tabs[self.active].view.set_bar(commands);
    }

    // What the pages say.

    fn tab_says(&mut self, id: u64, output: Output) -> anyhow::Result<()> {
        // It may have been closed in the meantime.
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return Ok(());
        };
        let active = i == self.active;
        let only = self.tabs.len() == 1;
        let tab = &mut self.tabs[i];
        match output {
            Output::Frame(page) => {
                self.new_frame(i, *page);
            }
            Output::NewPage => {
                tab.fresh = true;
                if only {
                    paint::image::clear_cache();
                }
            }
            Output::Url(url) => {
                tab.url = url;
                if active && !self.bar.focused {
                    self.bar.show(&self.tabs[i].url);
                }
                self.refresh_bar();
            }
            Output::Loading(on) => {
                tab.loading = on;
                self.refresh_bar();
            }
            Output::History { back, forward } => {
                (tab.back, tab.forward) = (back, forward);
                self.refresh_bar();
            }
            Output::ScrollTo(y) => {
                tab.view.scroll_to(y.round() as i32);
                tab.tell_scroll(y.round() as i32);
            }
            Output::OpenTab(url) => {
                let press = self.press.as_ref();
                let aside = press.is_some_and(|p| p.button == 1) || self.modifiers.control_key();
                self.open_tab(url, !aside)?;
            }
            Output::Copy(text) => self.copy(text),
            Output::PasteWanted => {
                if let Some(text) = self.clipboard_text() {
                    self.tabs[i].session.send(Input::Paste(text));
                }
            }
            Output::Unhandled(key) if active => self.unhandled(&key),
            Output::Unhandled(_) => {}
            Output::Download { name, body } => {
                self.bar.notice = match loader::save_new(&loader::downloads(), &name, &body) {
                    Ok(path) => format!("Salvo em {}", path.display()),
                    Err(e) => format!("Não foi possível salvar {name}: {e}"),
                };
                self.refresh_bar();
            }
            Output::ImagesWanted => {
                self.images.request();
            }
            Output::Ran => {}
            Output::Console(line) => {
                if self.console {
                    eprintln!("[console] {line}");
                }
            }
        }
        Ok(())
    }

    fn new_frame(&mut self, i: usize, page: RenderedPage) {
        let tab = &mut self.tabs[i];
        let before = tab.view.scroll();
        let same = !std::mem::take(&mut tab.fresh);
        let new_title = tab.view.title() != page.title.as_deref();
        tab.view.set_page(page, same);
        if same {
            tab.tell_scroll(before);
        }
        if new_title {
            self.refresh_bar();
        }
        if i == self.active {
            self.refresh_title();
            self.update_icon();
        }
        self.images.request();
    }

    /// Repaint the area of the image, or have the pages laid out again if its
    /// size was not known. Reloads after an eviction never change the layout.
    fn image_ready(&mut self, key: ResourceKey) {
        let relayout = paint::image::take_size_wanted(key);
        for tab in &mut self.tabs {
            tab.view.image_loaded(key);
            tab.session.send(Input::ImageReady { relayout });
        }
    }

    // Clipboard.

    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    fn copy(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        if let Some(c) = self.clipboard() {
            // Another program may be holding it.
            let _ = c.set_text(text);
        }
    }

    fn clipboard_text(&mut self) -> Option<String> {
        self.clipboard()?.get_text().ok()
    }

    // Window.

    fn resized(&mut self, width: u32, height: u32) -> anyhow::Result<()> {
        // Minimized: keep the last layout.
        let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) else {
            return Ok(());
        };
        if let Some(screen) = &mut self.screen {
            screen.surface.resize(w, h).map_err(|e| anyhow!("{e}"))?;
        }
        self.size = (width, height);
        let (w, h) = viewport(self.size);
        for tab in &mut self.tabs {
            tab.view.resize(width, height);
            tab.session.send(Input::Resize(w, h));
        }
        self.refresh_bar();
        Ok(())
    }

    fn redraw(&mut self) -> anyhow::Result<()> {
        let (Some(screen), Some(tab)) = (&mut self.screen, self.tabs.get_mut(self.active)) else {
            return Ok(());
        };
        let started = Instant::now();
        let mut buffer = screen.surface.buffer_mut().map_err(|e| anyhow!("{e}"))?;
        if buffer.len() != self.size.0 as usize * self.size.1 as usize {
            return Ok(()); // A resize event is on its way.
        }
        let is_previous = buffer.age() == 1;
        let presented = tab.view.render(&mut buffer, is_previous, self.rasterizer);
        let Some(presented) = presented else {
            // The system asked for the window content again (e.g. uncovered).
            return buffer.present().map_err(|e| anyhow!("{e}"));
        };
        let rects: Vec<softbuffer::Rect> = presented
            .rects
            .iter()
            .filter_map(|r| {
                Some(softbuffer::Rect {
                    x: r.x as u32,
                    y: r.y as u32,
                    width: NonZeroU32::new(r.width as u32)?,
                    height: NonZeroU32::new(r.height as u32)?,
                })
            })
            .collect();
        buffer
            .present_with_damage(&rects)
            .map_err(|e| anyhow!("{e}"))?;
        self.telemetry
            .frame(started.elapsed(), tab.view.damage_stats(), self.rasterizer);
        self.images.request();
        Ok(())
    }

    // Keyboard.

    /// Keys of the browser itself. `false`: not one of them.
    fn shortcut(&mut self, event_loop: &ActiveEventLoop, key: &Key) -> anyhow::Result<bool> {
        let m = self.modifiers;
        let (ctrl, shift) = (m.control_key() && !m.alt_key(), m.shift_key());
        let count = self.tabs.len();
        match key {
            Key::Character(c) if ctrl => match &*c.to_lowercase() {
                "l" => {
                    self.finding = false;
                    let url = self.tabs[self.active].url.clone();
                    self.bar.show(&url);
                    self.bar.focus();
                }
                "f" => {
                    self.finding = true;
                    self.bar.label = "Buscar:";
                    self.bar.show("");
                    self.bar.focus();
                }
                "r" => self.send(Input::Reload),
                "t" => self.open_tab(BLANK.into(), true)?,
                "w" => self.close_tab(event_loop, self.active),
                d if matches!(d.as_bytes(), [b'1'..=b'9']) => {
                    let i = usize::from(d.as_bytes()[0] - b'1');
                    // As elsewhere, 9 is the last one.
                    let i = if i == 8 { count - 1 } else { i };
                    if i < count {
                        self.show_tab(i, true);
                    }
                }
                _ => return Ok(false),
            },
            Key::Named(NamedKey::Tab) if ctrl => {
                let step = if shift { count - 1 } else { 1 };
                self.show_tab((self.active + step) % count, true);
            }
            Key::Named(NamedKey::F5) => self.send(Input::Reload),
            Key::Named(NamedKey::ArrowLeft) if m.alt_key() => self.send(Input::Go(-1)),
            Key::Named(NamedKey::ArrowRight) if m.alt_key() => self.send(Input::Go(1)),
            _ => return Ok(false),
        }
        self.refresh_bar();
        Ok(true)
    }

    fn key_in_bar(&mut self, event: &KeyEvent) {
        let ctrl = self.modifiers.control_key() && !self.modifiers.alt_key();
        match &event.logical_key {
            Key::Named(NamedKey::Enter) if self.finding => {
                let (text, back) = (self.bar.text.clone(), self.modifiers.shift_key());
                self.find(&text, back);
            }
            Key::Named(NamedKey::Enter) => {
                let url = normalize_address(&self.bar.text);
                if !url.is_empty() {
                    self.bar.show(&url);
                    self.send(Input::Navigate(url));
                }
            }
            Key::Named(NamedKey::Escape) => self.leave_bar(),
            Key::Named(NamedKey::Backspace) => self.bar.erase(false),
            Key::Named(NamedKey::Delete) => self.bar.erase(true),
            Key::Named(NamedKey::ArrowLeft) => self.bar.step(false),
            Key::Named(NamedKey::ArrowRight) => self.bar.step(true),
            Key::Named(NamedKey::Home) => self.bar.put_caret(0),
            Key::Named(NamedKey::End) => self.bar.put_caret(usize::MAX),
            Key::Character(c) if ctrl => match &*c.to_lowercase() {
                "a" => self.bar.select_all(),
                "c" => self.copy(self.bar.text.clone()),
                "x" => {
                    self.copy(self.bar.text.clone());
                    self.bar.select_all();
                    self.bar.erase(false);
                }
                "v" => {
                    if let Some(text) = self.clipboard_text() {
                        self.bar.type_text(&text);
                    }
                }
                _ => {}
            },
            _ => match &event.text {
                Some(text) if !ctrl => self.bar.type_text(text),
                _ => return,
            },
        }
        self.refresh_bar();
    }

    fn leave_bar(&mut self) {
        self.finding = false;
        self.bar.label = "";
        if let Some(tab) = self.tabs.get(self.active) {
            self.bar.show(&tab.url);
        }
        self.refresh_bar();
    }

    fn find(&mut self, text: &str, back: bool) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let before = tab.view.scroll();
        let found = tab.view.find(text, back);
        tab.tell_scroll(before);
        self.bar.notice = match found {
            Some((n, all)) => format!("{n} de {all}"),
            None => "Não encontrado".into(),
        };
    }

    /// A key that the page has no use for: move the page, or its text.
    fn unhandled(&mut self, key: &KeyPress) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let page = (self.size.1 as i32 - bar::HEIGHT - LINE).max(LINE);
        match (&*key.key, key.mods.ctrl && !key.mods.alt) {
            ("a" | "A", true) => tab.view.select_all(),
            ("c" | "C", true) => {
                let text = tab.view.selected_text();
                self.copy(text);
            }
            ("ArrowDown", _) => tab.scroll_by(LINE),
            ("ArrowUp", _) => tab.scroll_by(-LINE),
            (" ", _) if key.mods.shift => tab.scroll_by(-page),
            ("PageDown" | " ", _) => tab.scroll_by(page),
            ("PageUp", _) => tab.scroll_by(-page),
            ("Home", _) => tab.scroll_to(0),
            ("End", _) => tab.scroll_to(i32::MAX),
            ("Escape", _) => tab.view.select(None),
            _ => {}
        }
    }

    // Mouse.

    fn mouse(&mut self, what: Mouse, button: u8, clicks: u8) {
        let (x, y) = self.cursor;
        let mods = self.mods();
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        tab.session.send(Input::Mouse {
            what,
            uid: tab.view.hit(x, y).map(|h| h.0),
            x: x as f32,
            y: (y - f64::from(bar::HEIGHT)) as f32,
            button,
            clicks,
            mods,
        });
    }

    fn mouse_down(&mut self, event_loop: &ActiveEventLoop, button: u8) -> anyhow::Result<()> {
        let (x, y) = self.cursor;
        self.bar.notice.clear();
        if let Some(hit) = self.bar.hit(x, y, self.size.0, self.tabs.len()) {
            self.press = None;
            return self.bar_click(event_loop, hit, button);
        }
        if self.bar.focused {
            self.leave_bar();
        }
        let again = self.press.as_ref().filter(|p| {
            let near = (p.at.0 - x).abs() < 4.0 && (p.at.1 - y).abs() < 4.0;
            near && p.button == button && p.time.elapsed() < Duration::from_millis(500)
        });
        let clicks = again.map_or(1, |p| p.clicks % 3 + 1);
        let mut select_from = None;
        if button == 0 {
            if let Some(view) = self.view() {
                view.select(None);
                // Fields select their own text.
                let field = view.hit(x, y).is_some_and(|h| h.1 == CursorType::Text);
                select_from = (!field).then(|| (x, y + f64::from(view.scroll())));
                if clicks > 1 && !field {
                    view.select_word((x, y), clicks > 2);
                }
            }
        }
        self.held = true;
        self.press = Some(Press {
            at: (x, y),
            time: Instant::now(),
            button,
            clicks,
            select_from,
        });
        self.mouse(Mouse::Down, button, clicks);
        Ok(())
    }

    fn bar_click(
        &mut self,
        event_loop: &ActiveEventLoop,
        hit: Hit,
        button: u8,
    ) -> anyhow::Result<()> {
        match hit {
            Hit::Tab(i) if button == 1 => self.close_tab(event_loop, i),
            _ if button != 0 => {}
            Hit::Tab(i) => self.show_tab(i, true),
            Hit::CloseTab(i) => self.close_tab(event_loop, i),
            Hit::NewTab => self.open_tab(BLANK.into(), true)?,
            Hit::Back => self.send(Input::Go(-1)),
            Hit::Forward => self.send(Input::Go(1)),
            Hit::Reload => self.send(Input::Reload),
            Hit::Address(at) => {
                if self.bar.focused {
                    self.bar.put_caret(at);
                } else {
                    self.bar.focus();
                }
            }
        }
        self.refresh_bar();
        Ok(())
    }

    fn mouse_moved(&mut self) {
        self.update_icon();
        let to = self.cursor;
        if let (true, Some(p)) = (self.held, &self.press) {
            let far = (to.0 - p.at.0).abs() + (to.1 - p.at.1).abs() > 4.0;
            if let (true, Some(from)) = (far && p.clicks == 1, p.select_from) {
                if let Some(view) = self.view() {
                    let up = f64::from(view.scroll());
                    view.select_between((from.0, from.1 - up), to);
                }
            }
        }
        self.mouse(Mouse::Move, 0, 0);
    }

    fn wheel(&mut self, dx: f32, dy: f32) {
        let (x, y) = self.cursor;
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if let Some(uid) = tab.view.scroller_at(x, y, dx, dy) {
            tab.session.send(Input::Wheel { uid, dx, dy });
        } else {
            tab.scroll_by(dy as i32);
        }
        // Something else may be under the pointer now.
        self.update_icon();
        self.mouse(Mouse::Move, 0, 0);
    }

    fn update_icon(&mut self) {
        let (x, y) = self.cursor;
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let icon = match self.bar.hit(x, y, self.size.0, self.tabs.len()) {
            Some(Hit::Address(_)) => CursorIcon::Text,
            Some(_) => CursorIcon::Default,
            None => icon_of(tab.view.hit(x, y).map_or(CursorType::Default, |h| h.1)),
        };
        if icon != self.icon {
            self.icon = icon;
            if let Some(screen) = &self.screen {
                screen.window.set_cursor(icon);
            }
        }
    }

    /// Nothing dirty: no redraw is requested and the loop goes back to sleep.
    fn redraw_if_dirty(&self) {
        let dirty = self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.view.is_dirty());
        if let (true, Some(screen)) = (dirty, &self.screen) {
            screen.window.request_redraw();
        }
    }

    fn handle(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) -> anyhow::Result<()> {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => return self.redraw(),
            WindowEvent::Resized(size) => self.resized(size.width, size.height)?,
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if down && self.shortcut(event_loop, &event.logical_key)? {
                    // Done.
                } else if !self.bar.focused {
                    self.send(Input::Key(key_press(&event, self.mods())));
                } else if down {
                    self.key_in_bar(&event);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x, position.y);
                self.mouse_moved();
            }
            WindowEvent::CursorLeft { .. } if !self.held => {
                self.cursor = (-1.0, -1.0);
                self.mouse_moved();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * LINE as f32, y * LINE as f32),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32, p.y as f32),
                };
                if self.modifiers.shift_key() {
                    self.wheel(-dy, -dx);
                } else {
                    self.wheel(-dx, -dy);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                let button = match button {
                    MouseButton::Left => 0,
                    MouseButton::Middle => 1,
                    MouseButton::Right => 2,
                    MouseButton::Back if down => {
                        return {
                            self.send(Input::Go(-1));
                            Ok(())
                        }
                    }
                    MouseButton::Forward if down => {
                        return {
                            self.send(Input::Go(1));
                            Ok(())
                        }
                    }
                    _ => return Ok(()),
                };
                if down {
                    self.mouse_down(event_loop, button)?;
                } else if std::mem::take(&mut self.held) {
                    let clicks = self.press.as_ref().map_or(1, |p| p.clicks);
                    self.mouse(Mouse::Up, button, clicks);
                }
            }
            _ => {}
        }
        self.redraw_if_dirty();
        Ok(())
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.screen.is_some() {
            return;
        }
        let opened = self.open_window(event_loop).and_then(|screen| {
            let size = screen.window.inner_size();
            self.screen = Some(screen);
            self.resized(size.width, size.height)?;
            let start = std::mem::take(&mut self.start);
            self.open_tab(start, true)
        });
        match opened {
            Ok(()) => self.redraw_if_dirty(),
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::Tab(id, output) => {
                if let Err(e) = self.tab_says(id, output) {
                    return self.fail(event_loop, e);
                }
            }
            AppEvent::Image(key) => self.image_ready(key),
        }
        self.redraw_if_dirty();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Err(e) = self.handle(event_loop, event) {
            self.fail(event_loop, e);
        }
    }
}
