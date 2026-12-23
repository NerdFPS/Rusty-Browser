//! Mouse and keyboard: events for the page, and what the browser does by
//! itself if the page has nothing against it.

use core_dom::document::{Document, Id, ROOT};
use core_dom::dom::{FOCUS, FOCUS_WITHIN, HOVER};
use lite_engine::{Caret, Page};

use crate::engine::Js;
use crate::forms::{self, kind};
use crate::host::{host, Action, Host, Navigation, Task};
use crate::overlay::{self, What, OVER};
use crate::{KeyPress, Mods, Mouse, Output};

/// Text as a JSON string.
pub(crate) fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

const BUBBLES: &str = "{\"bubbles\":true}";

fn mods_json(m: Mods) -> String {
    let Mods { ctrl, shift, alt } = m;
    format!("\"ctrlKey\":{ctrl},\"shiftKey\":{shift},\"altKey\":{alt}")
}

fn is_disabled(d: &Document, id: Id) -> bool {
    matches!(d.tag(id), "input" | "button" | "select" | "textarea")
        && d.attr(id, "disabled").is_some()
}

/// Whether the user can type in it.
fn is_field(d: &Document, id: Id) -> bool {
    match d.tag(id) {
        "textarea" => true,
        "input" => !matches!(
            &*kind(d, id),
            "checkbox"
                | "radio"
                | "range"
                | "color"
                | "file"
                | "submit"
                | "button"
                | "reset"
                | "image"
                | "hidden"
        ),
        _ => false,
    }
}

fn is_focusable(d: &Document, id: Id) -> bool {
    if is_disabled(d, id) {
        return false;
    }
    match d.tag(id) {
        "input" => kind(d, id) != "hidden",
        "select" | "textarea" | "button" | "summary" => true,
        "a" | "area" if d.attr(id, "href").is_some() => true,
        "" => false,
        _ => d.attr(id, "tabindex").is_some() || d.attr(id, "contenteditable").is_some(),
    }
}

/// Move the focus, or take it from everything.
pub(crate) fn focus(js: &mut Js, to: Option<Id>) {
    let changed = host(|h| {
        let old = h.focus;
        let d = &h.page.document;
        if to == old || to.is_some_and(|n| !is_focusable(d, n) || !d.is_connected(n)) {
            return None;
        }
        let old = old.filter(|o| h.page.document.exists(*o));
        let edited = old.is_some_and(|o| {
            is_field(&h.page.document, o) && h.page.document.value(o) != h.focus_value
        });
        for (n, on) in [(old, false), (to, true)] {
            let Some(n) = n else {
                continue;
            };
            let around: Vec<Id> = h.page.document.path(n).collect();
            for a in around {
                h.doc().set_state(a, FOCUS_WITHIN, on);
            }
            h.doc().set_state(n, FOCUS, on);
        }
        h.focus = to;
        h.page.caret = None;
        h.dirty = true;
        if let Some(n) = to {
            h.focus_value = h.page.document.value(n);
            if is_field(&h.page.document, n) {
                h.page.caret = Some(Caret {
                    uid: n,
                    at: 0,
                    anchor: 0,
                });
                put_caret(h, usize::MAX, usize::MAX);
            }
        }
        Some((old, edited))
    });
    let Some((old, edited)) = changed else {
        return;
    };
    let other = |n: Option<Id>, more: &str| {
        let n = n.map_or(String::from("null"), |n| n.to_string());
        format!("{{\"relatedTarget\":{n}{more}}}")
    };
    if let Some(o) = old {
        if edited {
            js.fire(Some(o), "change", "event", BUBBLES);
        }
        js.fire(Some(o), "blur", "focus", &other(to, ""));
        js.fire(
            Some(o),
            "focusout",
            "focus",
            &other(to, ",\"bubbles\":true"),
        );
    }
    if to.is_some() && host(|h| h.focus == to) {
        js.fire(to, "focus", "focus", &other(old, ""));
        js.fire(to, "focusin", "focus", &other(old, ",\"bubbles\":true"));
    }
}

/// Place the caret of the focused field, within its text.
pub(crate) fn put_caret(h: &mut Host, at: usize, anchor: usize) {
    if let Some(c) = h.page.caret {
        let end = h.page.document.value(c.uid).chars().count();
        h.page.caret = Some(Caret {
            uid: c.uid,
            at: at.min(end),
            anchor: anchor.min(end),
        });
        h.dirty = true;
    }
}

