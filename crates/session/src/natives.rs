//! Functions of the browser that the prelude is written on. Nodes are given
//! as numbers, -1 for none; addresses and texts as strings.

use boa_engine::error::RuntimeLimitError;
use boa_engine::object::builtins::{AlignedVec, JsArray, JsArrayBuffer};
use boa_engine::{Context, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction};
use core_dom::document::{Document, Id, Kind, ROOT};
use css_style::css::{self, PseudoElement, Selector};
use lite_engine::Caret;
use sha2::Digest;
use url::{quirks, Url};

use crate::engine::Js;
use crate::fetch::{self, Answer, Call};
use crate::host::{host, origin, Action, Entry, Host, Navigation, Task};
use crate::{forms, input, storage, Input, Output};

type Args<'a> = &'a [JsValue];
type Native = fn(Args, &mut Context) -> JsResult<JsValue>;

/// The object `N` of the prelude.
pub(crate) fn object(context: &mut Context) -> JsObject {
    let object = JsObject::with_null_proto();
    for (name, f) in TABLE {
        let f = *f;
        let native = NativeFunction::from_copy_closure(move |_, args, context| {
            if host(|h| h.stopped()) {
                // The user left. Scripts cannot catch this one.
                return Err(RuntimeLimitError::LoopIteration.into());
            }
            f(args, context)
        });
        let function = native.to_js_function(context.realm());
        // Cannot fail: the object is new.
        let _ = object.set(JsString::from(*name), function, false, context);
    }
    object
}

fn number(a: Args, i: usize) -> f64 {
    a.get(i).and_then(JsValue::as_number).unwrap_or(0.0)
}

fn id(a: Args, i: usize) -> Id {
    some_id(a, i).unwrap_or(ROOT)
}

fn some_id(a: Args, i: usize) -> Option<Id> {
    let n = a.get(i).and_then(JsValue::as_number)?;
    (n >= 0.0).then_some(n as Id)
}

fn flag(a: Args, i: usize) -> bool {
    a.get(i).is_some_and(JsValue::to_boolean)
}

fn text(a: Args, i: usize) -> String {
    let s = a.get(i).and_then(JsValue::as_string);
    s.map_or(String::new(), |s| s.to_std_string_lossy())
}

fn bytes(a: Args, i: usize) -> Option<Vec<u8>> {
    let value = a.get(i)?;
    if let Some(s) = value.as_string() {
        return Some(s.to_std_string_lossy().into_bytes());
    }
    JsArrayBuffer::from_object(value.as_object()?)
        .ok()?
        .to_vec()
}

fn node(n: Option<Id>) -> JsResult<JsValue> {
    Ok(n.map_or(JsValue::from(-1), |n| JsValue::from(f64::from(n))))
}

fn string(s: &str) -> JsResult<JsValue> {
    Ok(JsString::from(s).into())
}

fn or_null(s: Option<&str>) -> JsResult<JsValue> {
    s.map_or(Ok(JsValue::null()), string)
}

fn yes(b: bool) -> JsResult<JsValue> {
    Ok(b.into())
}

fn nothing() -> JsResult<JsValue> {
    Ok(JsValue::undefined())
}

fn array(values: impl IntoIterator<Item = JsValue>, c: &mut Context) -> JsValue {
    JsArray::from_iter(values, c).into()
}

fn nodes(ids: &[Id], c: &mut Context) -> JsResult<JsValue> {
    Ok(array(ids.iter().map(|n| JsValue::from(f64::from(*n))), c))
}

fn numbers(values: &[f32], c: &mut Context) -> JsResult<JsValue> {
    Ok(array(
        values.iter().map(|v| JsValue::from(f64::from(*v))),
        c,
    ))
}

fn strings<S: AsRef<str>>(
    values: impl IntoIterator<Item = S>,
    c: &mut Context,
) -> JsResult<JsValue> {
    let values = values.into_iter();
    Ok(array(values.map(|s| JsString::from(s.as_ref()).into()), c))
}

pub(crate) fn buffer(bytes: &[u8], c: &mut Context) -> JsResult<JsValue> {
    let block = AlignedVec::from_iter(0, bytes.iter().copied());
    Ok(JsArrayBuffer::from_byte_block(block, c)?.into())
}

fn doc<T>(f: impl FnOnce(&mut Document) -> T) -> T {
    host(|h| f(h.doc()))
}

fn selectors(a: Args, i: usize) -> JsResult<Vec<Selector>> {
    let source = text(a, i);
    css::parse_selectors(&source).ok_or_else(|| {
        let message = format!("'{source}' is not a valid selector.");
        JsNativeError::syntax().with_message(message).into()
    })
}

fn parts(u: &Url, c: &mut Context) -> JsResult<JsValue> {
    let all = [
        quirks::href(u),
        quirks::protocol(u),
        quirks::username(u),
        quirks::password(u),
        quirks::host(u),
        quirks::hostname(u),
        quirks::port(u),
        quirks::pathname(u),
        quirks::search(u),
        quirks::hash(u),
        &quirks::origin(u),
    ];
    strings(all, c)
}

