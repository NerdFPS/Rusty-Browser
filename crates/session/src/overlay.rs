//! What the browser itself shows over a page: lists of options, messages and
//! questions. Each is a small page of its own.

use core_dom::document::{Document, Id};
use lite_engine::{Caret, Page, RenderedPage};

use crate::host::host;
use crate::{input, Input, Output};

/// Added to the numbers of the elements of the overlay.
pub(crate) const OVER: Id = 1 << 31;

pub(crate) enum What {
    /// The options of a `<select>`.
    Options(Id),
    Question,
    /// Goes away at the next key or click.
    Bubble,
}

pub(crate) struct Overlay {
    pub what: What,
    pub page: Page,
    pub hover: Option<Id>,
}

const STYLE: &str = "<style>\
    *{box-sizing:border-box;font-family:sans-serif}\
    .o{padding:3px 8px;white-space:nowrap;overflow:hidden;cursor:default}\
    .g{padding:3px 8px;font-weight:bold}\
    .o:hover,.on{background:#1a73e8;color:#fff}\
    .off{color:#999}\
    button{padding:6px 18px;margin-left:8px;border:1px solid #888;border-radius:4px;background:#f3f3f3}\
    </style>";

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

impl Overlay {
    fn new(what: What, html: &str, viewport: (u32, u32)) -> Self {
        Self {
            what,
            page: Page::from_html(&format!("{STYLE}{html}"), "about:blank", viewport),
            hover: None,
        }
    }

    /// Paint it on top of everything.
    pub fn render_into(&mut self, frame: &mut RenderedPage, viewport: (u32, u32)) {
        self.page.viewport = viewport;
        let mut own = self.page.render().fixed;
        frame.fixed.commands.append(&mut own.commands);
        frame.fixed.hits.extend(own.hits.into_iter().map(|mut h| {
            h.uid |= OVER;
            h
        }));
        frame
            .fixed
            .scrollers
            .extend(own.scrollers.into_iter().map(|mut s| {
                s.uid |= OVER;
                s
            }));
    }

    pub fn doc(&self) -> &Document {
        &self.page.document
    }

    pub fn point_at(&mut self, id: Option<Id>) -> bool {
        if self.hover == id {
            return false;
        }
        for (n, on) in [(self.hover, false), (id, true)] {
            if let Some(n) = n.filter(|n| self.page.document.exists(*n)) {
                self.page.document.set_state(n, core_dom::dom::HOVER, on);
            }
        }
        self.hover = id;
        true
    }

    /// The value of `data-i` at or around an element.
    pub fn choice(&self, id: Id) -> Option<&str> {
        let d = self.doc();
        if !d.exists(id) {
            return None;
        }
        let mut around = d.path(id);
        around.find_map(|n| d.attr(n, "data-i"))
    }
}

/// Open the list of a `<select>`.
pub(crate) fn open_options(select: Id) {
    host(|h| {
        let Some([x, y, w, height]) = h.rect(select) else {
            return;
        };
        let d = &h.page.document;
        let chosen = d.selected(select);
        let mut group = None;
        let mut items = String::new();
        let mut chosen_at = 0;
        for (i, o) in d.options(select).into_iter().enumerate() {
            let parent = d.parent(o).filter(|p| d.tag(*p) == "optgroup");
            if parent != group {
                group = parent;
                if let Some(label) = parent.and_then(|p| d.attr(p, "label")) {
                    items += &format!("<div class=g>{}</div>", escape(label));
                }
            }
            if d.attr(o, "hidden").is_some() {
                continue;
            }
            let off = d.attr(o, "disabled").is_some()
                || group.is_some_and(|g| d.attr(g, "disabled").is_some());
            let class = match (off, Some(o) == chosen) {
                (true, _) => "off",
                (_, true) => "o on",
                _ => "o",
            };
            if Some(o) == chosen {
                chosen_at = i;
            }
            let label = d.attr(o, "label").map(str::to_string);
            let text = label.unwrap_or_else(|| d.text_content(o));
            let index = if off {
                String::new()
            } else {
                format!(" data-i={i}")
            };
            items += &format!(
                "<div class=\"{class}\"{index}>{}&nbsp;</div>",
                escape(text.trim())
            );
        }
        let (vw, vh) = (h.page.viewport.0 as f32, h.page.viewport.1 as f32);
        let (below, above) = (vh - y - height - 4.0, y - 4.0);
        let (place, room) = if below >= 200.0 || below >= above {
            (format!("top:{}px", (y + height).round()), below)
        } else {
            (format!("bottom:{}px", (vh - y).round()), above)
        };
        let html = format!(
            "<div id=list style=\"position:fixed;left:{}px;{place};min-width:{}px;max-width:{}px;\
             max-height:{}px;overflow-y:auto;background:#fff;color:#000;border:1px solid #777;\
             font-size:14px;line-height:18px\">{items}</div>",
            x.round(),
            w.round(),
            (vw - x).max(80.0),
            room.clamp(60.0, 400.0),
        );
        let mut o = Overlay::new(What::Options(select), &html, h.page.viewport);
        if let Some(list) = o.doc().by_id("list") {
            let up = chosen_at as f32 * 24.0 - 100.0;
            o.page.offsets.insert(list, (0.0, up.max(0.0)));
        }
        h.overlay = Some(o);
        h.dirty = true;
    });
}

