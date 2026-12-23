//! The JavaScript engine: running scripts and modules, and calling back.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use boa_engine::builtins::promise::{OperationType, Promise};
use boa_engine::context::{ContextBuilder, HostHooks};
use boa_engine::module::{ModuleLoader, ModuleRequest, Referrer};
use boa_engine::object::builtins::JsPromise;
use boa_engine::{
    js_string, Context, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, Module,
    Source,
};
use core_dom::document::Id;
use url::Url;

use crate::host::{host, public, Stage, DEPTH};
use crate::{natives, Input, Output};

/// Iterations of the loops of one call: more than any page needs to be shown.
const MAX_LOOPS: u64 = 50_000_000;
const MAX_CALLS: usize = 1200;
const MAX_STACK: usize = 1 << 20;

/// The engine of the page, if it has scripts.
pub(crate) struct Js<'a>(pub Option<&'a mut Context>);

thread_local! {
    /// Promises that failed and that nobody has asked about yet.
    static REJECTED: RefCell<Vec<JsObject>> = const { RefCell::new(Vec::new()) };
}

struct Hooks;

impl HostHooks for Hooks {
    fn promise_rejection_tracker(
        &self,
        promise: &JsObject<Promise>,
        operation: OperationType,
        _: &mut Context,
    ) {
        let promise = promise.clone().upcast();
        REJECTED.with_borrow_mut(|all| match operation {
            OperationType::Reject => all.push(promise),
            OperationType::Handle => all.retain(|p| !JsObject::equals(p, &promise)),
        });
    }
}

#[derive(Default)]
struct Loader {
    modules: RefCell<HashMap<String, Module>>,
}

/// Where the module called `name` is, for the one at `base`.
fn locate(name: &str, base: &str) -> Option<String> {
    let relative = ["/", "./", "../"].iter().any(|p| name.starts_with(p));
    let own = if relative {
        Url::parse(base).ok()?.join(name).ok()
    } else {
        Url::parse(name).ok()
    };
    let full = own.as_ref().map_or(name, Url::as_str);
    let mapped = host(|h| {
        let exact = h.imports.iter().find(|(n, _)| n == full);
        let mut within: Vec<_> = h
            .imports
            .iter()
            .filter(|(n, _)| n.ends_with('/') && full.starts_with(n.as_str()))
            .collect();
        within.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
        match (exact, within.first()) {
            (Some((_, to)), _) => Some(h.resolve(to)),
            (None, Some((n, to))) => Some(h.resolve(&format!("{to}{}", &full[n.len()..]))),
            _ => None,
        }
    });
    mapped.or(own.map(String::from))
}

impl Loader {
    fn get(&self, url: &str, context: &mut Context) -> JsResult<Module> {
        if let Some(m) = self.modules.borrow().get(url) {
            return Ok(m.clone());
        }
        let page = host(|h| h.page.url.clone());
        let text = load_text(url, &page)
            .ok_or_else(|| JsNativeError::typ().with_message(format!("cannot load {url}")))?;
        let source = Source::from_bytes(&text).with_path(Path::new(url));
        let module = if url
            .split(['?', '#'])
            .next()
            .is_some_and(|u| u.ends_with(".json"))
        {
            let text = JsString::from(text.as_str());
            Module::parse_json(text, context)?
        } else {
            Module::parse(source, None, context)?
        };
        let known = (url.to_string(), module.clone());
        self.modules.borrow_mut().insert(known.0, known.1);
        Ok(module)
    }
}

impl ModuleLoader for Loader {
    async fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let name = request.specifier().to_std_string_lossy();
        let base = match referrer.path() {
            Some(p) => p.to_string_lossy().into_owned(),
            None => host(|h| h.address()),
        };
        let url = locate(&name, &base).ok_or_else(|| {
            JsNativeError::typ().with_message(format!("cannot resolve module \"{name}\""))
        })?;
        self.get(&url, &mut context.borrow_mut())
    }

    fn init_import_meta(
        self: Rc<Self>,
        import_meta: &JsObject,
        module: &Module,
        context: &mut Context,
    ) {
        if let Some(p) = module.path() {
            let url = JsString::from(&*p.to_string_lossy());
            let _ = import_meta.set(js_string!("url"), url, false, context);
        }
    }
}

/// Text of a script or style sheet, from the web or, for a local page, a file.
pub(crate) fn load_text(url: &str, page: &str) -> Option<String> {
    if let Some(bytes) = paint::image::data_url(url) {
        return Some(net::decode(&bytes, None, false));
    }
    if net::is_url(url) {
        // Never without encryption into an encrypted page.
        let secure = url
            .strip_prefix("http://")
            .filter(|rest| page.starts_with("https://") && !rest.starts_with("localhost"));
        let url = secure.map_or(url.to_string(), |rest| format!("https://{rest}"));
        return net::fetch_text(&url, page);
    }
    if net::is_url(page) {
        return None;
    }
    let path = url.strip_prefix("file:///").unwrap_or(url);
    net::read_file(path.split(['?', '#']).next().unwrap_or(path)).ok()
}

