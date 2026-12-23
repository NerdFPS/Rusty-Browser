//! CSS: stylesheets, selectors and values.
//!
//! Started from Falco (MIT, github.com/poxk/Falco), file: src/css/mod.rs; the
//! parser and the matching were rewritten.

mod color;
pub mod pseudo;
mod selector;
mod value;

pub use color::{parse_color, Color};
pub use selector::{
    matches, parse_selectors, Combinator, ElementLike, PseudoElement, Selector, Simple,
};
pub use value::{parse_value, resolve_px, split_words, Calc, Linear, Unit, Value};

pub(crate) use selector::split_commas;
pub(crate) use value::unquote;

use core_dom::dom::HOVER;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// Rules of all sheets of a page, in order.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// Parsed @keyframes rules, keyed by animation name.
    pub keyframes: HashMap<String, KeyframesRule>,
    /// Names of the cascade layers, weakest first.
    layers: Vec<String>,
    index: Index,
    /// Elements whose look, or that of others, changes under the pointer.
    hover: Vec<Vec<Simple>>,
    /// Rules about the shadow host, about what is in slots, and about parts of
    /// other shadow trees.
    host: Vec<(u32, u32)>,
    slotted: Vec<(u32, u32)>,
    parts: Vec<(u32, u32)>,
}

/// The sheet of the document and those of each shadow tree.
#[derive(Debug, Clone, Default)]
pub struct Sheets {
    pub document: Arc<Stylesheet>,
    /// By uid of the host.
    pub shadows: HashMap<u32, Arc<Stylesheet>>,
}

impl From<Stylesheet> for Sheets {
    fn from(sheet: Stylesheet) -> Self {
        Self {
            document: Arc::new(sheet),
            shadows: HashMap::new(),
        }
    }
}

impl Sheets {
    pub fn of(&self, scope: u32) -> Option<&Stylesheet> {
        match scope {
            0 => Some(&self.document),
            host => self.shadows.get(&host).map(|s| &**s),
        }
    }

    /// Declarations for an element or one of its pseudo-elements, weakest
    /// first; the important ones are apart.
    pub fn declarations<E: ElementLike>(
        &self,
        e: E,
        pseudo: Option<PseudoElement>,
    ) -> [Vec<&Declaration>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        let mut inner_important = Vec::new();
        let mut found = Vec::new();
        // Rules inside a shadow tree yield to those outside it, except when
        // they are important.
        let own = self.of(e.scope());
        let shadow = e.shadow().and_then(|s| self.of(s));
        if let Some(sheet) = shadow.filter(|s| !s.host.is_empty()) {
            sheet.about_host(e, pseudo, &mut found);
            sheet.collect(&mut found, &mut out[0], &mut inner_important);
        }
        let mut slot = e.slot();
        while let Some(s) = slot {
            if let Some(sheet) = self.of(s.scope()).filter(|s| !s.slotted.is_empty()) {
                sheet.about_inner(&sheet.slotted, s, e, pseudo, &mut found);
                sheet.collect(&mut found, &mut out[0], &mut inner_important);
            }
            slot = s.slot();
        }
        let [normal, important] = &mut out;
        if let Some(sheet) = own {
            sheet.matching(e, pseudo, &mut found);
            sheet.collect(&mut found, normal, important);
        }
        if e.scope() != 0 && e.attr("part").is_some() {
            let top = std::iter::successors(Some(e), E::parent).last();
            if let Some(host) = top.and_then(|t| t.host()) {
                if let Some(sheet) = self.of(host.scope()).filter(|s| !s.parts.is_empty()) {
                    sheet.about_inner(&sheet.parts, host, e, pseudo, &mut found);
                    sheet.collect(&mut found, normal, important);
                }
            }
        }
        important.extend(inner_important);
        out
    }

    /// Does entering or leaving `e` with the pointer change any style?
    pub fn reacts_to_hover<E: ElementLike>(&self, e: E) -> bool {
        let own = self.of(e.scope());
        own.is_some_and(|s| s.reacts_to_hover(e))
            || e.shadow()
                .and_then(|s| self.of(s))
                .is_some_and(|s| s.hover.iter().any(|c| selector::compound_on_host(c, e)))
    }
}