/// Put text where the caret is, in place of the selection.
pub(crate) fn insert(page: &mut Page, id: Id, text: &str) -> bool {
    let d = &page.document;
    let Some(c) = page.caret.filter(|c| c.uid == id) else {
        return false;
    };
    let text = if d.tag(id) == "textarea" {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.replace(['\r', '\n'], "")
    };
    let number = kind(d, id) == "number";
    let mut new: Vec<char> = text
        .chars()
        .filter(|c| !number || c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let mut value: Vec<char> = d.value(id).chars().collect();
    let (a, b) = (c.at.min(c.anchor), c.at.max(c.anchor));
    let (a, b) = (a.min(value.len()), b.min(value.len()));
    let limit = d
        .attr(id, "maxlength")
        .and_then(|m| m.parse::<usize>().ok());
    if let Some(limit) = limit {
        new.truncate(limit.saturating_sub(value.len() - (b - a)));
    }
    if new.is_empty() && a == b {
        return false;
    }
    let at = a + new.len();
    value.splice(a..b, new);
    let value: String = value.into_iter().collect();
    page.document.set_value(id, &value);
    page.caret = Some(Caret {
        uid: id,
        at,
        anchor: at,
    });
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edit {
    Changed,
    Moved,
    /// Not a key for a text field.
    Ignored,
}

/// What a key does in a text field.
pub(crate) fn edit(page: &mut Page, id: Id, k: &KeyPress) -> Edit {
    let Some(c) = page.caret.filter(|c| c.uid == id) else {
        return Edit::Ignored;
    };
    let value: Vec<char> = page.document.value(id).chars().collect();
    let at = c.at.min(value.len());
    let line_start = value[..at]
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |i| i + 1);
    let line_end = |from: usize| {
        let rest = value[from..].iter().position(|c| *c == '\n');
        rest.map_or(value.len(), |i| from + i)
    };
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let word_left = || {
        let end = value[..at].iter().rposition(word).map_or(0, |i| i + 1);
        value[..end]
            .iter()
            .rposition(|c| !word(c))
            .map_or(0, |i| i + 1)
    };
    let word_right = || {
        let start = value[at..]
            .iter()
            .position(word)
            .map_or(value.len(), |i| at + i);
        let rest = value[start..].iter().position(|c| !word(c));
        rest.map_or(value.len(), |i| start + i)
    };
    let many = page.document.tag(id) == "textarea";
    let selected = c.at != c.anchor;
    let ctrl = k.mods.ctrl && !k.mods.alt;
    let to = match &*k.key {
        "ArrowLeft" if ctrl => word_left(),
        "ArrowRight" if ctrl => word_right(),
        "ArrowLeft" if selected && !k.mods.shift => c.at.min(c.anchor),
        "ArrowRight" if selected && !k.mods.shift => c.at.max(c.anchor),
        "ArrowLeft" => at.saturating_sub(1),
        "ArrowRight" => (at + 1).min(value.len()),
        "Home" => line_start,
        "End" => line_end(at),
        "ArrowUp" if many => match line_start.checked_sub(1) {
            Some(end) => {
                let start = value[..end]
                    .iter()
                    .rposition(|c| *c == '\n')
                    .map_or(0, |i| i + 1);
                (start + at - line_start).min(end)
            }
            None => 0,
        },
        "ArrowDown" if many => {
            let end = line_end(at);
            if end == value.len() {
                end
            } else {
                (end + 1 + at - line_start).min(line_end(end + 1))
            }
        }
        "a" | "A" if ctrl => {
            page.caret = Some(Caret {
                uid: id,
                at: value.len(),
                anchor: 0,
            });
            return Edit::Moved;
        }
        _ => {
            let read_only = page.document.attr(id, "readonly").is_some();
            let erase = match &*k.key {
                "Backspace" if ctrl => Some(word_left()),
                "Backspace" => Some(at.saturating_sub(1)),
                "Delete" if ctrl => Some(word_right()),
                "Delete" => Some((at + 1).min(value.len())),
                _ => None,
            };
            if let Some(other) = erase {
                if read_only {
                    return Edit::Moved;
                }
                if !selected {
                    page.caret = Some(Caret {
                        uid: id,
                        at,
                        anchor: other,
                    });
                }
                return if insert(page, id, "") {
                    Edit::Changed
                } else {
                    Edit::Moved
                };
            }
            let text = match &k.text {
                _ if ctrl => None,
                _ if k.key == "Enter" => many.then_some("\n"),
                _ if k.key == "Tab" || k.key == "Escape" => None,
                t => t.as_deref(),
            };
            return match text {
                Some(_) if read_only => Edit::Moved,
                Some(t) if insert(page, id, t) => Edit::Changed,
                Some(_) => Edit::Moved,
                None => Edit::Ignored,
            };
        }
    };
    page.caret = Some(Caret {
        uid: id,
        at: to,
        anchor: if k.mods.shift { c.anchor } else { to },
    });
    Edit::Moved
}

fn selected_text(h: &Host) -> Option<String> {
    let c = h.page.caret.filter(|c| c.at != c.anchor)?;
    if kind(&h.page.document, c.uid) == "password" {
        return None;
    }
    let (a, b) = (c.at.min(c.anchor), c.at.max(c.anchor));
    let value = h.page.document.value(c.uid);
    Some(value.chars().skip(a).take(b - a).collect())
}

fn typed(js: &mut Js, id: Id, kind: &str, data: Option<&str>) {
    host(|h| h.dirty = true);
    let data = data.map_or(String::from("null"), json);
    let init = format!("{{\"bubbles\":true,\"data\":{data},\"inputType\":\"{kind}\"}}");
    js.fire(Some(id), "input", "input", &init);
}

/// The focused field, if it can be changed.
fn editable(h: &Host) -> Option<Id> {
    let d = &h.page.document;
    let free = |f: &Id| is_field(d, *f) && !is_disabled(d, *f) && d.is_connected(*f);
    h.focus.filter(free)
}

pub(crate) fn paste(js: &mut Js, text: &str) {
    let done = host(|h| {
        let id = editable(h).filter(|f| h.page.document.attr(*f, "readonly").is_none())?;
        insert(&mut h.page, id, text).then_some(id)
    });
    if let Some(id) = done {
        typed(js, id, "insertFromPaste", Some(text));
    }
}

/// Go through the HTML numbers of the keys.
fn key_code(key: &str) -> u32 {
    match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Shift" => 16,
        "Control" => 17,
        "Alt" => 18,
        "Escape" => 27,
        " " => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Delete" => 46,
        _ => {
            let function = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok());
            let c = key.chars().next().unwrap_or('\0');
            match (function, c) {
                (Some(n), _) => 111 + n,
                (_, c) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u32,
                (_, ',') => 188,
                (_, '-') => 189,
                (_, '.') => 190,
                (_, '/') => 191,
                _ => 0,
            }
        }
    }
}