pub(crate) fn create() -> JsResult<Context> {
    let mut context = ContextBuilder::new()
        .host_hooks(Rc::new(Hooks))
        .module_loader(Rc::new(Loader::default()))
        .build()?;
    let limits = context.runtime_limits_mut();
    limits.set_loop_iteration_limit(MAX_LOOPS);
    limits.set_recursion_limit(MAX_CALLS);
    limits.set_stack_size_limit(MAX_STACK);
    let functions = natives::object(&mut context);
    let start = context.eval(Source::from_bytes(include_str!("prelude.js")))?;
    let start = start.as_callable().ok_or_else(JsNativeError::typ)?;
    let global = context.global_object();
    let entry = start.call(
        &JsValue::undefined(),
        &[functions.into(), global.into()],
        &mut context,
    )?;
    host(|h| {
        h.entry = entry.as_object();
        h.note_handlers(core_dom::document::ROOT);
    });
    Ok(context)
}

/// Run something of the page; when it is over, what it promised, too.
fn enter<T>(context: &mut Context, f: impl FnOnce(&mut Context) -> T) -> T {
    DEPTH.set(DEPTH.get() + 1);
    let result = f(context);
    if DEPTH.get() == 1 {
        loop {
            if let Err(e) = context.run_jobs() {
                report(context, &e);
            }
            let failed = REJECTED.take();
            if failed.is_empty() {
                break;
            }
            for promise in failed {
                let Ok(p) = JsPromise::from_object(promise.clone()) else {
                    continue;
                };
                if let boa_engine::builtins::promise::PromiseState::Rejected(reason) = p.state() {
                    call(context, "rejected", &[reason, promise.into()]);
                }
            }
        }
    }
    DEPTH.set(DEPTH.get() - 1);
    result
}

/// Call a function that the prelude left for the browser.
fn call(context: &mut Context, name: &str, args: &[JsValue]) -> JsValue {
    let Some(entry) = host(|h| h.entry.clone()) else {
        return JsValue::undefined();
    };
    let result = entry
        .get(JsString::from(name), context)
        .and_then(|f| match f.as_callable() {
            Some(f) => f.call(&JsValue::undefined(), args, context),
            None => Ok(JsValue::undefined()),
        });
    match result {
        Ok(v) => v,
        Err(e) => {
            log(&e.to_string());
            JsValue::undefined()
        }
    }
}

fn log(text: &str) {
    host(|h| h.send(Output::Console(format!("error: {text}"))));
}

/// Tell the page (`window.onerror`) and the console.
fn report(context: &mut Context, error: &JsError) {
    match error.clone().into_opaque(context) {
        Ok(value) => {
            call(context, "error", &[value]);
        }
        // It was stopped: running more would not help.
        Err(e) => log(&e.to_string()),
    }
}