fn after(name: &str) -> Option<PseudoElement> {
    match name.trim_start_matches(':') {
        "" => None,
        "before" => Some(PseudoElement::Before),
        "after" => Some(PseudoElement::After),
        _ => Some(PseudoElement::Other),
    }
}

/// Bits of `compareDocumentPosition`.
fn compare(d: &Document, a: Id, b: Id) -> i32 {
    if a == b {
        return 0;
    }
    let path = |n| {
        let mut p: Vec<Id> = d.ancestors(n).collect();
        p.reverse();
        p
    };
    let (pa, pb) = (path(a), path(b));
    if pa[0] != pb[0] {
        return 1 | 32 | if a < b { 4 } else { 2 };
    }
    let same = pa.iter().zip(&pb).take_while(|(x, y)| x == y).count();
    match (pa.get(same), pb.get(same)) {
        (None, _) => 16 | 4,
        (_, None) => 8 | 2,
        (Some(x), Some(y)) => {
            let first = d.children(pa[same - 1]).find(|c| c == x || c == y);
            if first == Some(*x) {
                4
            } else {
                2
            }
        }
    }
}

/// Text as it is seen, more or less: words, lines and paragraphs.
pub(crate) fn inner_text(d: &Document, root: Id) -> String {
    fn walk(d: &Document, n: Id, out: &mut String) {
        if let Kind::Text(t) = d.kind(n) {
            for c in t.chars() {
                if !c.is_ascii_whitespace() {
                    out.push(c);
                } else if !out.ends_with([' ', '\n']) && !out.is_empty() {
                    out.push(' ');
                }
            }
            return;
        }
        let tag = d.tag(n);
        if matches!(tag, "script" | "style" | "head" | "noscript" | "template")
            || d.attr(n, "hidden").is_some()
        {
            return;
        }
        if tag == "br" {
            out.push('\n');
            return;
        }
        let inline = matches!(
            tag,
            "" | "a"
                | "abbr"
                | "b"
                | "bdi"
                | "button"
                | "cite"
                | "code"
                | "em"
                | "font"
                | "i"
                | "img"
                | "input"
                | "kbd"
                | "label"
                | "mark"
                | "q"
                | "s"
                | "samp"
                | "select"
                | "small"
                | "span"
                | "strong"
                | "sub"
                | "sup"
                | "svg"
                | "td"
                | "th"
                | "time"
                | "u"
        );
        let line = |out: &mut String| {
            while out.ends_with(' ') {
                out.pop();
            }
            if !inline && !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        };
        if !inline {
            line(out);
        }
        for c in d.children(n) {
            walk(d, c, out);
        }
        if !inline {
            line(out);
        } else if matches!(tag, "td" | "th") {
            out.push('\t');
        }
    }
    let mut out = String::new();
    if let Some(t) = d.text(root) {
        return t.to_string();
    }
    for c in d.children(root) {
        walk(d, c, &mut out);
    }
    out.trim().to_string()
}

/// Client size and offset, scrollable size, and scroll position.
fn sizes(h: &mut Host, id: Id) -> [f32; 8] {
    let (w, view) = (h.page.viewport.0 as f32, h.page.viewport.1 as f32);
    if h.is_page(id) && h.page.document.is_connected(id) {
        let end = h.page_element().and_then(|e| h.page.place(e));
        let height = end.map_or(0.0, |p| p.rect.bottom()).max(h.height as f32);
        let own = if h.page.document.tag(id) == "html" {
            view
        } else {
            end.map_or(view, |p| p.inner.height)
        };
        return [w, own, 0.0, 0.0, w, height.max(view), 0.0, h.scroll];
    }
    if !h.page.document.is_connected(id) {
        return [0.0; 8];
    }
    let Some(p) = h.page.place(id) else {
        return [0.0; 8];
    };
    [
        p.inner.width.round(),
        p.inner.height.round(),
        p.inner.x - p.rect.x,
        p.inner.y - p.rect.y,
        (p.inner.width + p.scroll.0 + p.room.0).round(),
        (p.inner.height + p.scroll.1 + p.room.1).round(),
        p.scroll.0,
        p.scroll.1,
    ]
}

pub(crate) fn set_scroll(h: &mut Host, id: Id, x: f32, y: f32) {
    if h.is_page(id) {
        h.scroll_wanted = Some(y.max(0.0));
        return;
    }
    let Some(p) = h.page.place(id) else {
        return;
    };
    let limit = |v: f32, now: f32, room: f32| v.clamp(0.0, (now + room).max(0.0));
    let new = (
        limit(x, p.scroll.0, p.room.0),
        limit(y, p.scroll.1, p.room.1),
    );
    if new != p.scroll {
        h.page.offsets.insert(id, new);
        h.doc().touch();
        h.tasks.push_back(Task::Event(id, "scroll"));
    }
}

