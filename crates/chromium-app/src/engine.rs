//! The Chromium engine (WebView2). The only module that calls it.
//!
//! Nothing here waits: answers arrive as [`Event`]s, on the thread of the
//! window, when the engine has them.
#![allow(unsafe_code)]

use std::path::Path;
use std::rc::Rc;

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{CoInitializeEx, IStream, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};

use crate::keys::{shortcut, Command, Mods};
use crate::shield;

type Result<T> = windows::core::Result<T>;
pub type Send = Rc<dyn Fn(Event)>;

/// What tells a tab from the others.
pub type Id = u64;

pub enum Event {
    Ready(Result<Engine>),
    Created(Id, Result<Page>),
    Page(Id, News),
    Key(Command),
    /// The blocker is on or off, as it was asked.
    Shield,
    /// Other windows moved: ours may be covered, or not any more.
    Look,
}

pub enum News {
    Address(String),
    Title(String),
    /// A page begins to load.
    Started(String),
    /// Whether the page came.
    Finished(bool),
    Ways {
        back: bool,
        forward: bool,
    },
    /// PNG bytes; empty if the page has none.
    Icon(Vec<u8>),
    /// The page wants a new window; it waits until it is given one.
    Popup(Popup),
    FullScreen(bool),
    /// A `rusty:` address was opened from one of our own pages.
    Order(String),
    Download,
    /// To what `Page::ask` asked.
    Answer(Holds),
    Close,
    /// The keyboard is now with the page.
    Focused,
    Crashed {
        everything: bool,
    },
}

/// A new window that a page asked for.
pub struct Popup {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    pub background: bool,
}

impl Popup {
    /// Give it a page that has not opened anything yet.
    pub fn open_in(self, page: &Page) {
        unsafe {
            let _ = self.args.SetNewWindow(&page.view);
            let _ = self.args.SetHandled(true);
            let _ = self.deferral.Complete();
        }
    }

    pub fn refuse(self) {
        unsafe {
            let _ = self.args.SetHandled(true);
            let _ = self.deferral.Complete();
        }
    }
}

/// Memory and processes that Chromium can do without. None of these touch the
/// isolation between sites.
const SAVING: &str = "--process-per-site \
    --disable-features=SpareRendererForSitePerProcess \
    --disable-domain-reliability --no-pings";

fn text(read: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut s = PWSTR::null();
    match read(&mut s) {
        Ok(()) if !s.is_null() => take_pwstr(s),
        _ => String::new(),
    }
}

fn flag(read: impl FnOnce(*mut BOOL) -> Result<()>) -> bool {
    let mut b = BOOL(0);
    read(&mut b).is_ok() && b.as_bool()
}

/// Of the keyboard, now.
fn mods() -> Mods {
    let down = |k: u16| unsafe { GetKeyState(k.into()) } < 0;
    Mods {
        ctrl: down(VK_CONTROL.0),
        shift: down(VK_SHIFT.0),
        alt: down(VK_MENU.0),
    }
}

pub struct Engine {
    environment: ICoreWebView2Environment,
}

impl Engine {
    /// Prepare the engine. It has no process until the first page.
    pub fn start(data: &Path, send: Send) -> Result<()> {
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            // Already done by the window, most likely.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            options.set_additional_browser_arguments(SAVING.to_string());
            options.set_are_browser_extensions_enabled(true);
            options.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
        }
        let data = CoTaskMemPWSTR::from(data.to_string_lossy().as_ref());
        let options: ICoreWebView2EnvironmentOptions = options.into();
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                *data.as_ref().as_pcwstr(),
                &options,
                &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
                    move |error, environment| {
                        let ready = error
                            .and_then(|()| environment.ok_or_else(windows::core::Error::empty));
                        send(Event::Ready(
                            ready.map(|environment| Engine { environment }),
                        ));
                        Ok(())
                    },
                )),
            )
        }
    }

    pub fn new_page(&self, window: HWND, id: Id, send: Send) -> Result<()> {
        unsafe {
            self.environment.CreateCoreWebView2Controller(
                window,
                &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    move |error, controller| {
                        let page = error
                            .and_then(|()| controller.ok_or_else(windows::core::Error::empty))
                            .and_then(|c| Page::new(c, id, &send));
                        send(Event::Created(id, page));
                        Ok(())
                    },
                )),
            )
        }
    }
}

