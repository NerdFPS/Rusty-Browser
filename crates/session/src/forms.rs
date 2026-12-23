//! Collecting, checking and sending forms.

use core_dom::document::{Document, Id};
use url::form_urlencoded::Serializer;
use url::Url;

use crate::engine::Js;
use crate::host::{host, Action, Navigation, Task};
use crate::{input, overlay, Output};

fn disabled(d: &Document, id: Id) -> bool {
    let mut around = d.path(id);
    let own = around
        .next()
        .is_some_and(|n| d.attr(n, "disabled").is_some());
    own || around.any(|n| d.tag(n) == "fieldset" && d.attr(n, "disabled").is_some())
}

/// Lower case `type`; `submit` for a button without one.
pub(crate) fn kind(d: &Document, id: Id) -> String {
    let given = d.attr(id, "type").unwrap_or("").trim().to_ascii_lowercase();
    match d.tag(id) {
        "button" if !matches!(&*given, "button" | "reset") => "submit".into(),
        "input" if given.is_empty() => "text".into(),
        "select" | "textarea" => d.tag(id).into(),
        _ => given,
    }
}

/// Names and values that a form sends when `by` is pressed.
pub(crate) fn entries(d: &Document, form: Id, by: Option<Id>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for c in d.controls(form) {
        let kind = kind(d, c);
        let name = d.attr(c, "name").unwrap_or("").to_string();
        if disabled(d, c) || (name.is_empty() && kind != "image") {
            continue;
        }
        match &*kind {
            "submit" | "button" | "reset" if by != Some(c) => {}
            "image" => {
                if by == Some(c) {
                    let dot = if name.is_empty() { "" } else { "." };
                    out.push((format!("{name}{dot}x"), "0".into()));
                    out.push((format!("{name}{dot}y"), "0".into()));
                }
            }
            "checkbox" | "radio" if d.attr(c, "checked").is_none() => {}
            "select" if d.attr(c, "multiple").is_some() => {
                for o in d.options(c) {
                    if d.attr(o, "selected").is_some() {
                        out.push((name.clone(), d.value(o)));
                    }
                }
            }
            "select" => {
                if let Some(o) = d.selected(c) {
                    if d.attr(o, "disabled").is_none() {
                        out.push((name, d.value(o)));
                    }
                }
            }
            // There are no files to send.
            "file" => out.push((name, String::new())),
            _ => out.push((name, d.value(c))),
        }
    }
    out
}

/// What is wrong with a control, if anything.
fn problem(d: &Document, id: Id) -> Option<&'static str> {
    if disabled(d, id) || d.attr(id, "readonly").is_some() {
        return None;
    }
    let (kind, value) = (kind(d, id), d.value(id));
    if d.attr(id, "required").is_some() {
        let missing = match &*kind {
            "checkbox" => d.attr(id, "checked").is_none(),
            "radio" => {
                let (form, name) = (d.form_of(id), d.attr(id, "name"));
                let all = form.map(|f| d.controls(f)).unwrap_or_default();
                !all.into_iter()
                    .any(|r| d.attr(r, "name") == name && d.attr(r, "checked").is_some())
            }
            "hidden" | "submit" | "button" | "reset" => false,
            _ => value.is_empty(),
        };
        if missing {
            return Some(match &*kind {
                "checkbox" => "Marque esta caixa para continuar.",
                "radio" | "select" => "Selecione uma opção.",
                _ => "Preencha este campo.",
            });
        }
    }
    if value.is_empty() {
        return None;
    }
    let number = |name: &str| d.attr(id, name).and_then(|v| v.parse::<f64>().ok());
    match &*kind {
        "email" => {
            let good = value
                .split_once('@')
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('@'));
            (!good || value.contains(' ')).then_some("Digite um e-mail válido.")
        }
        "url" => Url::parse(&value)
            .is_err()
            .then_some("Digite um endereço válido."),
        "number" | "range" => match value.parse::<f64>() {
            Err(_) => Some("Digite um número."),
            Ok(v) if number("min").is_some_and(|m| v < m) => Some("O valor é pequeno demais."),
            Ok(v) if number("max").is_some_and(|m| v > m) => Some("O valor é grande demais."),
            Ok(_) => None,
        },
        "text" | "search" | "tel" | "password" | "textarea" => number("minlength")
            .is_some_and(|n| (value.chars().count() as f64) < n)
            .then_some("O texto é curto demais."),
        _ => None,
    }
}

/// The user, or `form.requestSubmit()`, sends a form.
pub(crate) fn request_submit(js: &mut Js, form: Id, by: Option<Id>) {
    let connected = host(|h| h.page.document.is_connected(form));
    if !connected {
        return;
    }
    let wrong = host(|h| {
        let d = &h.page.document;
        let skip = d.attr(form, "novalidate").is_some()
            || by.is_some_and(|b| d.attr(b, "formnovalidate").is_some());
        let mut all = d.controls(form).into_iter().filter(|_| !skip);
        all.find_map(|c| Some((c, problem(d, c)?)))
    });
    if let Some((control, message)) = wrong {
        if js.fire(Some(control), "invalid", "event", "{\"cancelable\":true}") {
            input::focus(js, Some(control));
            overlay::bubble(control, message);
        }
        return;
    }
    let by_json = by.map_or(String::from("null"), |b| b.to_string());
    let init = format!("{{\"bubbles\":true,\"cancelable\":true,\"submitter\":{by_json}}}");
    if js.fire(Some(form), "submit", "submit", &init) {
        host(|h| h.tasks.push_back(Task::Submit { form, by }));
    }
}

fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

/// Send a form, without asking anyone.
pub(crate) fn submit(js: &mut Js, form: Id, by: Option<Id>) {
    let target = host(|h| {
        let d = &h.page.document;
        if !d.is_connected(form) {
            return None;
        }
        // The button may say something else than the form.
        let setting = |own: &str, name: &str| {
            by.and_then(|b| d.attr(b, own))
                .or_else(|| d.attr(form, name))
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let method = setting("formmethod", "method").to_ascii_lowercase();
        if method == "dialog" {
            let dialog = d.path(form).find(|n| d.tag(*n) == "dialog");
            if let Some(dialog) = dialog {
                h.doc().remove_attr(dialog, "open");
                h.tasks.push_back(Task::Event(dialog, "close"));
            }
            return None;
        }
        let action = setting("formaction", "action");
        let kind = setting("formenctype", "enctype").to_ascii_lowercase();
        let new_tab = setting("formtarget", "target") == "_blank";
        let pairs: Vec<(String, String)> = entries(d, form, by)
            .into_iter()
            .map(|(n, v)| (crlf(&n), crlf(&v)))
            .collect();
        let url = if action.is_empty() {
            h.address()
        } else {
            h.resolve(&action)
        };
        Some((method, kind, new_tab, pairs, url))
    });
    let Some((method, kind, new_tab, pairs, url)) = target else {
        return;
    };
    if let Some(code) = url.strip_prefix("javascript:") {
        return input::run_link(js, code);
    }
    let encoded = || {
        let mut s = Serializer::new(String::new());
        s.extend_pairs(&pairs);
        s.finish()
    };
    let mut to = Navigation::to(url, Action::Push, true);
    if method == "post" {
        to.body = Some(match &*kind {
            "multipart/form-data" => multipart(&pairs),
            "text/plain" => {
                let lines = pairs.iter().map(|(n, v)| format!("{n}={v}\r\n"));
                (lines.collect::<String>().into_bytes(), kind)
            }
            _ => (
                encoded().into_bytes(),
                "application/x-www-form-urlencoded".into(),
            ),
        });
    } else if let Ok(mut u) = Url::parse(&to.url) {
        u.set_query(Some(&encoded()));
        u.set_fragment(None);
        to.url = u.into();
        if new_tab {
            return host(|h| h.send(Output::OpenTab(to.url)));
        }
    }
    host(|h| h.tasks.push_back(Task::Navigate(to)));
}

fn multipart(pairs: &[(String, String)]) -> (Vec<u8>, String) {
    let mut random = [0; 12];
    // Without random numbers the mark is only easier to guess.
    let _ = getrandom::fill(&mut random);
    let mark: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let mark = format!("----LiteFormBoundary{mark}");
    let mut body = String::new();
    for (name, value) in pairs {
        let name = name.replace("\r\n", "%0D%0A").replace('"', "%22");
        body += &format!(
            "--{mark}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        );
    }
    body += &format!("--{mark}--\r\n");
    (
        body.into_bytes(),
        format!("multipart/form-data; boundary={mark}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_dom::document::ROOT;

    #[test]
    fn sends_what_is_filled_in() {
        let d = core_dom::html::parse_document(
            "<form id=f><input name=a value=1><input value=x><input name=b type=checkbox>\
             <input name=c type=checkbox checked><input name=d type=radio value=1>\
             <input name=d type=radio value=2 checked><select name=e><option>u<option selected>v\
             </select><textarea name=g>t</textarea><input name=h disabled value=1>\
             <button name=i value=1>x</button><button id=k name=k value=2>y</button></form>\
             <input name=l value=3 form=f>",
        );
        let form = d.find_tag(ROOT, "form").unwrap();
        let sent = entries(&d, form, d.by_id("k"));
        let sent: Vec<String> = sent.iter().map(|(n, v)| format!("{n}={v}")).collect();
        assert_eq!(sent.join("&"), "a=1&c=on&d=2&e=v&g=t&k=2&l=3");
    }

    #[test]
    fn notices_bad_values() {
        let d = core_dom::html::parse_document(
            "<input required><input type=email value=a><input type=email value=a@b>\
             <input type=number max=3 value=4><input type=number value=4><input required disabled>",
        );
        let all = d.descendants(ROOT).filter(|n| d.tag(*n) == "input");
        let bad: Vec<bool> = all.map(|n| problem(&d, n).is_some()).collect();
        assert_eq!(bad, [true, true, false, true, false, false]);
    }
}
