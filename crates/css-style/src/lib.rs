//! CSS parser and style resolution, ported from Falco.

pub mod css;
pub mod style;

thread_local! {
    static VIEWPORT: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((1200.0, 800.0)) };
}

/// Viewport of the page being styled on this thread, for `vw` and `vh`.
pub fn set_viewport(width: f32, height: f32) {
    VIEWPORT.with(|v| v.set((width, height)));
}

/// See [`set_viewport`].
pub fn viewport() -> (f32, f32) {
    VIEWPORT.with(std::cell::Cell::get)
}

thread_local! {
    static ROOT_FONT_SIZE: std::cell::Cell<f32> = const { std::cell::Cell::new(16.0) };
}

/// Font size of `<html>` in the page being styled on this thread, for `rem`.
pub fn root_font_size() -> f32 {
    ROOT_FONT_SIZE.with(std::cell::Cell::get)
}

thread_local! {
    static QUIRKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The page being styled on this thread has no doctype.
pub(crate) fn quirks() -> bool {
    QUIRKS.with(std::cell::Cell::get)
}

pub(crate) fn set_quirks(on: bool) {
    QUIRKS.with(|q| q.set(on));
}

pub(crate) fn set_root_font_size(size: f32) {
    ROOT_FONT_SIZE.with(|s| s.set(size));
}