/// A parsed @keyframes rule.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframesRule {
    pub name: String,
    /// Keyframe stops (0%, 50%, 100%, etc.) with their declarations.
    pub stops: Vec<KeyframeStop>,
}

/// A single keyframe stop (e.g. "50%" or "from" or "to").
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeStop {
    /// 0.0 = 0%/from, 1.0 = 100%/to.
    pub position: f32,
    pub declarations: Vec<Declaration>,
}

/// Layer of the rules outside every `@layer`: stronger than all of them.
const UNLAYERED: u16 = u16::MAX;

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    pub layer: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    pub property: String,
    pub value: Value,
    pub important: bool,
}

/// Rules by the most selective part of their subject, so that an element is
/// only compared with the few that may apply to it.
#[derive(Debug, Clone, Default)]
struct Index {
    ids: HashMap<String, Vec<(u32, u32)>>,
    classes: HashMap<String, Vec<(u32, u32)>>,
    tags: HashMap<String, Vec<(u32, u32)>>,
    others: Vec<(u32, u32)>,
}

/// Strength of a matched rule: layer, specificity, order.
pub type Priority = (u16, u32, u32);

impl Stylesheet {
    /// Add the rules of one sheet, for a viewport of this size.
    pub fn add(&mut self, src: &str, width: u32, height: u32) {
        let src = strip_comments(src);
        let media = Media {
            width: width as f32,
            height: height as f32,
        };
        self.rules_of(&src, None, "", &media, 0);
    }

    fn at(&self, (r, s): (u32, u32)) -> (Priority, &Selector) {
        let rule = &self.rules[r as usize];
        let s = &rule.selectors[s as usize];
        ((rule.layer, s.specificity, r), s)
    }

    /// Rules for the host of the shadow tree that this sheet is in.
    fn about_host<E: ElementLike>(
        &self,
        e: E,
        pseudo: Option<PseudoElement>,
        out: &mut Vec<(Priority, u32)>,
    ) {
        out.clear();
        for at in &self.host {
            let (priority, s) = self.at(*at);
            if s.pseudo == pseudo
                && s.ancestors.is_empty()
                && selector::compound_on_host(&s.subject, e)
            {
                out.push((priority, at.0));
            }
        }
        strongest(out);
    }

    /// `::slotted()` and `::part()`: rules for `e`, by way of `outer`.
    fn about_inner<E: ElementLike>(
        &self,
        list: &[(u32, u32)],
        outer: E,
        e: E,
        pseudo: Option<PseudoElement>,
        out: &mut Vec<(Priority, u32)>,
    ) {
        out.clear();
        for at in list.iter().filter(|_| pseudo.is_none()) {
            let (priority, s) = self.at(*at);
            if s.inner.iter().any(|i| selector::matches(i, e)) && selector::matches(s, outer) {
                out.push((priority, at.0));
            }
        }
        strongest(out);
    }