/// An open page. Its processes end when this is dropped.
pub struct Page {
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

impl Page {
    fn new(controller: ICoreWebView2Controller, id: Id, send: &Send) -> Result<Self> {
        let view = unsafe { controller.CoreWebView2()? };
        let page = Self { controller, view };
        page.listen(id, send)?;
        Ok(page)
    }

    fn listen(&self, id: Id, send: &Send) -> Result<()> {
        let mut token = 0;
        let v = &self.view;
        let news = |send: &Send| {
            let send = Rc::clone(send);
            move |n: News| send(Event::Page(id, n))
        };
        unsafe {
            let tell = news(send);
            v.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |v, _| {
                    if let Some(v) = v {
                        tell(News::Address(text(|s| v.Source(s))));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |v, _| {
                    if let Some(v) = v {
                        tell(News::Title(text(|s| v.DocumentTitle(s))));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let to = text(|s| args.Uri(s));
                    if to.starts_with("rusty:") {
                        args.SetCancel(true)?;
                        tell(News::Order(to));
                    } else {
                        tell(News::Started(to));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    tell(News::Finished(
                        args.is_some_and(|a| flag(|b| a.IsSuccess(b))),
                    ));
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |v, _| {
                    if let Some(v) = v {
                        let back = flag(|b| v.CanGoBack(b));
                        let forward = flag(|b| v.CanGoForward(b));
                        tell(News::Ways { back, forward });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    if !flag(|b| args.IsUserInitiated(b)) {
                        // Nobody clicked: a pop-up.
                        return args.SetHandled(true);
                    }
                    let deferral = args.GetDeferral()?;
                    tell(News::Popup(Popup {
                        args,
                        deferral,
                        background: mods().ctrl,
                    }));
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_ContainsFullScreenElementChanged(
                &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |v, _| {
                    if let Some(v) = v {
                        tell(News::FullScreen(flag(|b| v.ContainsFullScreenElement(b))));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_WindowCloseRequested(
                &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                    tell(News::Close);
                    Ok(())
                })),
                &mut token,
            )?;
            let tell = news(send);
            v.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    if let Some(args) = args {
                        args.ProcessFailedKind(&mut kind)?;
                    }
                    let everything =
                        kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
                    if everything || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                    {
                        tell(News::Crashed { everything });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if let Ok(v) = v.cast::<ICoreWebView2_4>() {
                let tell = news(send);
                v.add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(move |_, _| {
                        tell(News::Download);
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            if let Ok(v) = v.cast::<ICoreWebView2_15>() {
                let tell = Rc::new(news(send));
                v.add_FaviconChanged(
                    &FaviconChangedEventHandler::create(Box::new(move |v, _| {
                        let Some(v) = v else { return Ok(()) };
                        let tell = Rc::clone(&tell);
                        v.cast::<ICoreWebView2_15>()?.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |_, stream| {
                                tell(News::Icon(stream.map(|s| read(&s)).unwrap_or_default()));
                                Ok(())
                            })),
                        )
                    })),
                    &mut token,
                )?;
            }
            let tell = news(send);
            self.controller.add_GotFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    tell(News::Focused);
                    Ok(())
                })),
                &mut token,
            )?;
            let send = Rc::clone(send);
            self.controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
                    args.KeyEventKind(&mut kind)?;
                    args.VirtualKey(&mut key)?;
                    let down = kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
                    if let Some(command) = shortcut(key, mods()).filter(|_| down) {
                        args.SetHandled(true)?;
                        send(Event::Key(command));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    fn profile(&self) -> Result<ICoreWebView2Profile> {
        unsafe { self.view.cast::<ICoreWebView2_13>()?.Profile() }
    }

    pub fn place(&self, left: i32, top: i32, width: i32, height: i32) {
        let bounds = RECT {
            left,
            top,
            right: left + width.max(0),
            bottom: top + height.max(0),
        };
        let _ = unsafe { self.controller.SetBounds(bounds) };
    }

    pub fn moved(&self) {
        let _ = unsafe { self.controller.NotifyParentWindowPositionChanged() };
    }

    pub fn open(&self, address: &str) -> bool {
        let to = CoTaskMemPWSTR::from(address);
        unsafe { self.view.Navigate(*to.as_ref().as_pcwstr()) }.is_ok()
    }

    /// Show a page made by the browser itself.
    pub fn open_html(&self, html: &str) {
        let html = CoTaskMemPWSTR::from(html);
        let _ = unsafe { self.view.NavigateToString(*html.as_ref().as_pcwstr()) };
    }

    pub fn back(&self) {
        let _ = unsafe { self.view.GoBack() };
    }

    pub fn forward(&self) {
        let _ = unsafe { self.view.GoForward() };
    }

    pub fn reload(&self) {
        let _ = unsafe { self.view.Reload() };
    }

    pub fn stop(&self) {
        let _ = unsafe { self.view.Stop() };
    }

    pub fn focus(&self) {
        let _ = unsafe {
            self.controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        };
    }

    pub fn downloads(&self) {
        if let Ok(v) = self.view.cast::<ICoreWebView2_9>() {
            let _ = unsafe { v.OpenDefaultDownloadDialog() };
        }
    }

    /// Shown again: it wakes up by itself.
    pub fn show(&self) {
        self.set_memory(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
        let _ = unsafe { self.controller.SetIsVisible(true) };
    }

    /// Out of sight: it stops drawing, and gives back what it can do without.
    pub fn hide(&self) {
        let _ = unsafe { self.controller.SetIsVisible(false) };
        self.set_memory(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
    }

    /// Ask what stopping or closing the page would lose. The debugger
    /// answers, as pages must not see it, nor carry a script just for this.
    pub fn ask(&self, id: Id, send: &Send) {
        let send = Rc::clone(send);
        let method = CoTaskMemPWSTR::from("Runtime.evaluate");
        let question = format!(
            r#"{{"expression":"{QUESTION}","includeCommandLineAPI":true,"returnByValue":true}}"#
        );
        let question = CoTaskMemPWSTR::from(&*question);
        let _ = unsafe {
            self.view.CallDevToolsProtocolMethod(
                *method.as_ref().as_pcwstr(),
                *question.as_ref().as_pcwstr(),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, answer| {
                    send(Event::Page(id, News::Answer(Holds::read(&answer))));
                    Ok(())
                })),
            )
        };
    }

    fn set_memory(&self, level: COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL) {
        if let Ok(v) = self.view.cast::<ICoreWebView2_19>() {
            let _ = unsafe { v.SetMemoryUsageTargetLevel(level) };
        }
    }

    /// Stop its scripts and timers. Only for hidden pages.
    pub fn suspend(&self) {
        if let Ok(v) = self.view.cast::<ICoreWebView2_3>() {
            let done = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
            let _ = unsafe { v.TrySuspend(&done) };
        }
    }

    pub fn is_audible(&self) -> bool {
        let v = self.view.cast::<ICoreWebView2_8>();
        v.is_ok_and(|v| unsafe { flag(|b| v.IsDocumentPlayingAudio(b)) })
    }

    /// Turn the blocker of adverts on or off for all pages; then
    /// [`Event::Shield`] is sent.
    pub fn set_shield(&self, on: Option<&Path>, send: Send) {
        let asked = self.ask_shield(on, Rc::clone(&send));
        if asked.is_err() {
            send(Event::Shield);
        }
    }

    fn ask_shield(&self, on: Option<&Path>, send: Send) -> Result<()> {
        let profile: ICoreWebView2Profile7 = self.profile()?.cast()?;
        if let Some(dir) = on {
            let dir = CoTaskMemPWSTR::from(dir.to_string_lossy().as_ref());
            let added = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
                move |_, extension| match extension {
                    Some(e) => enable(&e, true, Rc::clone(&send)),
                    None => {
                        send(Event::Shield);
                        Ok(())
                    }
                },
            ));
            return unsafe { profile.AddBrowserExtension(*dir.as_ref().as_pcwstr(), &added) };
        }
        let listed =
            ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, list| {
                let mut count = 0;
                if let Some(list) = &list {
                    unsafe { list.Count(&mut count)? };
                    for i in 0..count {
                        let e = unsafe { list.GetValueAtIndex(i)? };
                        if text(|s| unsafe { e.Name(s) }) == shield::NAME {
                            return enable(&e, false, Rc::clone(&send));
                        }
                    }
                }
                send(Event::Shield);
                Ok(())
            }));
        unsafe { profile.GetBrowserExtensions(&listed) }
    }
}

fn enable(e: &ICoreWebView2BrowserExtension, on: bool, send: Send) -> Result<()> {
    let done = BrowserExtensionEnableCompletedHandler::create(Box::new(move |_| {
        send(Event::Shield);
        Ok(())
    }));
    unsafe { e.Enable(on, &done) }
}

/// First letter: whether the user typed something in the page. Second:
/// whether it asks before it is closed or has a file to send, as those that
/// send files do, or notifies. Most pages watch for their end just to count
/// visits; what they do then tells them apart.
const QUESTION: &str = "'' + ([...document.querySelectorAll('input,textarea')].some(e => \
    e.type !== 'hidden' && e.type !== 'search' && 'defaultValue' in e \
    && e.value !== e.defaultValue && e.offsetParent) ? 'T' : '-') \
    + ([window.onbeforeunload, ...(getEventListeners(window).beforeunload || [])\
    .map(l => l.listener)].some(f => /returnValue|preventDefault/.test(f)) \
    || [...document.querySelectorAll('input[type=file]')].some(e => e.files.length) \
    || Notification.permission === 'granted' ? 'B' : '-')";

/// What a page has that rest would lose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holds {
    pub typed: bool,
    pub busy: bool,
}

impl Holds {
    /// Without an answer that makes sense, it is safer to say yes.
    fn read(answer: &str) -> Self {
        let has = |s: &str| answer.contains(&format!(r#""value":"{s}""#));
        Self {
            typed: !has("--") && !has("-B"),
            busy: !has("--") && !has("T-"),
        }
    }
}

/// All of a stream, if it has a reasonable size.
fn read(stream: &IStream) -> Vec<u8> {
    const MOST: usize = 1 << 20;
    let mut out = Vec::new();
    let mut part = [0u8; 4096];
    while out.len() < MOST {
        let mut got = 0;
        let size = part.len() as u32;
        let end = unsafe { stream.Read(part.as_mut_ptr().cast(), size, Some(&mut got)) };
        if end.is_err() || got == 0 {
            break;
        }
        out.extend_from_slice(&part[..got as usize]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::Holds;

    #[test]
    fn answers() {
        let read = |v| {
            let a = format!(r#"{{"result":{{"type":"string","value":"{v}"}}}}"#);
            let h = Holds::read(&a);
            (h.typed, h.busy)
        };
        assert_eq!(read("--"), (false, false));
        assert_eq!(read("T-"), (true, false));
        assert_eq!(read("-B"), (false, true));
        assert_eq!(read("TB"), (true, true));
        assert_eq!(read("?"), (true, true));
    }
}