pub(crate) fn key(js: &mut Js, k: KeyPress) {
    if k.down && in_options(js, &k) {
        return;
    }
    let target = host(|h| {
        let d = &h.page.document;
        let body = || d.find_tag(ROOT, "body");
        h.focus.filter(|f| d.is_connected(*f)).or_else(body)
    });
    let code = key_code(&k.key);
    let init = |code: u32, char_code: u32| {
        format!(
            "{{\"bubbles\":true,\"cancelable\":true,\"composed\":true,\"key\":{},\"code\":{},\
             \"keyCode\":{code},\"charCode\":{char_code},\"repeat\":{},{}}}",
            json(&k.key),
            json(&k.code),
            k.repeat,
            mods_json(k.mods)
        )
    };
    if !k.down {
        js.fire(target, "keyup", "key", &init(code, 0));
        return;
    }
    if !js.fire(target, "keydown", "key", &init(code, 0)) {
        return;
    }
    let ctrl = k.mods.ctrl && !k.mods.alt;
    let char = k
        .text
        .as_ref()
        .and_then(|t| t.chars().next())
        .filter(|_| !ctrl);
    if let Some(c) = char.filter(|c| !c.is_control() || *c == '\r') {
        if !js.fire(target, "keypress", "key", &init(c as u32, c as u32)) {
            return;
        }
    }
    if !act(js, &k) {
        host(|h| h.send(Output::Unhandled(k)));
    }
}

/// Keys while a list of options is open.
fn in_options(js: &mut Js, k: &KeyPress) -> bool {
    let open = host(|h| match h.overlay.as_ref().map(|o| &o.what) {
        Some(What::Options(s)) => Some(*s),
        Some(What::Bubble) => {
            h.overlay = None;
            h.dirty = true;
            None
        }
        _ => None,
    });
    let Some(select) = open else {
        return false;
    };
    match &*k.key {
        "ArrowDown" | "ArrowUp" => {
            step_option(js, select, if k.key == "ArrowDown" { 1 } else { -1 });
            overlay::open_options(select);
        }
        "Enter" | "Escape" | " " | "Tab" => host(|h| {
            h.overlay = None;
            h.dirty = true;
        }),
        _ => {}
    }
    true
}

fn choose(js: &mut Js, select: Id, option: Id) {
    let changed = host(|h| {
        let d = h.doc();
        let new = d.selected(select) != Some(option);
        if new {
            d.select(select, Some(option));
        }
        new
    });
    if changed {
        js.fire(Some(select), "input", "event", BUBBLES);
        js.fire(Some(select), "change", "event", BUBBLES);
    }
}

fn step_option(js: &mut Js, select: Id, step: i32) {
    let next = host(|h| {
        let d = &h.page.document;
        let options = d.options(select);
        let now = d.selected(select);
        let mut i = options.iter().position(|o| Some(*o) == now)? as i32;
        loop {
            i += step;
            let o = *options.get(usize::try_from(i).ok()?)?;
            if d.attr(o, "disabled").is_none() {
                return Some(o);
            }
        }
    });
    if let Some(o) = next {
        choose(js, select, o);
    }
}