/// Scroll whatever is around an element until it can be seen.
pub(crate) fn scroll_into_view(h: &mut Host, id: Id, block: &str) {
    let view = h.page.viewport.1 as f32;
    let around: Vec<Id> = h.page.document.path(id).skip(1).collect();
    for a in around {
        if h.is_page(a) || h.page.document.element(a).is_none() {
            continue;
        }
        let (Some(p), Some(e)) = (h.page.place(a), h.page.place(id)) else {
            continue;
        };
        if p.room.1 + p.scroll.1 > 0.0 {
            let y =
                p.scroll.1 + aligned(e.rect.y - p.inner.y, e.rect.height, p.inner.height, block);
            set_scroll(h, a, p.scroll.0, y);
        }
    }
    if let Some(p) = h.page.place(id).filter(|p| !p.fixed) {
        let up = h.scroll_wanted.unwrap_or(h.scroll);
        let y = up + aligned(p.rect.y - up, p.rect.height, view, block);
        h.scroll_wanted = Some(y.max(0.0));
    }
}

/// How far to move so that something at `top` is where it should be.
fn aligned(top: f32, height: f32, room: f32, block: &str) -> f32 {
    match block {
        "center" => top - (room - height) / 2.0,
        "end" => top + height - room,
        "nearest" if top >= 0.0 && top + height <= room => 0.0,
        "nearest" if top > 0.0 && height < room => top + height - room,
        _ => top,
    }
}

fn positioned(h: &mut Host, id: Id) -> Option<Id> {
    if !h.page.document.is_connected(id) || h.is_page(id) {
        return None;
    }
    if h.page.place(id).is_none_or(|p| p.fixed) {
        return None;
    }
    let around: Vec<Id> = h.page.document.path(id).skip(1).collect();
    around.into_iter().find(|a| {
        matches!(h.page.document.tag(*a), "body" | "td" | "th" | "table")
            || (h.page.document.element(*a).is_some()
                && h.page.computed_value(*a, "position", None) != "static")
    })
}

fn request(a: Args, headers: &[String], page: String) -> Call {
    Call {
        method: text(a, 1),
        url: text(a, 2),
        headers: headers
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| (p[0].clone(), p[1].clone()))
            .collect(),
        body: bytes(a, 4),
        credentials: text(a, 5),
        mode: text(a, 6),
        page,
    }
}

/// Read an array of strings.
fn read_list(a: Args, i: usize, c: &mut Context) -> JsResult<Vec<String>> {
    let Some(object) = a.get(i).and_then(JsValue::as_object) else {
        return Ok(Vec::new());
    };
    let list = JsArray::from_object(object)?;
    let mut out = Vec::new();
    for i in 0..list.length(c)? {
        out.push(list.at(i as i64, c)?.to_string(c)?.to_std_string_lossy());
    }
    Ok(out)
}

/// Arguments of `fetched` in the prelude.
pub(crate) fn answer(id: u32, r: &Result<Answer, String>, c: &mut Context) -> Vec<JsValue> {
    match r {
        Ok(r) => {
            let headers = r.headers.iter().flat_map(|(n, v)| [n, v]);
            let headers = strings(headers, c).unwrap_or_default();
            vec![
                id.into(),
                r.status.into(),
                JsString::from(r.url.as_str()).into(),
                headers,
                buffer(&r.body, c).unwrap_or_default(),
            ]
        }
        Err(e) => {
            let none = JsValue::undefined;
            let message = JsString::from(e.as_str()).into();
            vec![id.into(), none(), none(), none(), none(), message]
        }
    }
}

fn push_state(h: &mut Host, url: &str, state: String, replace: bool) -> bool {
    let new = if url.is_empty() {
        h.address()
    } else {
        h.resolve(url)
    };
    let old = h.address();
    let file = old.starts_with("file:") && new.starts_with("file:");
    if origin(&new) != origin(&old) || (origin(&new) == "null" && new != old && !file) {
        return false;
    }
    let private = if net::is_url(&new) {
        new.clone()
    } else {
        new.trim_start_matches("file:///").to_string()
    };
    h.page.url.clone_from(&private);
    let entry = Entry {
        url: private,
        state,
        scroll: h.scroll,
        document: h.document,
    };
    if replace && !h.history.is_empty() {
        let at = h.at;
        h.history[at] = entry;
    } else {
        push_entry(h, entry);
    }
    h.send(Output::Url(new));
    crate::tell_history(h);
    true
}

pub(crate) fn push_entry(h: &mut Host, entry: Entry) {
    let (at, up) = (h.at, h.scroll);
    if let Some(e) = h.history.get_mut(at) {
        e.scroll = up;
    }
    h.history.truncate(at + 1);
    h.history.push(entry);
    if h.history.len() > 100 {
        h.history.remove(0);
    }
    h.at = h.history.len() - 1;
}

fn inserted(root: Id, c: &mut Context) {
    host(|h| {
        let d = &h.page.document;
        if !d.is_connected(root) {
            return;
        }
        let all = std::iter::once(root).chain(d.all_descendants(root));
        let links = all.filter(|n| d.tag(*n) == "link");
        let ready: Vec<Id> = links
            .filter(|n| {
                let url = d.attr(*n, "href").map(|u| h.page.resolve(u));
                url.is_some_and(|u| h.page.sheets.contains_key(&u))
            })
            .collect();
        for l in ready {
            h.tasks.push_back(Task::Event(l, "load"));
        }
    });
    Js(Some(c)).start_scripts(root);
}