    /// Declarations of the rules found, weakest first.
    fn collect<'a>(
        &'a self,
        found: &mut [(Priority, u32)],
        normal: &mut Vec<&'a Declaration>,
        important: &mut Vec<&'a Declaration>,
    ) {
        let rules = |important| {
            move |(_, r): &(Priority, u32)| {
                let all = self.rules[*r as usize].declarations.iter();
                all.filter(move |d| d.important == important)
            }
        };
        found.sort_unstable_by_key(|(p, _)| *p);
        normal.extend(found.iter().flat_map(rules(false)));
        // Layers in the opposite order: the first one has the last word.
        found.sort_by_key(|((layer, s, o), _)| (std::cmp::Reverse(*layer), *s, *o));
        important.extend(found.iter().flat_map(rules(true)));
    }

    /// Rules for an element (or one of its pseudo-elements), in no order.
    pub fn matching<E: ElementLike>(
        &self,
        e: E,
        pseudo: Option<PseudoElement>,
        out: &mut Vec<(Priority, u32)>,
    ) {
        out.clear();
        let mut try_all = |candidates: &[(u32, u32)]| {
            for &(r, s) in candidates {
                let rule = &self.rules[r as usize];
                let s = &rule.selectors[s as usize];
                if s.pseudo == pseudo && selector::matches(s, e) {
                    out.push(((rule.layer, s.specificity, r), r));
                }
            }
        };
        if let Some(c) = e.attr("id").and_then(|id| self.index.ids.get(id)) {
            try_all(c);
        }
        for class in e.attr("class").unwrap_or("").split_ascii_whitespace() {
            if let Some(c) = self.index.classes.get(class) {
                try_all(c);
            }
        }
        if let Some(c) = self.index.tags.get(e.tag()) {
            try_all(c);
        }
        try_all(&self.index.others);
        strongest(out);
    }

    /// Does entering or leaving `e` with the pointer change any style?
    pub fn reacts_to_hover<E: ElementLike>(&self, e: E) -> bool {
        self.hover
            .iter()
            .any(|c| selector::matches(&bare(c.clone()), e))
    }

    fn push(&mut self, selectors: Vec<Selector>, declarations: Vec<Declaration>, layer: u16) {
        if declarations.is_empty() {
            return;
        }
        let r = self.rules.len() as u32;
        for (s, selector) in selectors.iter().enumerate() {
            let at = (r, s as u32);
            let special = match selector.pseudo {
                Some(PseudoElement::Slotted) => Some(&mut self.slotted),
                Some(PseudoElement::Part) => Some(&mut self.parts),
                _ if selector::mentions_host(&selector.subject) => Some(&mut self.host),
                _ => None,
            };
            if let Some(list) = special {
                list.push(at);
                self.note_hover(selector);
                continue;
            }
            let mut best = None;
            for simple in &selector.subject {
                let rank = match simple {
                    Simple::Id(_) => 3,
                    Simple::Class(_) => 2,
                    Simple::Tag(_) => 1,
                    _ => continue,
                };
                if best.is_none_or(|(b, _)| rank > b) {
                    best = Some((rank, simple));
                }
            }
            match best.map(|(_, s)| s) {
                Some(Simple::Id(n)) => self.index.ids.entry(n.clone()).or_default().push(at),
                Some(Simple::Class(n)) => {
                    self.index.classes.entry(n.clone()).or_default().push(at);
                }
                Some(Simple::Tag(n)) => self.index.tags.entry(n.clone()).or_default().push(at),
                _ => self.index.others.push(at),
            }
            self.note_hover(selector);
        }
        self.rules.push(Rule {
            selectors,
            declarations,
            layer,
        });
    }

    fn note_hover(&mut self, selector: &Selector) {
        let compounds = selector.ancestors.iter().map(|(_, c)| c);
        for c in compounds.chain([&selector.subject]) {
            if c.iter().any(mentions_hover) {
                let rest: Vec<_> = c
                    .iter()
                    .filter_map(|s| match s {
                        Simple::Host(_) => Some(Simple::Host(Vec::new())),
                        s => (!mentions_hover(s)).then(|| s.clone()),
                    })
                    .collect();
                if !self.hover.contains(&rest) {
                    self.hover.push(rest);
                }
            }
        }
    }

    fn layer(&mut self, name: &str) -> u16 {
        let i = self.layers.iter().position(|l| l == name);
        i.unwrap_or_else(|| {
            self.layers.push(name.to_string());
            self.layers.len() - 1
        })
        .min(usize::from(UNLAYERED) - 1) as u16
    }

    /// Read rules (`parent` is `None`), or the body of a style rule or of an
    /// at-rule inside it. Returns the declarations found directly in it.
    fn rules_of(
        &mut self,
        src: &str,
        parent: Option<&str>,
        layer: &str,
        media: &Media,
        depth: u32,
    ) -> Vec<Declaration> {
        let mut own = Vec::new();
        if depth > MAX_DEPTH {
            return own;
        }
        let layer_index = if layer.is_empty() {
            UNLAYERED
        } else {
            self.layer(layer)
        };
        let mut rest = src;
        while let Some((prelude, body, after)) = next_statement(rest, parent.is_some()) {
            rest = after;
            let prelude = prelude.trim();
            let Some(body) = body else {
                if let Some(names) = prelude.strip_prefix("@layer") {
                    for name in names.split(',') {
                        self.layer(&nested_layer(layer, name.trim()));
                    }
                } else if parent.is_some() {
                    own.extend(declaration(prelude));
                }
                continue;
            };
            if let Some(at) = prelude.strip_prefix('@') {
                let (name, condition) = at
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                    .map_or((at, ""), |i| at.split_at(i));
                let condition = condition.trim();
                let mut inner_layer = Cow::Borrowed(layer);
                let applies = match name.to_ascii_lowercase().as_str() {
                    "media" => media.matches(condition),
                    "container" => {
                        // The size of the container is unknown: the viewport is close.
                        let at = condition.find('(').unwrap_or(condition.len());
                        media.matches(&condition[at..])
                    }
                    "supports" => supports(condition),
                    "layer" => {
                        let name = if condition.is_empty() {
                            format!("\u{1}{}", self.layers.len())
                        } else {
                            condition.to_string()
                        };
                        inner_layer = Cow::Owned(nested_layer(layer, &name));
                        true
                    }
                    "scope" | "starting-style" => false,
                    "keyframes" | "-webkit-keyframes" => {
                        let k = keyframes(condition, body);
                        self.keyframes.insert(k.name.clone(), k);
                        false
                    }
                    _ => false,
                };
                if applies {
                    let inner = self.rules_of(body, parent, &inner_layer, media, depth + 1);
                    if let Some(p) = parent {
                        if let Some(s) = parse_selectors(p) {
                            self.push(s, inner, layer_index);
                        }
                    }
                }
                continue;
            }
            let selector: Cow<str> = match parent {
                None => prelude.into(),
                Some(p) => nested_selector(p, prelude).into(),
            };
            if selector.len() > MAX_SELECTOR {
                continue;
            }
            let at = self.rules.len();
            let declarations = self.rules_of(body, Some(&selector), layer, media, depth + 1);
            if let Some(s) = parse_selectors(&selector) {
                if at == self.rules.len() {
                    self.push(s, declarations, layer_index);
                } else {
                    // Nested rules come after, and win when equally specific.
                    let nested = self.rules.split_off(at);
                    self.reindex_from(at);
                    self.push(s, declarations, layer_index);
                    for r in nested {
                        self.push(r.selectors, r.declarations, r.layer);
                    }
                }
            }
        }
        own
    }

    fn reindex_from(&mut self, at: usize) {
        let i = &mut self.index;
        let lists = i.ids.values_mut().chain(i.classes.values_mut());
        let special = [
            &mut i.others,
            &mut self.host,
            &mut self.slotted,
            &mut self.parts,
        ];
        for list in lists.chain(i.tags.values_mut()).chain(special) {
            // In order: only the end can be affected.
            while list.last().is_some_and(|(r, _)| *r as usize >= at) {
                list.pop();
            }
        }
    }
}