/// Do what a key does by itself. `false`: nothing in the page wants it.
fn act(js: &mut Js, k: &KeyPress) -> bool {
    let ctrl = k.mods.ctrl && !k.mods.alt;
    if let Some(id) = host(|h| editable(h)) {
        if ctrl {
            match &*k.key.to_ascii_lowercase() {
                "v" => {
                    host(|h| h.send(Output::PasteWanted));
                    return true;
                }
                c @ ("c" | "x") => {
                    let Some(text) = host(|h| selected_text(h)) else {
                        return true;
                    };
                    host(|h| h.send(Output::Copy(text)));
                    let cut = c == "x"
                        && host(|h| {
                            h.page.document.attr(id, "readonly").is_none()
                                && insert(&mut h.page, id, "")
                        });
                    if cut {
                        typed(js, id, "deleteByCut", None);
                    }
                    return true;
                }
                _ => {}
            }
        }
        if k.key == "Enter" && host(|h| h.page.document.tag(id) == "input") {
            submit_by_enter(js, id);
            return true;
        }
        if matches!(&*k.key, "ArrowUp" | "ArrowDown")
            && host(|h| kind(&h.page.document, id) == "number")
        {
            return step_number(js, id, k.key == "ArrowUp");
        }
        let text = k.text.as_deref().filter(|_| k.key != "Enter");
        let how = match &*k.key {
            "Backspace" => "deleteContentBackward",
            "Delete" => "deleteContentForward",
            "Enter" => "insertLineBreak",
            _ => "insertText",
        };
        if how != "insertText" || (text.is_some() && !ctrl) {
            let data = text.map_or(String::from("null"), json);
            let init = format!(
                "{{\"bubbles\":true,\"cancelable\":true,\"data\":{data},\"inputType\":\"{how}\"}}"
            );
            if !js.fire(Some(id), "beforeinput", "input", &init) {
                return true;
            }
        }
        match host(|h| edit(&mut h.page, id, k)) {
            Edit::Changed => {
                typed(js, id, how, text);
                return true;
            }
            Edit::Moved => {
                host(|h| h.dirty = true);
                return true;
            }
            Edit::Ignored => {}
        }
    }
    let Some(id) = host(|h| h.focus.filter(|f| h.page.document.is_connected(*f))) else {
        if k.key == "Tab" {
            tab(js, k.mods.shift);
            return true;
        }
        return false;
    };
    let (tag, kind) = host(|h| {
        let d = &h.page.document;
        (d.tag(id).to_string(), kind(d, id))
    });
    let press = "{\"bubbles\":true,\"cancelable\":true,\"composed\":true}";
    match (&*k.key, &*tag) {
        ("Tab", _) => tab(js, k.mods.shift),
        ("Enter", "a" | "button" | "summary") => click(js, id, press, k.mods.ctrl),
        ("Enter", "input") if matches!(&*kind, "submit" | "image" | "reset" | "button") => {
            click(js, id, press, false);
        }
        ("Enter", "input") => submit_by_enter(js, id),
        (" ", "button" | "summary") => click(js, id, press, false),
        (" ", "input") if !matches!(&*kind, "range" | "color") => click(js, id, press, false),
        ("Enter" | " ", "select") => overlay::open_options(id),
        ("ArrowDown" | "ArrowRight", "select") => step_option(js, id, 1),
        ("ArrowUp" | "ArrowLeft", "select") => step_option(js, id, -1),
        ("ArrowUp" | "ArrowRight", "input") if kind == "range" => return step_number(js, id, true),
        ("ArrowDown" | "ArrowLeft", "input") if kind == "range" => {
            return step_number(js, id, false);
        }
        ("Escape", _) => focus(js, None),
        _ => return false,
    }
    true
}

fn step_number(js: &mut Js, id: Id, up: bool) -> bool {
    host(|h| {
        let d = &h.page.document;
        let get = |n: &str| d.attr(id, n).and_then(|v| v.parse::<f64>().ok());
        let range = kind(d, id) == "range";
        let (low, high) = if range {
            (Some(0.0), Some(100.0))
        } else {
            (None, None)
        };
        let step = get("step").filter(|s| *s > 0.0).unwrap_or(1.0);
        let now = d
            .value(id)
            .parse()
            .unwrap_or(if range { 50.0 } else { 0.0 });
        let mut v: f64 = now + if up { step } else { -step };
        if let Some(m) = get("min").or(low) {
            v = v.max(m);
        }
        if let Some(m) = get("max").or(high) {
            v = v.min(m);
        }
        let text = format!("{}", (v * 1e9).round() / 1e9);
        h.doc().set_value(id, &text);
        put_caret(h, usize::MAX, usize::MAX);
        h.focus_value = text;
    });
    js.fire(Some(id), "input", "event", BUBBLES);
    js.fire(Some(id), "change", "event", BUBBLES);
    true
}