fn navigate(h: &mut Host, to: &str, replace: bool) {
    let url = h.resolve(to);
    if url.is_empty() {
        return;
    }
    let action = if replace {
        Action::Replace
    } else {
        Action::Push
    };
    let to = Navigation::to(url, action, true);
    h.tasks.push_back(Task::Navigate(to));
}

/// Percent-encoded text of a query.
fn unescape(s: &str) -> String {
    let pair = format!("k={}", s.replace('&', "%26"));
    let mut all = url::form_urlencoded::parse(pair.as_bytes());
    all.next().map_or(String::new(), |(_, v)| v.into_owned())
}

fn digest(name: &str, data: &[u8]) -> Option<Vec<u8>> {
    Some(match name.to_ascii_uppercase().as_str() {
        "SHA-1" => <sha1::Sha1 as sha1::Digest>::digest(data).to_vec(),
        "SHA-256" => sha2::Sha256::digest(data).to_vec(),
        "SHA-384" => sha2::Sha384::digest(data).to_vec(),
        "SHA-512" => sha2::Sha512::digest(data).to_vec(),
        _ => return None,
    })
}

fn stored(a: Args, c: &mut Context) -> JsResult<JsValue> {
    let (kind, op, name, value) = (text(a, 0), text(a, 1), text(a, 2), text(a, 3));
    enum Found {
        Value(Option<String>),
        Keys(Vec<String>),
        Done(bool),
    }
    let act = |items: &mut std::collections::BTreeMap<String, String>| match &*op {
        "get" => Found::Value(items.get(&name).cloned()),
        "keys" => Found::Keys(items.keys().cloned().collect()),
        "set" => Found::Done(storage::set(items, &name, &value)),
        "remove" => Found::Done(items.remove(&name).is_some()),
        _ => {
            items.clear();
            Found::Done(true)
        }
    };
    let origin = host(|h| match h.origin() {
        o if o == "null" => "file".to_string(),
        o => o,
    });
    let found = if kind == "local" {
        act(storage::local().entry(origin).or_default())
    } else {
        host(|h| act(h.session_storage.entry(origin).or_default()))
    };
    match found {
        Found::Value(v) => or_null(v.as_deref()),
        Found::Keys(k) => strings(k, c),
        Found::Done(b) => yes(b),
    }
}

macro_rules! table {
    ($($name:ident: |$a:tt, $c:tt| $body:expr),* $(,)?) => {
        &[$((stringify!($name), |$a: Args, $c: &mut Context| -> JsResult<JsValue> { $body })),*]
    };
}