/// How deep rules may nest, and the longest selector: page-controlled.
const MAX_DEPTH: u32 = 32;
const MAX_SELECTOR: usize = 64 * 1024;

/// Several selectors of one rule may match: the strongest counts.
fn strongest(out: &mut Vec<(Priority, u32)>) {
    out.sort_unstable_by_key(|(p, r)| (*r, *p));
    out.dedup_by(|later, kept| {
        let same = later.1 == kept.1;
        if same {
            kept.0 = later.0;
        }
        same
    });
}

fn bare(subject: Vec<Simple>) -> Selector {
    Selector {
        subject,
        ancestors: Vec::new(),
        pseudo: None,
        inner: Vec::new(),
        specificity: 0,
    }
}

fn mentions_hover(s: &Simple) -> bool {
    let any = |l: &[Selector]| l.iter().any(|s| s.subject.iter().any(mentions_hover));
    match s {
        Simple::State(bits) => bits & HOVER != 0,
        Simple::Is(l) | Simple::Where(l) | Simple::Not(l) => any(l),
        Simple::Host(l) | Simple::HostContext(l) => any(l),
        Simple::Has(l) => l.iter().any(|(_, s)| s.subject.iter().any(mentions_hover)),
        _ => false,
    }
}

fn nested_layer(outer: &str, name: &str) -> String {
    if outer.is_empty() {
        name.to_string()
    } else {
        format!("{outer}.{name}")
    }
}