fn submit_by_enter(js: &mut Js, id: Id) {
    let edited = host(|h| {
        let value = h.page.document.value(id);
        let old = std::mem::replace(&mut h.focus_value, value.clone());
        old != value
    });
    if edited {
        js.fire(Some(id), "change", "event", BUBBLES);
    }
    let found = host(|h| {
        let d = &h.page.document;
        let form = d.form_of(id)?;
        let all = d.controls(form);
        let button = all
            .iter()
            .find(|c| matches!(&*kind(d, **c), "submit" | "image"));
        let fields = all.iter().filter(|c| is_field(d, **c)).count();
        Some((form, button.copied(), fields))
    });
    match found {
        Some((_, Some(button), _)) => {
            click(js, button, "{\"bubbles\":true,\"cancelable\":true}", false);
        }
        Some((form, None, 1)) => forms::request_submit(js, form, None),
        _ => {}
    }
}

/// Go to the next or previous thing that takes the focus.
fn tab(js: &mut Js, back: bool) {
    let next = host(|h| {
        let mut all: Vec<Id> = h
            .page
            .document
            .all_descendants(ROOT)
            .into_iter()
            .filter(|n| {
                let d = &h.page.document;
                is_focusable(d, *n) && d.attr(*n, "tabindex").is_none_or(|t| !t.starts_with('-'))
            })
            .collect();
        if back {
            all.reverse();
        }
        let now = h.focus.and_then(|f| all.iter().position(|n| *n == f));
        let from = now.map_or(0, |i| i + 1);
        let from = from.min(all.len());
        all.rotate_left(from);
        let seen = |n: &Id| h.page.place(*n).is_some();
        all.into_iter().find(seen)
    });
    if let Some(n) = next {
        focus(js, Some(n));
        host(|h| {
            crate::natives::scroll_into_view(h, n, "nearest");
            put_caret(h, usize::MAX, 0);
        });
    }
}

/// The pointer went from one element to another.
fn hover(js: &mut Js, to: Option<Id>, init: &str) {
    let moved = host(|h| {
        let old = h.hover.filter(|o| h.page.document.exists(*o));
        if old == to && h.hover == to {
            return None;
        }
        let path = |n: Option<Id>| -> Vec<Id> {
            let d = &h.page.document;
            n.map_or(Vec::new(), |n| d.path(n).collect())
        };
        let (was, is) = (path(old), path(to));
        let left: Vec<Id> = was.iter().filter(|n| !is.contains(n)).copied().collect();
        let entered: Vec<Id> = is.iter().filter(|n| !was.contains(n)).copied().collect();
        // Most elements look the same: then there is nothing to lay out.
        for n in left.iter().chain(&entered) {
            if h.page.reacts_to_hover(*n) {
                h.doc().set_state(*n, HOVER, entered.contains(n));
            }
        }
        h.hover = to;
        Some((old, left, entered))
    });
    let Some((old, left, entered)) = moved else {
        return;
    };
    let with = |other: Option<Id>, bubbles: bool| {
        let other = other.map_or(String::from("null"), |n| n.to_string());
        let rest = init.trim_start_matches('{');
        format!("{{\"bubbles\":{bubbles},\"cancelable\":{bubbles},\"relatedTarget\":{other},{rest}")
    };
    if old.is_some() {
        for (kind, prefix) in [("pointer", "pointer"), ("mouse", "mouse")] {
            js.fire(old, &format!("{prefix}out"), kind, &with(to, true));
            for n in &left {
                js.fire(Some(*n), &format!("{prefix}leave"), kind, &with(to, false));
            }
        }
    }
    if to.is_some() {
        for (kind, prefix) in [("pointer", "pointer"), ("mouse", "mouse")] {
            js.fire(to, &format!("{prefix}over"), kind, &with(old, true));
            for n in entered.iter().rev() {
                js.fire(Some(*n), &format!("{prefix}enter"), kind, &with(old, false));
            }
        }
    }
}

pub(crate) struct Pointer {
    pub what: Mouse,
    pub uid: Option<Id>,
    pub x: f32,
    pub y: f32,
    pub button: u8,
    pub clicks: u8,
    pub mods: Mods,
}