#[rustfmt::skip]
static TABLE: &[(&str, Native)] = table! {
    // The tree
    kind: |a, _| Ok(JsValue::from(doc(|d| match d.kind(id(a, 0)) {
        Kind::Element(_) => 1,
        Kind::Text(_) => 3,
        Kind::Comment(_) | Kind::Free => 8,
        Kind::Document => 9,
        Kind::Doctype(_) => 10,
        Kind::Fragment => 11,
    }))),
    parent: |a, _| node(doc(|d| d.parent(id(a, 0)))),
    first: |a, _| node(doc(|d| d.first_child(id(a, 0)))),
    last: |a, _| node(doc(|d| d.last_child(id(a, 0)))),
    next: |a, _| node(doc(|d| d.next(id(a, 0)))),
    previous: |a, _| node(doc(|d| d.previous(id(a, 0)))),
    children: |a, c| nodes(&doc(|d| d.children(id(a, 0)).collect::<Vec<_>>()), c),
    defined: |a, _| {
        doc(|d| d.set_state(id(a, 0), core_dom::dom::DEFINED, true));
        nothing()
    },
    pin: |a, _| { doc(|d| d.pin(id(a, 0))); nothing() },
    version: |_, _| Ok(JsValue::from(doc(|d| d.version()) as f64)),
    connected: |a, _| yes(doc(|d| d.is_connected(id(a, 0)))),
    inside: |a, _| yes(doc(|d| d.is_inside(id(a, 0), id(a, 1)))),
    compare: |a, _| Ok(doc(|d| compare(d, id(a, 0), id(a, 1))).into()),
    create: |a, _| {
        let s = text(a, 1);
        node(Some(doc(|d| match number(a, 0) as i32 {
            1 => d.create_element(&s),
            3 => d.create(Kind::Text(s)),
            8 => d.create(Kind::Comment(s)),
            _ => d.create(Kind::Fragment),
        })))
    },
    clone: |a, _| node(Some(host(|h| {
        let old = id(a, 0);
        let new = h.doc().clone_node(old, flag(a, 1));
        // Copies of scripts that ran do not run.
        let d = &h.page.document;
        let from = std::iter::once(old).chain(d.descendants(old));
        let to = std::iter::once(new).chain(d.descendants(new));
        let ran: Vec<Id> = from.zip(to).filter(|(f, _)| h.started.contains(f)).map(|(_, t)| t).collect();
        h.started.extend(ran);
        if h.is_svg(old) {
            h.svg.insert(new);
        }
        new
    }))),
    insert: |a, _| yes(doc(|d| d.insert(id(a, 0), id(a, 1), some_id(a, 2)))),
    detach: |a, _| { doc(|d| d.detach(id(a, 0))); nothing() },
    started: |a, c| { inserted(id(a, 0), c); nothing() },
    customs: |a, c| nodes(&doc(|d| {
        let root = id(a, 0);
        let all = std::iter::once(root).chain(d.all_descendants(root));
        all.filter(|n| d.tag(*n).contains('-')).collect::<Vec<_>>()
    }), c),
    attachShadow: |a, _| node(doc(|d| d.attach_shadow(id(a, 0)))),
    shadow: |a, _| node(doc(|d| d.shadow(id(a, 0)))),
    host: |a, _| node(doc(|d| d.host(id(a, 0)))),
    slot: |a, _| node(doc(|d| d.assigned_slot(id(a, 0)))),
    assigned: |a, c| nodes(&doc(|d| d.assigned(id(a, 0))), c),
    // Where an event goes: each node and the target it sees there.
    path: |a, c| {
        let mut out = Vec::new();
        doc(|d| {
            let mut target = id(a, 0);
            let mut before = target;
            for n in d.path(target) {
                if d.host(before).is_some() && before != n {
                    if !flag(a, 1) && before == d.root_of(id(a, 0)) {
                        break;
                    }
                    // Outside the tree of the target, the host stands for it.
                    let visible = d.root_of(target);
                    if !d.path(n).any(|p| p == visible) {
                        target = n;
                    }
                }
                before = n;
                out.extend([n, target]);
            }
        });
        nodes(&out, c)
    },
    // How the tree with root `b` sees node `a`.
    seen: |a, _| {
        let root = id(a, 1);
        node(doc(|d| {
            let mut n = id(a, 0);
            loop {
                let own = d.root_of(n);
                if own == root {
                    return Some(n);
                }
                n = d.host(own)?;
            }
        }))
    },
    template: |a, _| node(Some(doc(|d| d.template(id(a, 0))))),

    // Text and HTML
    data: |a, _| string(&doc(|d| d.text(id(a, 0)).unwrap_or("").to_string())),
    setData: |a, _| { let s = text(a, 1); doc(|d| d.set_text(id(a, 0), &s)); nothing() },
    text: |a, _| string(&doc(|d| d.text_content(id(a, 0)))),
    innerText: |a, _| string(&doc(|d| inner_text(d, id(a, 0)))),
    setText: |a, _| {
        let s = text(a, 1);
        doc(|d| {
            d.clear(id(a, 0));
            if !s.is_empty() {
                let t = d.create(Kind::Text(s));
                d.append(id(a, 0), t);
            }
            d.touch();
        });
        nothing()
    },
    html: |a, _| string(&doc(|d| if flag(a, 1) { d.outer_html(id(a, 0)) } else { d.inner_html(id(a, 0)) })),
    setHtml: |a, _| {
        let s = text(a, 1);
        host(|h| {
            let root = id(a, 0);
            let tag = if h.is_svg(root) { "svg".into() } else {
                let d = &h.page.document;
                d.tag(d.host(root).unwrap_or(root)).to_string()
            };
            let d = h.doc();
            d.clear(root);
            let f = core_dom::html::parse_fragment(d, &tag, &s);
            h.silence(f);
            h.note_handlers(f);
            h.doc().insert(root, f, None);
            h.doc().recycle(f);
            h.doc().touch();
        });
        nothing()
    },
    parse: |a, _| {
        let (tag, s) = (text(a, 0), text(a, 1));
        node(Some(host(|h| {
            let f = core_dom::html::parse_fragment(h.doc(), &tag, &s);
            h.silence(f);
            h.note_handlers(f);
            f
        })))
    },
    parseDocument: |a, _| {
        let s = text(a, 0);
        node(Some(host(|h| {
            let html = core_dom::html::parse_document(&s);
            let all = html.outer_html(html.find_tag(ROOT, "html").unwrap_or(ROOT));
            let d = h.doc();
            let (f, root) = (d.create(Kind::Fragment), d.create_element("html"));
            d.append(f, root);
            let inside = core_dom::html::parse_fragment(d, "html", &all);
            d.append(root, inside);
            h.silence(f);
            f
        })))
    },
    runnable: |a, _| { host(|h| {
        let d = &h.page.document;
        let scripts: Vec<Id> = d.descendants(id(a, 0)).filter(|n| d.tag(*n) == "script").collect();
        for s in scripts { h.started.remove(&s); }
    }); Ok(a[0].clone()) },
    write: |a, _| { let s = text(a, 0); host(|h| h.written.push_str(&s)); nothing() },
    title: |_, _| string(&host(|h| h.page.title().unwrap_or_default())),

    // Elements
    tag: |a, _| string(&doc(|d| d.tag(id(a, 0)).to_string())),
    svg: |a, _| yes(host(|h| h.is_svg(id(a, 0)))),
    setSvg: |a, _| { host(|h| h.svg.insert(id(a, 0))); nothing() },
    attr: |a, _| { let n = text(a, 1); doc(|d| or_null(d.attr(id(a, 0), &n))) },
    attrs: |a, c| strings(doc(|d| {
        d.element(id(a, 0)).map(|e| e.attrs.keys().cloned().collect::<Vec<String>>()).unwrap_or_default()
    }), c),
    setAttr: |a, _| { let (n, v) = (text(a, 1), text(a, 2)); doc(|d| d.set_attr(id(a, 0), &n, &v)); nothing() },
    removeAttr: |a, _| { let n = text(a, 1); doc(|d| d.remove_attr(id(a, 0), &n)); nothing() },
    hasWord: |a, _| {
        let (n, w) = (text(a, 1), text(a, 2));
        yes(doc(|d| d.attr(id(a, 0), &n).is_some_and(|v| v.split_ascii_whitespace().any(|x| x == w))))
    },
    addressed: |a, c| {
        let n = id(a, 0);
        let image = host(|h| {
            if h.page.document.tag(n) != "img" { return false; }
            let src = h.page.document.attr(n, "src").unwrap_or("").to_string();
            if !src.is_empty() {
                // Starts loading, if it was not.
                let _ = paint::image::natural_size(&src, &h.page.base_url());
                h.images.insert(n, src);
                h.send(Output::ImagesWanted);
            }
            true
        });
        if !image && doc(|d| d.is_connected(n)) { inserted(n, c); }
        nothing()
    },
    ordered: |a, _| { host(|h| if flag(a, 1) { h.ordered.insert(id(a, 0)) } else { h.ordered.remove(&id(a, 0)) }); nothing() },
    imageSize: |a, c| {
        let size = host(|h| {
            let src = h.page.document.attr(id(a, 0), "src")?.to_string();
            paint::image::known_size(&src, &h.page.base_url())
        });
        match size {
            None => numbers(&[0.0, 0.0, 0.0], c),
            Some(s) => { let (w, h) = s.unwrap_or((0, 0)); numbers(&[w as f32, h as f32, 1.0], c) }
        }
    },

    // Searching
    byId: |a, _| { let s = text(a, 0); node(doc(|d| d.by_id(&s))) },
    byTag: |a, c| {
        let t = text(a, 1);
        nodes(&doc(|d| {
            let same = |n: &Id| d.tag(*n) == t || d.tag(*n).eq_ignore_ascii_case(&t);
            d.descendants(id(a, 0)).filter(same).collect::<Vec<_>>()
        }), c)
    },
    query: |a, c| {
        let s = selectors(a, 1)?;
        let first = !flag(a, 2);
        let found = doc(|d| lite_engine::query(d, id(a, 0), &s, first));
        if first { node(found.first().copied()) } else { nodes(&found, c) }
    },
    matches: |a, _| { let s = selectors(a, 1)?; yes(doc(|d| lite_engine::matches(d, id(a, 0), &s))) },
    closest: |a, _| { let s = selectors(a, 1)?; node(doc(|d| lite_engine::closest(d, id(a, 0), &s))) },
    at: |a, _| {
        let (x, y) = (number(a, 0) as f32, number(a, 1) as f32);
        node(host(|h| {
            let on = |hits: &[lite_engine::Hit], y: f32| {
                let found = hits.iter().rev().find(|t| t.rect.contains(x, y));
                found.map(|t| t.uid)
            };
            on(&h.fixed_hits, y).or_else(|| on(&h.hits, y + h.scroll)).and_then(|n| h.element_at(n))
        }))
    },

    // Style and layout
    computed: |a, _| {
        let (n, p) = (text(a, 1), text(a, 2));
        string(&host(|h| h.page.computed_value(id(a, 0), &n, after(&p))))
    },
    supports: |a, _| {
        let n = text(a, 0);
        yes(!["-moz-", "-ms-", "-o-"].iter().any(|v| n.starts_with(v)) && css::supports(&n))
    },
    supportsCondition: |a, _| yes(css::supports(&text(a, 0))),
    media: |a, _| { let q = text(a, 0); yes(host(|h| css::media_matches(&q, h.page.viewport.0, h.page.viewport.1))) },
    sheet: |a, _| {
        let s = text(a, 1);
        host(|h| { h.page.made.insert(id(a, 0), s.into()); h.doc().touch(); });
        nothing()
    },
    adopt: |a, _| {
        let all = text(a, 1);
        let all = all.split(',').filter_map(|s| s.parse().ok()).collect();
        host(|h| { h.page.adopted.insert(id(a, 0), all); h.doc().touch(); });
        nothing()
    },
    setRules: |a, _| { let s = text(a, 1); host(|h| { h.page.added_rules.insert(id(a, 0), s); h.doc().touch(); }); nothing() },
    rect: |a, c| numbers(&host(|h| h.rect(id(a, 0))).unwrap_or_default(), c),
    box: |a, c| numbers(&host(|h| sizes(h, id(a, 0))), c),
    placed: |a, _| yes(host(|h| h.rect(id(a, 0)).is_some())),
    offsetParent: |a, _| node(host(|h| positioned(h, id(a, 0)))),
    setScroll: |a, _| { host(|h| set_scroll(h, id(a, 0), number(a, 1) as f32, number(a, 2) as f32)); nothing() },
    scrollIntoView: |a, _| { let b = text(a, 1); host(|h| scroll_into_view(h, id(a, 0), &b)); nothing() },
    scrollTo: |a, _| { host(|h| {
        let y = (number(a, 0) as f32).max(0.0);
        h.scroll_wanted = Some(y);
    }); nothing() },
    viewport: |_, c| {
        let v = host(|h| [h.page.viewport.0 as f32, h.page.viewport.1 as f32, h.scroll_wanted.unwrap_or(h.scroll)]);
        numbers(&v, c)
    },
    visible: |_, _| yes(host(|h| h.visible)),
    watch: |a, _| { host(|h| { h.watching = flag(a, 0); h.check_watchers |= h.watching; }); nothing() },

    // Forms and focus
    value: |a, _| string(&doc(|d| d.value(id(a, 0)))),
    setValue: |a, _| { let v = text(a, 1); host(|h| {
        let n = id(a, 0);
        h.doc().set_value(n, &v);
        if h.focus == Some(n) { input::put_caret(h, usize::MAX, usize::MAX); }
    }); nothing() },
    checked: |a, _| yes(doc(|d| d.attr(id(a, 0), "checked").is_some())),
    setChecked: |a, _| { doc(|d| d.set_checked(id(a, 0), flag(a, 1))); nothing() },
    form: |a, _| node(doc(|d| d.form_of(id(a, 0)))),
    controls: |a, c| nodes(&doc(|d| d.controls(id(a, 0))), c),
    formEntries: |a, c| {
        let all = host(|h| forms::entries(h.doc(), id(a, 0), some_id(a, 1)));
        let pairs: Vec<JsValue> = all.into_iter().map(|(n, v)| strings([n, v], c)).collect::<JsResult<_>>()?;
        Ok(array(pairs, c))
    },
    reset: |a, _| { doc(|d| d.reset(id(a, 0))); nothing() },
    submit: |a, _| { host(|h| h.tasks.push_back(Task::Submit { form: id(a, 0), by: some_id(a, 1) })); nothing() },
    requestSubmit: |a, c| { forms::request_submit(&mut Js(Some(c)), id(a, 0), some_id(a, 1)); nothing() },
    options: |a, c| nodes(&doc(|d| d.options(id(a, 0))), c),
    selectedIndex: |a, _| Ok(JsValue::from(doc(|d| {
        let chosen = d.selected(id(a, 0));
        d.options(id(a, 0)).iter().position(|o| Some(*o) == chosen).map_or(-1, |i| i as i32)
    }))),
    selectIndex: |a, _| { doc(|d| {
        let option = d.options(id(a, 0)).get(number(a, 1).max(-1.0) as isize as usize).copied();
        d.select(id(a, 0), option);
    }); nothing() },
    focus: |a, c| { input::focus(&mut Js(Some(c)), Some(id(a, 0))); nothing() },
    blur: |a, c| { if host(|h| h.focus == Some(id(a, 0))) { input::focus(&mut Js(Some(c)), None); } nothing() },
    focused: |_, _| node(host(|h| h.focus.filter(|f| h.page.document.is_connected(*f)))),
    click: |a, c| { input::click(&mut Js(Some(c)), id(a, 0), "{\"bubbles\":true,\"cancelable\":true,\"composed\":true,\"detail\":1}", false); nothing() },
    selection: |a, c| {
        let (x, y) = host(|h| {
            let n = id(a, 0);
            let end = h.page.document.value(n).encode_utf16().count();
            h.page.caret.filter(|c| c.uid == n).map_or((end, end), |c| (c.at.min(c.anchor), c.at.max(c.anchor)))
        });
        numbers(&[x as f32, y as f32], c)
    },
    select: |a, _| { host(|h| {
        let (x, y) = (number(a, 1).max(0.0) as usize, number(a, 2).max(0.0) as usize);
        if h.focus == Some(id(a, 0)) {
            h.page.caret = Some(Caret { uid: id(a, 0), at: 0, anchor: 0 });
            input::put_caret(h, y, x);
        }
    }); nothing() },
    selected: |_, _| string(""),

    // Time and network
    now: |_, _| Ok(JsValue::from(host(|h| (h.opened.elapsed().as_secs_f64() * 10_000.0).round() / 10.0))),
    timer: |a, _| Ok(JsValue::from(host(|h| h.add_timer(number(a, 0), flag(a, 1))))),
    clearTimer: |a, _| { let n = number(a, 0) as u32; host(|h| h.timers.retain(|_, t| t.id != n)); nothing() },
    fetch: |a, c| {
        let list = read_list(a, 3, c)?;
        host(|h| {
            let call = request(a, &list, h.address());
            let (id, document, sender) = (number(a, 0) as u32, h.document, h.sender.clone());
            h.pool.run(move || {
                let answer = fetch::call(call).map_err(|e| format!("{e:#}"));
                let _ = sender.send(Input::Fetched { document, id, answer });
            });
        });
        nothing()
    },
    fetchNow: |a, c| {
        let mut args = vec![JsValue::undefined()];
        args.extend_from_slice(a);
        let list = read_list(&args, 3, c)?;
        let call = request(&args, &list, host(|h| h.address()));
        let Ok(r) = fetch::call(call) else { return Ok(JsValue::null()) };
        let pairs: Vec<JsValue> = r.headers.iter().map(|(n, v)| strings([n, v], c)).collect::<JsResult<_>>()?;
        let all = [r.status.into(), JsString::from(r.url.as_str()).into(), array(pairs, c), buffer(&r.body, c)?];
        Ok(array(all, c))
    },
    cookie: |_, _| string(&net::cookies::for_scripts(&host(|h| h.address()))),
    setCookie: |a, _| { net::cookies::set_from_script(&host(|h| h.address()), &text(a, 0)); nothing() },
    storage: |a, c| stored(a, c),
    agent: |_, _| string(net::USER_AGENT),

    // Addresses and history
    address: |_, _| string(&host(|h| h.address())),
    resolve: |a, _| { let s = text(a, 0); string(&host(|h| h.resolve(&s))) },
    resolveAny: |a, _| { let s = text(a, 0); string(&host(|h| h.resolve(&s))) },
    url: |a, c| {
        let (u, base) = (text(a, 0), text(a, 1));
        let parsed = if base.is_empty() { Url::parse(&u) } else { Url::parse(&base).and_then(|b| b.join(&u)) };
        parsed.map_or(Ok(JsValue::null()), |u| parts(&u, c))
    },
    setUrl: |a, c| {
        let v = text(a, 2);
        let Ok(mut u) = Url::parse(&text(a, 0)) else { return Ok(JsValue::null()) };
        let done = match &*text(a, 1) {
            "href" => quirks::set_href(&mut u, &v).is_ok(),
            "protocol" => quirks::set_protocol(&mut u, &v).is_ok(),
            "username" => quirks::set_username(&mut u, &v).is_ok(),
            "password" => quirks::set_password(&mut u, &v).is_ok(),
            "host" => quirks::set_host(&mut u, &v).is_ok(),
            "hostname" => quirks::set_hostname(&mut u, &v).is_ok(),
            "port" => quirks::set_port(&mut u, &v).is_ok(),
            "pathname" => { quirks::set_pathname(&mut u, &v); true }
            "search" => { quirks::set_search(&mut u, &v); true }
            "hash" => { quirks::set_hash(&mut u, &v); true }
            _ => false,
        };
        if done { parts(&u, c) } else { Ok(JsValue::null()) }
    },
    unescape: |a, _| string(&unescape(&text(a, 0))),
    navigate: |a, _| { let u = text(a, 0); host(|h| navigate(h, &u, flag(a, 1))); nothing() },
    open: |a, _| { let u = text(a, 0); host(|h| if net::is_url(&u) { h.send(Output::OpenTab(u)) }); nothing() },
    reload: |_, _| { host(|h| h.tasks.push_back(Task::Reload)); nothing() },
    go: |a, _| { host(|h| h.tasks.push_back(Task::Go(number(a, 0) as i32))); nothing() },
    referrer: |_, _| string(&host(|h| h.referrer.clone())),
    state: |_, _| string(&host(|h| h.history.get(h.at).map_or(String::new(), |e| e.state.clone()))),
    historyLength: |_, _| Ok(JsValue::from(host(|h| h.history.len().max(1)) as f64)),
    pushState: |a, _| { let (u, s) = (text(a, 0), text(a, 1)); yes(host(|h| push_state(h, &u, s, flag(a, 2)))) },
    importMap: |a, c| {
        let list = read_list(a, 0, c)?;
        host(|h| h.imports.extend(list.as_chunks::<2>().0.iter().map(|p| (p[0].clone(), p[1].clone()))));
        nothing()
    },

    // The rest
    listening: |a, _| { let t = text(a, 0); host(|h| if !h.listening.contains(&t) { h.listening.insert(t); }); nothing() },
    current: |_, _| node(host(|h| h.current)),
    log: |a, _| { let s = format!("{}: {}", text(a, 0), text(a, 1)); host(|h| h.send(Output::Console(s))); nothing() },
    dialog: |a, _| or_null(crate::dialog(&text(a, 0), &text(a, 1), &text(a, 2)).as_deref()),
    copy: |a, _| { let s = text(a, 0); host(|h| h.send(Output::Copy(s))); nothing() },
    random: |a, c| {
        let mut b = vec![0; number(a, 0).clamp(0.0, 65536.0) as usize];
        getrandom::fill(&mut b).map_err(|e| JsNativeError::error().with_message(e.to_string()))?;
        buffer(&b, c)
    },
    digest: |a, c| match digest(&text(a, 0), &bytes(a, 1).unwrap_or_default()) {
        Some(d) => buffer(&d, c),
        None => Ok(JsValue::null()),
    },
    encode: |a, c| buffer(text(a, 0).as_bytes(), c),
    decode: |a, _| {
        let b = bytes(a, 0).unwrap_or_default();
        let e = encoding_rs::Encoding::for_label(text(a, 1).trim().as_bytes()).unwrap_or(encoding_rs::UTF_8);
        string(&e.decode(&b).0)
    },
};