fn nested_selector(parent: &str, own: &str) -> String {
    let parent = format!(":is({parent})");
    split_commas(own)
        .into_iter()
        .map(|s| {
            if s.contains('&') {
                s.replace('&', &parent)
            } else {
                format!("{parent} {s}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Parse one stylesheet for the default viewport.
pub fn parse(src: &str) -> Stylesheet {
    parse_with_viewport(src, 1200, 800)
}

/// Parse one stylesheet; `@media` rules are kept only if they apply to a
/// viewport of this size.
pub fn parse_with_viewport(src: &str, viewport_width: u32, viewport_height: u32) -> Stylesheet {
    let mut sheet = Stylesheet::default();
    sheet.add(src, viewport_width, viewport_height);
    sheet
}

/// Declarations of a `style` attribute.
pub fn parse_declarations(src: &str) -> Vec<Declaration> {
    let src = strip_comments(src);
    let mut out = Vec::new();
    let mut rest: &str = &src;
    while let Some((text, body, after)) = next_statement(rest, true) {
        rest = after;
        if body.is_none() {
            out.extend(declaration(text));
        }
    }
    out
}

/// Addresses of the `@import` rules at the start of a sheet that apply to
/// this viewport.
pub fn imports(src: &str, width: u32, height: u32) -> Vec<String> {
    let src = strip_comments(src);
    let media = Media {
        width: width as f32,
        height: height as f32,
    };
    let mut out = Vec::new();
    let mut rest: &str = &src;
    while let Some((text, None, after)) = next_statement(rest, false) {
        rest = after;
        let text = text.trim();
        let Some(import) = text.strip_prefix("@import") else {
            if text.starts_with("@charset") || text.starts_with("@layer") {
                continue;
            }
            break;
        };
        let words = split_words(import.trim());
        // `url(a/b)` is one word; an unquoted slash cannot appear elsewhere.
        let Some(first) = words.first() else {
            continue;
        };
        let url = match parse_value(first) {
            Value::Function(name, url) if name == "url" => url,
            Value::String(url) => url,
            _ => continue,
        };
        let condition: Vec<&str> = words[1..]
            .iter()
            .filter(|w| !w.starts_with("layer") && !w.starts_with("supports"))
            .copied()
            .collect();
        if media.matches(&condition.join(" ")) {
            out.push(url);
        }
    }
    out
}

/// Replace comments by a space.
fn strip_comments(src: &str) -> Cow<'_, str> {
    if !src.contains("/*") {
        return src.into();
    }
    let mut out = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let (mut i, mut start) = (0, 0);
    let mut quote = None;
    while i < bytes.len() {
        match (quote, bytes[i]) {
            (_, b'\\') => i += 1,
            (Some(q), c) if c == q || c == b'\n' => quote = None,
            (Some(_), _) => {}
            (None, c @ (b'"' | b'\'')) => quote = Some(c),
            (None, b'/') if bytes.get(i + 1) == Some(&b'*') => {
                out.push_str(&src[start..i]);
                out.push(' ');
                i = src[i + 2..].find("*/").map_or(src.len(), |n| i + 2 + n + 2);
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out.push_str(src.get(start..).unwrap_or(""));
    out.into()
}

/// Next statement: what comes before its block or its `;`, the block, and the
/// rest. `in_block`: declarations are expected, so a `;` ends anything.
fn next_statement(src: &str, in_block: bool) -> Option<(&str, Option<&str>, &str)> {
    let src = src.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, ';' | '}') || c == '\u{FEFF}'
    });
    let src = src
        .strip_prefix("<!--")
        .or_else(|| src.strip_prefix("-->"))
        .unwrap_or(src);
    if src.is_empty() {
        return None;
    }
    let at_rule = src.trim_start().starts_with('@');
    let bytes = src.as_bytes();
    let mut quote = None;
    let mut parens = 0i32;
    let mut open = None;
    let mut braces = 0;
    let mut i = 0;
    while i < bytes.len() {
        match (quote, bytes[i]) {
            (_, b'\\') => i += 1,
            (Some(q), c) if c == q || c == b'\n' => quote = None,
            (Some(_), _) => {}
            (None, c @ (b'"' | b'\'')) => quote = Some(c),
            (None, b'(') => {
                // The text of an unquoted `url()` is not CSS.
                let raw = src[..i].to_ascii_lowercase().ends_with("url")
                    && !src[i + 1..].trim_start().starts_with(['"', '\'']);
                match src[i..].find(')').filter(|_| raw) {
                    Some(n) => i += n,
                    None => parens += 1,
                }
            }
            (None, b')') => parens -= 1,
            (None, b'{') => {
                braces += 1;
                if open.is_none() {
                    open = Some(i);
                }
                parens = 0;
            }
            (None, b'}') => {
                parens = 0;
                braces -= 1;
                match open {
                    Some(o) if braces <= 0 => {
                        return Some((&src[..o], Some(&src[o + 1..i]), &src[i + 1..]));
                    }
                    Some(_) => {}
                    None => return Some((&src[..i], None, &src[i + 1..])),
                }
            }
            (None, b';') if open.is_none() && parens <= 0 && (in_block || at_rule) => {
                return Some((&src[..i], None, &src[i + 1..]));
            }
            _ => {}
        }
        i += 1;
    }
    // Unfinished: everything still open is closed by the end of the sheet.
    Some(match open {
        Some(o) => (&src[..o], Some(&src[o + 1..]), ""),
        None => (src, None, ""),
    })
}

fn declaration(text: &str) -> Option<Declaration> {
    let (property, value) = text.split_once(':')?;
    let property = property.trim();
    if property.is_empty() || property.contains(|c: char| c.is_whitespace() || c == '{') {
        return None;
    }
    let mut value = value.trim();
    let mut important = false;
    if let Some((v, bang)) = value.rsplit_once('!') {
        if bang.trim().eq_ignore_ascii_case("important") {
            (value, important) = (v.trim(), true);
        }
    }
    let custom = property.starts_with("--");
    Some(Declaration {
        property: if custom {
            property.to_string() // Names of variables are case-sensitive.
        } else {
            property.to_ascii_lowercase()
        },
        value: if custom {
            Value::Var(value.to_string())
        } else {
            parse_value(value)
        },
        important,
    })
}

fn keyframes(name: &str, body: &str) -> KeyframesRule {
    let mut stops = Vec::new();
    let mut rest = body;
    while let Some((positions, body, after)) = next_statement(rest, false) {
        rest = after;
        let declarations = parse_declarations(body.unwrap_or(""));
        for p in positions.split(',') {
            let position = match p.trim() {
                "from" => 0.0,
                "to" => 1.0,
                p => match p.trim_end_matches('%').parse::<f32>() {
                    Ok(p) => p / 100.0,
                    Err(_) => continue,
                },
            };
            stops.push(KeyframeStop {
                position,
                declarations: declarations.clone(),
            });
        }
    }
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    KeyframesRule {
        name: unquote(name.trim()),
        stops,
    }
}

/// `@supports`: what is asked for is assumed to work, except what pages use
/// to offer a fallback to browsers without it.
/// Whether `@supports` with this condition applies.
pub fn supports(condition: &str) -> bool {
    let c = condition.trim().to_ascii_lowercase();
    if let Some(rest) = c.strip_prefix("not") {
        return !supports(rest);
    }
    ![
        "backdrop-filter",
        "-webkit-hyphens",
        "-moz-",
        "-ms-",
        "animation-timeline",
        "font-variation-settings",
        "subgrid",
        "masonry",
        "-webkit-touch-callout",
        "anchor-name",
    ]
    .iter()
    .any(|missing| c.contains(missing))
}

struct Media {
    width: f32,
    height: f32,
}

/// Does a media query list apply to a viewport of this size?
pub fn media_matches(query: &str, width: u32, height: u32) -> bool {
    Media {
        width: width as f32,
        height: height as f32,
    }
    .matches(query)
}

impl Media {
    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_ascii_lowercase();
        query.is_empty() || split_commas(&query).into_iter().any(|q| self.query(q, 0))
    }

    fn query(&self, q: &str, depth: u32) -> bool {
        let q = q.trim();
        if depth > MAX_DEPTH {
            return false;
        }
        if let Some(rest) = q.strip_prefix("only ") {
            return self.query(rest, depth + 1);
        }
        if let Some(rest) = q.strip_prefix("not").filter(|r| r.starts_with([' ', '('])) {
            return !self.query(rest, depth + 1);
        }
        let words = split_words(q);
        if words.len() > 1 {
            if words.contains(&"or") {
                return words
                    .split(|w| *w == "or")
                    .any(|part| self.query(&part.join(" "), depth + 1));
            }
            let mut all = words.split(|w| *w == "and");
            return all.all(|part| match part {
                [one] => self.query(one, depth + 1),
                _ => part.first() == Some(&"not") && self.query(&part.join(" "), depth + 1),
            });
        }
        match q.strip_prefix('(').and_then(|q| q.strip_suffix(')')) {
            Some(inner) if inner.trim_start().starts_with(['(', 'n']) && inner.contains('(') => {
                self.query(inner, depth + 1)
            }
            Some(feature) => self.feature(feature.trim()),
            None => matches!(q, "all" | "screen"),
        }
    }

    fn feature(&self, f: &str) -> bool {
        if f.contains(['<', '>']) {
            return self.range(f);
        }
        let (name, value) = match f.split_once(':') {
            Some((n, v)) => (n.trim(), Some(v.trim())),
            None if f.contains('=') => return self.range(f),
            None => (f, None),
        };
        let (limit, name) = match name.split_once('-') {
            Some((l @ ("min" | "max"), rest)) => (l, rest),
            _ => ("", name),
        };
        let compare = |have: f32| match value.map(media_length) {
            None => have > 0.0,
            Some(None) => false,
            Some(Some(v)) => match limit {
                "min" => have >= v,
                "max" => have <= v,
                _ => (have - v).abs() < 0.01,
            },
        };
        match name {
            "width" | "device-width" | "inline-size" => compare(self.width),
            "height" | "device-height" | "block-size" => compare(self.height),
            "resolution" | "device-pixel-ratio" | "-webkit-device-pixel-ratio" => compare(1.0),
            "aspect-ratio" => compare(self.width / self.height.max(1.0)),
            "color" => compare(8.0),
            "orientation" => {
                let portrait = self.height >= self.width;
                value == Some(if portrait { "portrait" } else { "landscape" })
            }
            "hover" | "any-hover" => value.is_none_or(|v| v == "hover"),
            "pointer" | "any-pointer" => value.is_none_or(|v| v == "fine"),
            "prefers-color-scheme" => value == Some("light"),
            // Nothing moves here: pages may as well know.
            "prefers-reduced-motion" => value.is_none_or(|v| v == "reduce"),
            "prefers-contrast"
            | "prefers-reduced-transparency"
            | "prefers-reduced-data"
            | "forced-colors"
            | "inverted-colors" => {
                matches!(value, Some("no-preference" | "none"))
            }
            "scripting" => value.is_none_or(|v| v == "enabled"),
            "update" => value.is_none_or(|v| v == "fast"),
            "display-mode" => value == Some("browser"),
            _ => false,
        }
    }

    /// `width >= 600px`, `400px <= width < 900px`.
    fn range(&self, f: &str) -> bool {
        let mut terms = Vec::new();
        let mut operators = Vec::new();
        let mut rest = f;
        while let Some(i) = rest.find(['<', '>', '=']) {
            terms.push(rest[..i].trim());
            let n = if rest[i + 1..].starts_with('=') { 2 } else { 1 };
            operators.push(&rest[i..i + n]);
            rest = &rest[i + n..];
        }
        terms.push(rest.trim());
        let value = |t: &str| match t {
            "width" | "inline-size" => Some(self.width),
            "height" | "block-size" => Some(self.height),
            t => media_length(t),
        };
        operators.iter().enumerate().all(|(i, op)| {
            let (Some(a), Some(b)) = (value(terms[i]), value(terms[i + 1])) else {
                return false;
            };
            match *op {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                ">=" => a >= b,
                _ => (a - b).abs() < 0.01,
            }
        })
    }
}

/// Lengths in media queries: `em` and `rem` are always 16px. Also ratios and
/// resolutions.
fn media_length(v: &str) -> Option<f32> {
    if let Some((a, b)) = v.split_once('/') {
        return Some(a.trim().parse::<f32>().ok()? / b.trim().parse::<f32>().ok()?);
    }
    for (suffix, unit) in [("dppx", 1.0), ("dpi", 1.0 / 96.0), ("x", 1.0)] {
        let number = v.strip_suffix(suffix).and_then(|n| n.parse::<f32>().ok());
        if let Some(n) = number {
            return Some(n * unit);
        }
    }
    match parse_value(v) {
        Value::Length(n, Unit::Px) | Value::Number(n) => Some(n),
        Value::Length(n, _) => Some(n * 16.0),
        Value::Calc(c) => c.resolve(16.0).constant(),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