/// The mouse did something while the browser shows something over the page.
/// Returns whether it was for that.
fn over_page(js: &mut Js, p: &Pointer) -> bool {
    let uid = p.uid.filter(|u| u & OVER != 0).map(|u| u & !OVER);
    let picked = host(|h| {
        let o = h.overlay.as_mut()?;
        let What::Options(select) = o.what else {
            if matches!(p.what, Mouse::Down) {
                h.overlay = None;
                h.dirty = true;
            }
            return None;
        };
        let mut option = None;
        match p.what {
            Mouse::Move => {
                if o.point_at(uid) {
                    h.dirty = true;
                }
            }
            Mouse::Down if uid.is_none() => {
                h.overlay = None;
                h.dirty = true;
            }
            Mouse::Down => {
                option = uid.and_then(|u| o.choice(u)?.parse::<usize>().ok());
                if option.is_some() {
                    h.overlay = None;
                    h.dirty = true;
                }
            }
            Mouse::Up => {}
        }
        Some((select, option))
    });
    let Some((select, option)) = picked else {
        return uid.is_some();
    };
    if let Some(i) = option {
        let id = host(|h| h.page.document.options(select).get(i).copied());
        if let Some(id) = id {
            choose(js, select, id);
        }
    }
    true
}

/// Move the caret, or the end of the selection, to the pointer.
fn caret_to(p: &Pointer, extend: bool) {
    host(|h| {
        let Some(c) = h.page.caret else {
            return;
        };
        let fixed = h.page.place(c.uid).is_some_and(|b| b.fixed);
        let y = if fixed { p.y } else { p.y + h.scroll };
        let n = h.page.char_at(c, p.x, y);
        put_caret(h, n, if extend { c.anchor } else { n });
    });
}

fn slide(js: &mut Js, id: Id, p: &Pointer) {
    let changed = host(|h| {
        let [x, _, w, _] = h.rect(id)?;
        let d = &h.page.document;
        let get = |n: &str, or: f64| d.attr(id, n).and_then(|v| v.parse().ok()).unwrap_or(or);
        let (min, max, step) = (get("min", 0.0), get("max", 100.0), get("step", 1.0));
        // The knob does not leave the box.
        let part = f64::from((p.x - x - 8.0) / (w - 16.0).max(1.0)).clamp(0.0, 1.0);
        let mut v = min + part * (max - min);
        if step > 0.0 {
            v = min + ((v - min) / step).round() * step;
        }
        let text = format!("{}", (v.min(max) * 1e6).round() / 1e6);
        let new = d.value(id) != text;
        h.doc().set_value(id, &text);
        new.then_some(())
    });
    if changed.is_some() {
        js.fire(Some(id), "input", "event", BUBBLES);
    }
}

pub(crate) fn mouse(js: &mut Js, p: &Pointer) {
    if over_page(js, p) {
        return;
    }
    let target = host(|h| {
        let hit = p
            .uid
            .filter(|u| u & OVER == 0)
            .and_then(|u| h.element_at(u));
        hit.or_else(|| h.page_element())
    });
    let Some(id) = target else {
        return;
    };
    let down = host(|h| h.pressed.is_some());
    let buttons = u8::from(down || matches!(p.what, Mouse::Down));
    let common = format!(
        "\"clientX\":{x},\"clientY\":{y},\"screenX\":{x},\"screenY\":{y},\"button\":{},\
         \"buttons\":{buttons},\"detail\":{},\"composed\":true,{}",
        p.button,
        p.clicks,
        mods_json(p.mods),
        x = p.x,
        y = p.y
    );
    let init = format!("{{\"bubbles\":true,\"cancelable\":true,{common}}}");
    let range = |id: Id| host(|h| kind(&h.page.document, id) == "range");
    match p.what {
        Mouse::Move => {
            hover(js, Some(id), &format!("{{{common}}}"));
            js.fire(Some(id), "pointermove", "pointer", &init);
            js.fire(Some(id), "mousemove", "mouse", &init);
            if host(|h| h.selecting) {
                caret_to(p, true);
            } else if let Some(r) = host(|h| h.pressed).filter(|r| range(*r)) {
                slide(js, r, p);
            }
        }
        Mouse::Down => {
            host(|h| h.pressed = Some(id));
            js.fire(Some(id), "pointerdown", "pointer", &init);
            if !js.fire(Some(id), "mousedown", "mouse", &init) || p.button != 0 {
                return;
            }
            let (to, field, select) = host(|h| {
                let d = &h.page.document;
                if !d.exists(id) {
                    return (None, false, false);
                }
                let to = d.path(id).find(|n| is_focusable(d, *n));
                let field = to.is_some_and(|t| is_field(d, t));
                let select = to.is_some_and(|t| d.tag(t) == "select");
                (to, field, select)
            });
            // Pressing a label leaves the focus to the click.
            let label = host(|h| {
                let d = &h.page.document;
                d.exists(id) && d.path(id).any(|n| d.tag(n) == "label")
            });
            if to.is_some() || !label {
                focus(js, to);
            }
            if field && host(|h| h.focus == to) {
                caret_to(p, p.mods.shift);
                host(|h| {
                    h.selecting = true;
                    if p.clicks == 2 {
                        select_word(h);
                    } else if p.clicks > 2 {
                        put_caret(h, usize::MAX, 0);
                    }
                });
            }
            if let Some(r) = to.filter(|t| range(*t)) {
                slide(js, r, p);
            }
            if let Some(s) = to.filter(|_| select) {
                overlay::open_options(s);
            }
        }
        Mouse::Up => {
            let pressed = host(|h| {
                h.selecting = false;
                h.pressed.take()
            });
            js.fire(Some(id), "pointerup", "pointer", &init);
            js.fire(Some(id), "mouseup", "mouse", &init);
            let Some(from) = pressed else {
                return;
            };
            if range(from) {
                js.fire(Some(from), "change", "event", BUBBLES);
            }
            let both = host(|h| {
                let d = &h.page.document;
                if !d.exists(from) || !d.exists(id) {
                    return None;
                }
                let common = d.path(from).find(|n| d.path(id).any(|p| p == *n));
                common.and_then(|c| h.element_at(c))
            });
            let Some(both) = both else {
                return;
            };
            match p.button {
                0 => {
                    click(js, both, &init, p.mods.ctrl);
                    if p.clicks == 2 {
                        js.fire(Some(both), "dblclick", "mouse", &init);
                    }
                }
                1 => {
                    if js.fire(Some(both), "auxclick", "mouse", &init) {
                        if let Some(url) = link_at(both) {
                            host(|h| h.send(Output::OpenTab(url)));
                        }
                    }
                }
                _ => {
                    js.fire(Some(both), "contextmenu", "mouse", &init);
                }
            }
        }
    }
}

