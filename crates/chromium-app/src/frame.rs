//! What the window needs from Windows itself: a frame without a title bar,
//! so that the tabs take its place, and native menus.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};

use windows::core::{BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    /// Part of the window that moves it: left, right and height, in pixels.
    static GRIP: Cell<(i32, i32, i32)> = const { Cell::new((0, 0, 0)) };
    static FULL: Cell<bool> = const { Cell::new(false) };
    static WATCHER: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Call `f` when another window comes to the front, is moved or minimized.
/// Windows calls through this thread's messages, and only then.
pub fn watch(f: impl Fn() + 'static) {
    WATCHER.set(Some(Box::new(f)));
    let (first, last) = (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND);
    let _ = unsafe {
        SetWinEventHook(
            first,
            last,
            None,
            Some(on_change),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
}

unsafe extern "system" fn on_change(
    _: HWINEVENTHOOK,
    event: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let watched = [
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_SYSTEM_MINIMIZESTART,
        EVENT_SYSTEM_MINIMIZEEND,
    ];
    if watched.contains(&event) {
        WATCHER.with_borrow(|f| {
            if let Some(f) = f {
                f();
            }
        });
    }
}

/// The window in use, a game for instance, hides all of this one.
pub fn is_covered(window: HWND) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() || front == window || !IsWindowVisible(front).as_bool() {
            return false;
        }
        // The desktop also has the size of the screen, but is behind.
        let mut above = GetWindow(window, GW_HWNDPREV);
        while let Ok(w) = above {
            if w == front {
                break;
            }
            above = GetWindow(w, GW_HWNDPREV);
        }
        let style = GetWindowLongPtrW(front, GWL_EXSTYLE) as u32;
        let see_through = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(front, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if above.is_err() || style & see_through != 0 || cloaked != 0 {
            return false;
        }
        let (mut a, mut b) = (RECT::default(), RECT::default());
        GetWindowRect(front, &mut a).is_ok()
            && GetWindowRect(window, &mut b).is_ok()
            && a.left <= b.left
            && a.top <= b.top
            && a.right >= b.right
            && a.bottom >= b.bottom
    }
}

pub fn set_grip(left: i32, right: i32, height: i32) {
    GRIP.set((left, right, height));
}

/// Covering the screen, the window has no edges to resize it.
pub fn set_full_screen(window: HWND, on: bool) {
    FULL.set(on);
    refresh(window);
}

/// Let the tabs use the place of the title bar.
pub fn attach(window: HWND) {
    unsafe {
        let _ = SetWindowSubclass(window, Some(procedure), 1, 0);
    }
    refresh(window);
}

fn refresh(window: HWND) {
    let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(window, None, 0, 0, 0, 0, flags) };
}

pub fn set_dark(window: HWND, dark: bool) {
    let value = BOOL::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&value).cast(),
            size_of::<BOOL>() as u32,
        );
    }
}

/// Take the keyboard back from the page.
pub fn focus(window: HWND) {
    let _ = unsafe { SetFocus(Some(window)) };
}

/// Thickness of the edge that resizes the window.
fn edge(window: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(window);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_NCCALCSIZE if w.0 != 0 && !FULL.get() => {
            // SAFETY: with a true `w`, `l` points to this structure.
            let area = unsafe { &mut (*(l.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0] };
            let top = area.top;
            let result = unsafe { DefSubclassProc(window, message, w, l) };
            // The usual edges, but nothing above. A maximized window goes
            // over the edge of the screen, by the thickness of its own.
            let over = if unsafe { IsZoomed(window) }.as_bool() {
                edge(window)
            } else {
                0
            };
            area.top = top + over;
            result
        }
        WM_NCHITTEST if !FULL.get() => {
            let result = unsafe { DefSubclassProc(window, message, w, l) };
            if result.0 != HTCLIENT as isize {
                return result;
            }
            let mut at = POINT {
                x: i32::from(l.0 as u16 as i16),
                y: i32::from((l.0 >> 16) as u16 as i16),
            };
            let _ = unsafe { ScreenToClient(window, &mut at) };
            let (left, right, height) = GRIP.get();
            let zoomed = unsafe { IsZoomed(window) }.as_bool();
            let place = if !zoomed && at.y < edge(window) / 2 {
                HTTOP
            } else if at.y < height && at.x >= left && at.x < right {
                HTCAPTION
            } else {
                HTCLIENT
            };
            LRESULT(place as isize)
        }
        _ => unsafe { DefSubclassProc(window, message, w, l) },
    }
}

pub enum Item {
    Line,
    Entry {
        id: usize,
        label: String,
        checked: bool,
    },
}

/// Show a menu with its right edge there, and wait for the choice.
pub fn menu(window: HWND, right: i32, top: i32, items: &[Item]) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for item in items {
            let _ = match item {
                Item::Line => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
                Item::Entry { id, label, checked } => {
                    let flags = if *checked { MF_CHECKED } else { MF_STRING };
                    AppendMenuW(menu, flags, *id, &HSTRING::from(label.as_str()))
                }
            };
        }
        let mut at = POINT { x: right, y: top };
        let _ = ClientToScreen(window, &mut at);
        let flags = TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_TOPALIGN | TPM_NONOTIFY;
        let chosen = TrackPopupMenu(menu, flags, at.x, at.y, None, window, None::<*const RECT>);
        let _ = DestroyMenu(menu);
        usize::try_from(chosen.0).ok().filter(|id| *id != 0)
    }
}