/// Say something about an element, like "fill in this field".
pub(crate) fn bubble(id: Id, message: &str) {
    host(|h| {
        crate::natives::scroll_into_view(h, id, "nearest");
        if let Some(y) = h.scroll_wanted.take() {
            h.scroll = y.min(h.max_scroll());
            h.send(Output::ScrollTo(h.scroll));
        }
        let Some([x, y, _, height]) = h.rect(id) else {
            return;
        };
        let html = format!(
            "<div style=\"position:fixed;left:{}px;top:{}px;max-width:300px;padding:8px 12px;\
             background:#333;color:#fff;border-radius:4px;font-size:13px\">{}</div>",
            x.round(),
            (y + height + 6.0).round(),
            escape(message)
        );
        h.overlay = Some(Overlay::new(What::Bubble, &html, h.page.viewport));
        h.dirty = true;
    });
}

/// `alert`, `confirm` and `prompt`: waits for the user. `None`: cancelled.
pub(crate) fn dialog(kind: &str, message: &str, value: &str) -> Option<String> {
    let inbox = host(|h| {
        let who = h.origin();
        let who = if who == "null" { "Esta página" } else { &who };
        let field = if kind == "prompt" {
            format!(
                "<input id=v value=\"{}\" style=\"width:100%;margin-top:12px;padding:5px\">",
                escape(value)
            )
        } else {
            String::new()
        };
        let cancel = if kind == "alert" {
            ""
        } else {
            "<button data-i=cancel>Cancelar</button>"
        };
        let html = format!(
            "<div style=\"position:fixed;left:0;top:0;right:0;bottom:0;background:rgba(0,0,0,.35)\">\
             <div style=\"width:420px;max-width:90%;margin:60px auto 0;padding:18px;background:#fff;\
             color:#000;border-radius:8px;font-size:14px;line-height:20px\">\
             <b>{} diz:</b><div style=\"margin-top:10px;max-height:300px;overflow:auto;\
             white-space:pre-wrap;overflow-wrap:anywhere\">{}</div>{field}\
             <div style=\"margin-top:18px;text-align:right\">{cancel}\
             <button data-i=ok>OK</button></div></div></div>",
            escape(who),
            escape(&message.chars().take(4000).collect::<String>())
        );
        let mut o = Overlay::new(What::Question, &html, h.page.viewport);
        if let Some(v) = o.doc().by_id("v") {
            let end = value.chars().count();
            o.page.caret = Some(Caret {
                uid: v,
                at: end,
                anchor: 0,
            });
        }
        h.overlay = Some(o);
        std::rc::Rc::clone(&h.inbox)
    });
    let mut answer = None;
    loop {
        let show = host(|h| h.visible && !h.stopped());
        if show {
            host(|h| {
                let frame = h.render();
                h.send(Output::Frame(Box::new(frame)));
            });
        }
        if host(|h| h.stopped()) {
            break;
        }
        let Ok(input) = inbox.recv() else {
            break;
        };
        // `Some(true)` accepts and `Some(false)` cancels.
        let done = host(|h| {
            let o = h.overlay.as_mut()?;
            match input {
                Input::Mouse {
                    what, uid, button, ..
                } => {
                    let uid = uid.filter(|u| u & OVER != 0).map(|u| u & !OVER);
                    o.point_at(uid);
                    let up = matches!(what, crate::Mouse::Up) && button == 0;
                    return uid.filter(|_| up).and_then(|u| Some(o.choice(u)? == "ok"));
                }
                Input::Key(k) if k.down => {
                    match &*k.key {
                        "Enter" => return Some(true),
                        "Escape" => return Some(kind == "alert"),
                        _ => {}
                    }
                    if let Some(c) = o.page.caret {
                        input::edit(&mut o.page, c.uid, &k);
                    }
                }
                Input::Key(_) => {}
                Input::Paste(text) => {
                    if let Some(c) = o.page.caret {
                        input::insert(&mut o.page, c.uid, &text);
                    }
                }
                Input::Resize(w, height) => h.page.viewport = (w, height),
                Input::Visible(on) => h.visible = on,
                other => h.stash.push_back(other),
            }
            None
        });
        if let Some(yes) = done {
            answer = host(|h| {
                let o = h.overlay.as_ref()?;
                let field = o.doc().by_id("v");
                yes.then(|| field.map_or(String::new(), |v| o.doc().value(v)))
            });
            break;
        }
    }
    host(|h| {
        h.overlay = None;
        h.dirty = true;
    });
    answer
}