impl Js<'_> {
    pub fn call(&mut self, name: &str, args: &[JsValue]) {
        if let Some(context) = &mut self.0 {
            enter(context, |c| call(c, name, args));
        }
    }

    /// Dispatch an event; `None` is the window. `init`: its properties, as
    /// JSON. Returns whether the default action goes ahead.
    pub fn fire(&mut self, target: Option<Id>, name: &str, kind: &str, init: &str) -> bool {
        let Some(context) = &mut self.0 else {
            return true;
        };
        let wanted = host(|h| {
            h.listening.contains(name) && target.is_none_or(|t| h.page.document.exists(t))
        });
        if !wanted {
            return true;
        }
        let id = target.map_or(-1.0, f64::from);
        let args = [
            JsValue::from(id),
            JsString::from(name).into(),
            JsString::from(kind).into(),
            JsString::from(init).into(),
        ];
        enter(context, |c| call(c, "event", &args)).to_boolean()
    }

    /// Run the text of a script, then what it wrote with `document.write`.
    pub fn run(&mut self, text: &str, url: &str, module: bool, id: Option<Id>) {
        if let Some(context) = &mut self.0 {
            let before = host(|h| {
                if module {
                    h.current.take()
                } else {
                    std::mem::replace(&mut h.current, id)
                }
            });
            enter(context, |c| {
                let source = Source::from_bytes(text).with_path(Path::new(url));
                let result = if module {
                    Module::parse(source, None, c).map(|m| {
                        let _ = m.load_link_evaluate(c);
                    })
                } else {
                    c.eval(source).map(|_| ())
                };
                if let Err(e) = result {
                    report(c, &e);
                }
            });
            self.flush_written(id);
            host(|h| h.current = before);
        }
    }

    /// Put what `document.write` got into the page, after the script.
    pub fn flush_written(&mut self, script: Option<Id>) {
        let scripts = host(|h| {
            let html = std::mem::take(&mut h.written);
            if html.is_empty() {
                return Vec::new();
            }
            let d = h.doc();
            let here = script.filter(|s| d.is_connected(*s));
            let place = here.and_then(|s| Some((d.parent(s)?, d.next(s))));
            let body = d.find_tag(core_dom::document::ROOT, "body");
            let Some((parent, before)) = place.or(body.map(|b| (b, None))) else {
                return Vec::new();
            };
            let tag = d.tag(parent).to_string();
            let fragment = core_dom::html::parse_fragment(d, &tag, &html);
            let scripts: Vec<Id> = d
                .descendants(fragment)
                .filter(|n| d.tag(*n) == "script")
                .collect();
            if here.is_none() && h.stage == Stage::Complete {
                // The page was over: this is another one.
                h.doc().clear(parent);
            }
            h.note_handlers(fragment);
            h.doc().insert(parent, fragment, before);
            scripts
        });
        // External ones hold back the scripts after them.
        for id in scripts.into_iter().rev().filter(|s| has_source(*s)) {
            if let Some(s) = prepare(id) {
                host(|h| h.queue.push_front(s));
            }
        }
        let rest = host(|h| script.and_then(|s| h.page.document.parent(s)));
        if let Some(parent) = rest {
            self.start_scripts(parent);
        }
    }

    /// Run the scripts in a tree that just became part of the page.
    pub fn start_scripts(&mut self, root: Id) {
        let new = host(|h| {
            let d = &h.page.document;
            // During the load, the others are waiting for their turn.
            let all = std::iter::once(root).chain(d.all_descendants(root));
            let new = all.filter(|n| d.tag(*n) == "script" && !h.started.contains(n));
            let new: Vec<Id> = new.collect();
            if new.is_empty() || !d.is_connected(root) {
                return Vec::new();
            }
            new
        });
        for id in new {
            let empty = host(|h| h.page.document.first_child(id).is_none());
            if empty && !has_source(id) {
                continue;
            }
            let Some(s) = prepare(id) else {
                continue;
            };
            if let Some(Some(text)) = &s.text {
                self.run(text, &s.url, s.module, Some(id));
            } else {
                host(|h| {
                    if h.ordered.contains(&id) {
                        h.ordered_queue.push_back(s);
                    } else {
                        h.anytime.push(s);
                    }
                });
            }
        }
    }

    /// Run a script that arrived, and say so to its element.
    pub fn finish(&mut self, script: crate::host::Script) {
        let external = script.text.is_some() && has_source(script.id);
        match script.text.flatten() {
            Some(text) => {
                self.run(&text, &script.url, script.module, Some(script.id));
                if external {
                    self.fire(Some(script.id), "load", "event", "");
                }
            }
            None => {
                self.fire(Some(script.id), "error", "event", "");
            }
        }
    }
}

fn has_source(id: Id) -> bool {
    host(|h| h.page.document.attr(id, "src").is_some())
}

/// Mark a script as started. External ones begin to load. `None` if it is not
/// for us to run.
pub(crate) fn prepare(id: Id) -> Option<crate::host::Script> {
    host(|h| {
        if !h.started.insert(id) {
            return None;
        }
        let d = &h.page.document;
        let kind = d.attr(id, "type").unwrap_or("").trim().to_ascii_lowercase();
        let module = kind == "module";
        let classic = kind.is_empty()
            || (kind.ends_with("javascript") || kind.ends_with("ecmascript"))
                && !kind.contains(' ');
        if kind == "importmap" {
            let text = d.text_content(id);
            h.tasks.push_back(crate::host::Task::ImportMap(text));
            return None;
        }
        if !module && (!classic || d.attr(id, "nomodule").is_some()) {
            return None;
        }
        let Some(src) = d.attr(id, "src") else {
            return Some(crate::host::Script {
                id,
                module,
                url: h.address(),
                text: Some(Some(d.text_content(id))),
                after: None,
            });
        };
        let url = h.resolve(src);
        let (address, page) = (url.clone(), h.page.url.clone());
        let (sender, document) = (h.sender.clone(), h.document);
        h.pool.run(move || {
            let text = load_text(&address, &page);
            let _ = sender.send(Input::Script { document, id, text });
        });
        Some(crate::host::Script {
            id,
            module,
            url: public(&url),
            text: None,
            after: None,
        })
    })
}