fn select_word(h: &mut Host) {
    let Some(c) = h.page.caret else {
        return;
    };
    let value: Vec<char> = h.page.document.value(c.uid).chars().collect();
    let at = c.at.min(value.len());
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let start = value[..at]
        .iter()
        .rposition(|c| !word(c))
        .map_or(0, |i| i + 1);
    let rest = value[at..].iter().position(|c| !word(c));
    put_caret(h, rest.map_or(value.len(), |i| at + i), start);
}

/// Address of the link around an element, if it is one of the web.
fn link_at(id: Id) -> Option<String> {
    host(|h| {
        let d = &h.page.document;
        let mut around = d.exists(id).then(|| d.path(id))?;
        let href = around.find_map(|n| {
            let link = matches!(d.tag(n), "a" | "area");
            d.attr(n, "href").filter(|_| link)
        })?;
        Some(h.resolve(href)).filter(|u| net::is_url(u))
    })
}

/// Run the code of a `javascript:` address.
pub(crate) fn run_link(js: &mut Js, code: &str) {
    let bytes: Vec<u8> = percent_decode(code);
    let code = String::from_utf8_lossy(&bytes).into_owned();
    let url = host(|h| h.address());
    js.run(&code, &url, false, None);
}

pub(crate) fn percent_decode(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = text.get(i + 1..i + 3).filter(|_| b[i] == b'%');
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

/// Click an element: tell the page, then follow the link, press the button...
pub(crate) fn click(js: &mut Js, id: Id, init: &str, new_tab: bool) {
    // The nearest element for which a click means something.
    let found = host(|h| {
        let d = &h.page.document;
        if !d.exists(id) {
            return None;
        }
        let acts = |n: &Id| {
            matches!(
                d.tag(*n),
                "button" | "input" | "label" | "summary" | "select" | "textarea"
            ) || (matches!(d.tag(*n), "a" | "area") && d.attr(*n, "href").is_some())
        };
        let active = d.path(id).find(acts);
        let disabled = active.is_some_and(|a| is_disabled(d, a));
        (!disabled).then(|| {
            let (tag, kind) = active.map_or((String::new(), String::new()), |a| {
                (d.tag(a).to_string(), kind(d, a))
            });
            (active, tag, kind)
        })
    });
    let Some((active, tag, kind)) = found else {
        return;
    };
    // These change before the page knows, and go back if it does not agree.
    let toggled = active.filter(|_| tag == "input" && matches!(&*kind, "checkbox" | "radio"));
    let before = toggled.map(|t| {
        host(|h| {
            let d = h.doc();
            let on = d.attr(t, "checked").is_some();
            let group: Vec<Id> = match d.form_of(t) {
                Some(f) => d.controls(f),
                None => d
                    .descendants(ROOT)
                    .filter(|n| d.tag(*n) == "input")
                    .collect(),
            };
            let was = group.into_iter().find(|n| {
                d.attr(*n, "checked").is_some()
                    && d.attr(*n, "type") == Some("radio")
                    && d.attr(*n, "name") == d.attr(t, "name")
            });
            d.set_checked(t, kind == "radio" || !on);
            (on, was)
        })
    });
    let go = js.fire(Some(id), "click", "mouse", init);
    if let (Some(t), Some((on, was))) = (toggled, before) {
        if !go {
            host(|h| {
                h.doc().set_checked(t, on);
                if let Some(w) = was.filter(|_| kind == "radio") {
                    h.doc().set_checked(w, true);
                }
            });
        } else if !on || kind == "checkbox" {
            js.fire(Some(t), "input", "event", BUBBLES);
            js.fire(Some(t), "change", "event", BUBBLES);
        }
        return;
    }
    let Some(active) = active.filter(|a| go && host(|h| h.page.document.is_connected(*a))) else {
        return;
    };
    match (&*tag, &*kind) {
        ("a" | "area", _) => follow(js, active, new_tab),
        ("button" | "input", "submit" | "image") => {
            if let Some(form) = host(|h| h.page.document.form_of(active)) {
                forms::request_submit(js, form, Some(active));
            }
        }
        ("button" | "input", "reset") => {
            let form = host(|h| h.page.document.form_of(active));
            let init = "{\"bubbles\":true,\"cancelable\":true}";
            if let Some(f) = form.filter(|f| js.fire(Some(*f), "reset", "event", init)) {
                host(|h| h.doc().reset(f));
            }
        }
        ("label", _) => {
            let control = host(|h| {
                let d = &h.page.document;
                let control = |n: &Id| {
                    matches!(d.tag(*n), "input" | "select" | "textarea" | "button")
                        && forms::kind(d, *n) != "hidden"
                };
                match d.attr(active, "for") {
                    Some(name) => d.by_id(name).filter(control),
                    None => d.descendants(active).find(control),
                }
            });
            if let Some(c) = control {
                focus(js, Some(c));
                let init = "{\"bubbles\":true,\"cancelable\":true,\"composed\":true}";
                click(js, c, init, false);
            }
        }
        ("summary", _) => {
            let details = host(|h| {
                let d = h.doc();
                let details = d.parent(active).filter(|p| d.tag(*p) == "details")?;
                if d.attr(details, "open").is_some() {
                    d.remove_attr(details, "open");
                } else {
                    d.set_attr(details, "open", "");
                }
                Some(details)
            });
            if details.is_some() {
                js.fire(details, "toggle", "event", "");
            }
        }
        _ => {}
    }
}

fn follow(js: &mut Js, link: Id, new_tab: bool) {
    let (url, blank) = host(|h| {
        let d = &h.page.document;
        let href = d.attr(link, "href").unwrap_or("").trim().to_string();
        let blank = d.attr(link, "target") == Some("_blank");
        let code = href
            .get(..11)
            .is_some_and(|s| s.eq_ignore_ascii_case("javascript:"));
        (if code { href } else { h.resolve(&href) }, blank)
    });
    if url
        .get(..11)
        .is_some_and(|s| s.eq_ignore_ascii_case("javascript:"))
    {
        return run_link(js, &url[11..]);
    }
    host(|h| {
        if (new_tab || blank) && net::is_url(&url) {
            h.send(Output::OpenTab(url));
        } else {
            let to = Navigation::to(url, Action::Push, true);
            h.tasks.push_back(Task::Navigate(to));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &str) -> KeyPress {
        KeyPress {
            key: key.into(),
            code: String::new(),
            text: (key.chars().count() == 1).then(|| key.to_string()),
            mods: Mods::default(),
            down: true,
            repeat: false,
        }
    }

    #[test]
    fn edits_text() {
        let mut page = Page::from_html("<input maxlength=5><textarea></textarea>", "", (300, 300));
        let (input, area) = (
            page.document.find_tag(ROOT, "input").unwrap(),
            page.document.find_tag(ROOT, "textarea").unwrap(),
        );
        let at = |uid| {
            Some(Caret {
                uid,
                at: 0,
                anchor: 0,
            })
        };
        page.caret = at(input);
        for k in [
            "a",
            "é",
            "c",
            "ArrowLeft",
            "Backspace",
            "x",
            "End",
            "1",
            "2",
            "3",
        ] {
            edit(&mut page, input, &press(k));
        }
        assert_eq!(page.document.value(input), "axc12");
        let all = KeyPress {
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
            ..press("a")
        };
        assert_eq!(edit(&mut page, input, &all), Edit::Moved);
        edit(&mut page, input, &press("z"));
        assert_eq!(page.document.value(input), "z");

        page.caret = at(area);
        for k in ["a", "b", "Enter", "c", "ArrowUp", "x"] {
            edit(&mut page, area, &press(k));
        }
        assert_eq!(page.document.value(area), "axb\nc");
    }

    #[test]
    fn json_text() {
        assert_eq!(json("a\"\\\n"), "\"a\\\"\\\\\\u000a\"");
    }
}
