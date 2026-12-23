//! Selectors: parsing, specificity and matching.
//!
//! Matching works on any tree that implements [`ElementLike`]: the style
//! build walks the parsed document, scripts walk the live one.

use super::pseudo::{matches_nth, parse_nth};
use core_dom::dom::{DEFINED, FOCUS, FOCUS_WITHIN, HOVER};

/// An element and its place among other elements.
pub trait ElementLike: Copy + PartialEq {
    fn tag(&self) -> &str;
    fn attr(&self, name: &str) -> Option<&str>;
    fn parent(&self) -> Option<Self>;
    fn previous(&self) -> Option<Self>;
    fn next(&self) -> Option<Self>;
    fn first_child(&self) -> Option<Self>;
    /// No element and no text inside.
    fn is_empty(&self) -> bool;
    /// See [`core_dom::dom::ElementData::state`].
    fn state(&self) -> u8 {
        0
    }
    /// For what is directly in a shadow root, the element that has it.
    fn host(&self) -> Option<Self> {
        None
    }
    /// The slot the element is shown in.
    fn slot(&self) -> Option<Self> {
        None
    }
    /// Which shadow tree it is in: the uid of its host, 0 for the document.
    fn scope(&self) -> u32 {
        0
    }
    /// The element's own shadow tree, named like in [`ElementLike::scope`].
    fn shadow(&self) -> Option<u32> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    NextSibling,
    LaterSibling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PseudoElement {
    Before,
    After,
    /// `::slotted()`: the rest of the selector is about the slot.
    Slotted,
    /// `::part()`: the rest of the selector is about the shadow host.
    Part,
    /// Recognized but never generated: the rule applies to nothing.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttrOp {
    Exists,
    Equals,
    /// `~=`: one of the words.
    Word,
    /// `|=`: the value, or a prefix of it followed by `-`.
    Dash,
    Prefix,
    Suffix,
    Contains,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Simple {
    Universal,
    Tag(String),
    Class(String),
    Id(String),
    Attr {
        name: String,
        op: AttrOp,
        value: String,
        ignore_case: bool,
    },
    Root,
    Empty,
    Nth {
        a: i32,
        b: i32,
        from_end: bool,
        of_type: bool,
    },
    Is(Vec<Selector>),
    /// Like [`Simple::Is`] with no specificity.
    Where(Vec<Selector>),
    Not(Vec<Selector>),
    /// Each selector is relative: how it starts, and what to find.
    Has(Vec<(Combinator, Selector)>),
    Defined,
    State(u8),
    /// `:host`, and what the host must match.
    Host(Vec<Selector>),
    /// `:host-context()`: the host or something around it.
    HostContext(Vec<Selector>),
    Link,
    Checked,
    Disabled,
    Enabled,
    Required,
    Optional,
    PlaceholderShown,
    ReadWrite,
    ReadOnly,
    /// Valid, but never true here (`:visited`, `:target`, `:active`...).
    Never,
}

/// `a > b c`, stored from right to left.
#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    /// What the element itself must match.
    pub subject: Vec<Simple>,
    /// How the previous compound relates to the one before it, and what it is.
    pub ancestors: Vec<(Combinator, Vec<Simple>)>,
    pub pseudo: Option<PseudoElement>,
    /// What an element shown in a slot, or a part, must match.
    pub inner: Vec<Selector>,
    pub specificity: u32,
}

/// Parse a selector list. `None` if any of them is invalid, as CSS requires.
pub fn parse_selectors(src: &str) -> Option<Vec<Selector>> {
    let list: Option<Vec<_>> = split_commas(src)
        .into_iter()
        .map(|s| Parser::new(s).selector())
        .collect();
    list.filter(|l| !l.is_empty())
}

/// Split at commas outside parentheses, brackets and strings.
pub(crate) fn split_commas(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start, mut quote) = (0i32, 0, None);
    let mut escaped = false;
    for (i, c) in src.bytes().enumerate() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match (quote, c) {
            (_, b'\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'(' | b'[') => depth += 1,
            (None, b')' | b']') => depth -= 1,
            (None, b',') if depth <= 0 => {
                out.push(src[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(src[start..].trim());
    out
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    inner: Vec<Selector>,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            inner: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.pos += c.len_utf8();
        }
        found
    }

    fn skip_space(&mut self) -> bool {
        let start = self.pos;
        while let Some(c) = self.peek().filter(char::is_ascii_whitespace) {
            self.pos += c.len_utf8();
        }
        self.pos > start
    }

    /// `None` at the end, or if what follows is not a combinator.
    fn combinator(&mut self) -> Option<Combinator> {
        let space = self.skip_space();
        let c = match self.peek()? {
            '>' => Combinator::Child,
            '+' => Combinator::NextSibling,
            '~' => Combinator::LaterSibling,
            _ => return space.then_some(Combinator::Descendant),
        };
        self.pos += 1;
        self.skip_space();
        Some(c)
    }

    fn selector(&mut self) -> Option<Selector> {
        self.skip_space();
        let mut pseudo = None;
        let mut compounds = vec![self.compound(&mut pseudo)?];
        let mut links = Vec::new();
        while self.pos < self.src.len() {
            let Some(link) = self.combinator() else {
                break;
            };
            if self.pos >= self.src.len() {
                break; // Trailing space.
            }
            if pseudo.is_some() {
                return None;
            }
            links.push(link);
            compounds.push(self.compound(&mut pseudo)?);
        }
        if self.pos < self.src.len() {
            return None;
        }
        let specificity = compounds.iter().flatten().map(specificity).sum::<u32>()
            + u32::from(pseudo.is_some())
            + most(&self.inner);
        let subject = compounds.pop()?;
        let mut ancestors = Vec::with_capacity(compounds.len());
        while let (Some(c), Some(link)) = (compounds.pop(), links.pop()) {
            ancestors.push((link, c));
        }
        Some(Selector {
            subject,
            ancestors,
            pseudo,
            inner: std::mem::take(&mut self.inner),
            specificity,
        })
    }

    fn compound(&mut self, pseudo: &mut Option<PseudoElement>) -> Option<Vec<Simple>> {
        let mut out = Vec::new();
        let start = self.pos;
        // Where what follows `::part()` or `::slotted()` starts.
        let mut about_inner = None;
        while let Some(c) = self.peek() {
            match c {
                '*' => {
                    self.pos += 1;
                    out.push(Simple::Universal);
                }
                '#' => {
                    self.pos += 1;
                    out.push(Simple::Id(self.ident()?));
                }
                '.' => {
                    self.pos += 1;
                    out.push(Simple::Class(self.ident()?));
                }
                '[' => out.push(self.attribute()?),
                ':' => {
                    self.pos += 1;
                    let element = self.eat(':');
                    let name = self.ident()?.to_ascii_lowercase();
                    let arg = if self.eat('(') {
                        Some(self.argument()?)
                    } else {
                        None
                    };
                    let legacy = matches!(
                        name.as_str(),
                        "before" | "after" | "first-line" | "first-letter"
                    );
                    if element || legacy {
                        *pseudo = Some(match name.as_str() {
                            "before" => PseudoElement::Before,
                            "after" => PseudoElement::After,
                            "slotted" => {
                                self.inner = parse_selectors(arg?)?;
                                PseudoElement::Slotted
                            }
                            "part" => {
                                let words = arg?.split_ascii_whitespace();
                                let parts = words.map(|w| Simple::Attr {
                                    name: "part".into(),
                                    op: AttrOp::Word,
                                    value: w.to_string(),
                                    ignore_case: false,
                                });
                                let mut wanted = single(Simple::Universal, false);
                                wanted.subject = parts.collect();
                                self.inner = vec![wanted];
                                PseudoElement::Part
                            }
                            _ => PseudoElement::Other,
                        });
                        if !self.inner.is_empty() {
                            about_inner = Some(out.len());
                        }
                    } else {
                        out.push(pseudo_class(&name, arg)?);
                    }
                }
                '|' => {
                    self.pos += 1; // Namespace: ignored.
                }
                _ if is_ident(c) || c == '\\' => {
                    out.push(Simple::Tag(self.ident()?.to_ascii_lowercase()));
                }
                _ => break,
            }
        }
        if let Some(at) = about_inner {
            let more = out.split_off(at);
            for s in &mut self.inner {
                s.subject.extend(more.iter().cloned());
            }
        }
        (self.pos > start).then_some(out)
    }

    fn ident(&mut self) -> Option<String> {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c == '\\' {
                self.pos += 1;
                out.push(unescape(self.src, &mut self.pos)?);
            } else if is_ident(c) {
                out.push(c);
                self.pos += c.len_utf8();
            } else {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// Text up to the parenthesis that closes the one just read.
    fn argument(&mut self) -> Option<&'a str> {
        let start = self.pos;
        let mut depth = 1;
        for (i, c) in self.src[start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                self.pos = start + i + 1;
                return Some(self.src[start..start + i].trim());
            }
        }
        None
    }

    fn attribute(&mut self) -> Option<Simple> {
        self.pos += 1;
        self.skip_space();
        let name = self.ident()?.to_ascii_lowercase();
        self.skip_space();
        let op = match self.peek()? {
            ']' => AttrOp::Exists,
            '=' => AttrOp::Equals,
            '~' => AttrOp::Word,
            '|' => AttrOp::Dash,
            '^' => AttrOp::Prefix,
            '$' => AttrOp::Suffix,
            '*' => AttrOp::Contains,
            _ => return None,
        };
        let mut value = String::new();
        let mut ignore_case = false;
        if op != AttrOp::Exists {
            if op != AttrOp::Equals {
                self.pos += 1;
            }
            if !self.eat('=') {
                return None;
            }
            self.skip_space();
            match self.peek()? {
                q @ ('"' | '\'') => {
                    self.pos += 1;
                    loop {
                        let c = self.peek()?;
                        self.pos += c.len_utf8();
                        match c {
                            '\\' => value.push(unescape(self.src, &mut self.pos)?),
                            c if c == q => break,
                            c => value.push(c),
                        }
                    }
                }
                _ => value = self.ident()?,
            }
            self.skip_space();
            if let Some(flag) = self.peek().filter(char::is_ascii_alphabetic) {
                ignore_case = flag.eq_ignore_ascii_case(&'i');
                self.pos += 1;
                self.skip_space();
            }
        }
        // These are compared without case in HTML.
        ignore_case |= matches!(name.as_str(), "type" | "rel" | "method" | "align" | "dir");
        self.eat(']').then_some(Simple::Attr {
            name,
            op,
            value,
            ignore_case,
        })
    }
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

/// The character after a backslash; `pos` is moved past it.
pub(crate) fn unescape(src: &str, pos: &mut usize) -> Option<char> {
    let rest = &src[*pos..];
    let digits = rest
        .bytes()
        .take(6)
        .take_while(u8::is_ascii_hexdigit)
        .count();
    if digits == 0 {
        let c = rest.chars().next()?;
        *pos += c.len_utf8();
        return Some(c);
    }
    let code = u32::from_str_radix(&rest[..digits], 16).ok()?;
    *pos += digits;
    if src[*pos..].starts_with([' ', '\n', '\t']) {
        *pos += 1;
    }
    Some(
        char::from_u32(code)
            .filter(|c| *c != '\0')
            .unwrap_or('\u{FFFD}'),
    )
}

fn pseudo_class(name: &str, arg: Option<&str>) -> Option<Simple> {
    let nth = |a, b, from_end, of_type| Simple::Nth {
        a,
        b,
        from_end,
        of_type,
    };
    if let Some(arg) = arg {
        // `:is()` and `:where()` forgive invalid parts.
        let forgiving = || {
            split_commas(arg)
                .into_iter()
                .filter_map(|s| Parser::new(s).selector())
                .collect()
        };
        return Some(match name {
            "is" | "matches" | "-webkit-any" | "-moz-any" => Simple::Is(forgiving()),
            "where" => Simple::Where(forgiving()),
            "not" => Simple::Not(parse_selectors(arg)?),
            "has" => Simple::Has(
                split_commas(arg)
                    .into_iter()
                    .map(|s| {
                        let mut p = Parser::new(s);
                        let link = p.combinator().unwrap_or(Combinator::Descendant);
                        Some((link, p.selector()?))
                    })
                    .collect::<Option<_>>()?,
            ),
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let formula = arg.split(" of ").next().unwrap_or(arg);
                let (a, b) = parse_nth(formula)?;
                nth(a, b, name.contains("last"), name.ends_with("type"))
            }
            "host" => Simple::Host(parse_selectors(arg)?),
            "host-context" => Simple::HostContext(parse_selectors(arg)?),
            "lang" | "dir" | "state" => Simple::Never,
            _ => return None,
        });
    }
    Some(match name {
        "root" | "scope" => Simple::Root,
        "empty" => Simple::Empty,
        "first-child" => nth(0, 1, false, false),
        "last-child" => nth(0, 1, true, false),
        "first-of-type" => nth(0, 1, false, true),
        "last-of-type" => nth(0, 1, true, true),
        "only-child" => Simple::Not(vec![
            single(nth(0, 1, false, false), true),
            single(nth(0, 1, true, false), true),
        ]),
        "only-of-type" => Simple::Not(vec![
            single(nth(0, 1, false, true), true),
            single(nth(0, 1, true, true), true),
        ]),
        "host" => Simple::Host(Vec::new()),
        "hover" => Simple::State(HOVER),
        "focus" | "focus-visible" => Simple::State(FOCUS),
        "focus-within" => Simple::State(FOCUS_WITHIN),
        "link" | "any-link" | "-webkit-any-link" => Simple::Link,
        "checked" => Simple::Checked,
        "disabled" => Simple::Disabled,
        "enabled" => Simple::Enabled,
        "required" => Simple::Required,
        "optional" => Simple::Optional,
        "placeholder-shown" => Simple::PlaceholderShown,
        "read-write" => Simple::ReadWrite,
        "read-only" => Simple::ReadOnly,
        "defined" => Simple::Defined,
        "visited" | "target" | "active" | "invalid" | "valid" | "user-invalid" | "user-valid"
        | "in-range" | "out-of-range" | "indeterminate" | "default" | "fullscreen" | "modal"
        | "open" | "popover-open" | "autofill" | "-webkit-autofill" | "target-within"
        | "focus-ring" | "playing" | "paused" | "-moz-focusring" | "picture-in-picture" => {
            Simple::Never
        }
        _ => return None,
    })
}

/// A selector of one simple selector, negated if asked.
fn single(simple: Simple, negate: bool) -> Selector {
    let subject = vec![simple];
    let wrap = |subject| Selector {
        subject,
        ancestors: Vec::new(),
        pseudo: None,
        inner: Vec::new(),
        specificity: 1 << 10,
    };
    if negate {
        wrap(vec![Simple::Not(vec![wrap(subject)])])
    } else {
        wrap(subject)
    }
}

fn most(list: &[Selector]) -> u32 {
    list.iter().map(|s| s.specificity).max().unwrap_or(0)
}

/// Ids, classes and tags, ten bits each.
fn specificity(s: &Simple) -> u32 {
    match s {
        Simple::Universal | Simple::Where(_) => 0,
        Simple::Tag(_) => 1,
        Simple::Id(_) => 1 << 20,
        Simple::Is(l) | Simple::Not(l) => most(l),
        Simple::Host(l) | Simple::HostContext(l) => (1 << 10) + most(l),
        Simple::Has(l) => l.iter().map(|(_, s)| s.specificity).max().unwrap_or(0),
        _ => 1 << 10,
    }
}

/// Does the element match, whatever pseudo-element the selector is about?
pub fn matches<E: ElementLike>(s: &Selector, e: E) -> bool {
    compound(&s.subject, e) && related(&s.ancestors, e)
}

fn related<E: ElementLike>(rest: &[(Combinator, Vec<Simple>)], e: E) -> bool {
    let Some(((link, simple), rest)) = rest.split_first() else {
        return true;
    };
    let ok = |e: E| compound(simple, e) && related(rest, e);
    // Rules in a shadow tree see its host, only as `:host`.
    let host = |top: E| {
        let h = top.host();
        rest.is_empty() && h.is_some_and(|h| compound_on_host(simple, h))
    };
    match link {
        Combinator::Child => e.parent().is_some_and(ok) || host(e),
        Combinator::NextSibling => e.previous().is_some_and(ok),
        Combinator::Descendant => {
            std::iter::successors(e.parent(), E::parent).any(ok)
                || std::iter::successors(Some(e), E::parent)
                    .last()
                    .is_some_and(host)
        }
        Combinator::LaterSibling => std::iter::successors(e.previous(), E::previous).any(ok),
    }
}

fn compound<E: ElementLike>(list: &[Simple], e: E) -> bool {
    list.iter().all(|s| simple(s, e))
}

/// Is the selector about the host of the shadow tree that the rule is in?
pub(super) fn mentions_host(list: &[Simple]) -> bool {
    list.iter().any(|s| match s {
        Simple::Host(_) | Simple::HostContext(_) => true,
        Simple::Is(l) | Simple::Where(l) => l.iter().any(|s| mentions_host(&s.subject)),
        _ => false,
    })
}

/// The same as [`compound`], for the host of the tree that the rule is in.
pub(super) fn compound_on_host<E: ElementLike>(list: &[Simple], e: E) -> bool {
    mentions_host(list)
        && list.iter().all(|s| match s {
            Simple::Host(l) => l.is_empty() || l.iter().any(|s| matches(s, e)),
            Simple::HostContext(l) => {
                let around = std::iter::successors(Some(e), |e| e.parent().or_else(|| e.host()));
                let mut around = around;
                around.any(|e| l.iter().any(|s| matches(s, e)))
            }
            Simple::Is(l) | Simple::Where(l) => l.iter().any(|s| {
                let host = s.ancestors.is_empty() && compound_on_host(&s.subject, e);
                host || matches(s, e)
            }),
            Simple::Not(l) => !l
                .iter()
                .any(|s| compound_on_host(&s.subject, e) || matches(s, e)),
            other => simple(other, e),
        })
}

fn simple<E: ElementLike>(s: &Simple, e: E) -> bool {
    let has = |name| e.attr(name).is_some();
    let control = || {
        matches!(
            e.tag(),
            "input" | "button" | "select" | "textarea" | "option" | "optgroup" | "fieldset"
        )
    };
    match s {
        Simple::Universal => true,
        Simple::Tag(t) => e.tag() == t,
        Simple::Class(c) => e
            .attr("class")
            .is_some_and(|v| v.split_ascii_whitespace().any(|w| w == c)),
        Simple::Id(id) => e.attr("id") == Some(id),
        Simple::Attr {
            name,
            op,
            value,
            ignore_case,
        } => e
            .attr(name)
            .is_some_and(|v| attribute_matches(v, *op, value, *ignore_case)),
        Simple::Root => e.parent().is_none() && e.host().is_none(),
        Simple::Empty => e.is_empty(),
        Simple::Nth {
            a,
            b,
            from_end,
            of_type,
        } => {
            let step = if *from_end { E::next } else { E::previous };
            let index = std::iter::successors(step(&e), step)
                .filter(|s| !of_type || s.tag() == e.tag())
                .count();
            matches_nth(index, *a, *b)
        }
        Simple::Is(l) | Simple::Where(l) => l.iter().any(|s| matches(s, e)),
        Simple::Not(l) => !l.iter().any(|s| matches(s, e)),
        Simple::Has(l) => l.iter().any(|(link, s)| has_relative(*link, s, e)),
        // Only custom elements, which have a hyphen, wait for a class.
        Simple::Defined => !e.tag().contains('-') || e.state() & DEFINED != 0,
        Simple::State(bits) => e.state() & bits != 0,
        Simple::Link => matches!(e.tag(), "a" | "area") && has("href"),
        Simple::Checked => match e.tag() {
            "option" => has("selected"),
            _ => has("checked"),
        },
        Simple::Disabled => control() && has("disabled"),
        Simple::Enabled => control() && !has("disabled"),
        Simple::Required => control() && has("required"),
        Simple::Optional => control() && !has("required"),
        Simple::PlaceholderShown => has("placeholder") && e.attr("value").is_none_or(str::is_empty),
        Simple::ReadWrite => is_editable(e),
        Simple::ReadOnly => !is_editable(e),
        Simple::Never | Simple::Host(_) | Simple::HostContext(_) => false,
    }
}

fn is_editable<E: ElementLike>(e: E) -> bool {
    matches!(e.tag(), "input" | "textarea")
        && e.attr("readonly").is_none()
        && e.attr("disabled").is_none()
}

fn attribute_matches(v: &str, op: AttrOp, wanted: &str, ignore_case: bool) -> bool {
    if ignore_case {
        let (v, wanted) = (v.to_lowercase(), wanted.to_lowercase());
        return attribute_matches(&v, op, &wanted, false);
    }
    match op {
        AttrOp::Exists => true,
        AttrOp::Equals => v == wanted,
        AttrOp::Word => v.split_ascii_whitespace().any(|w| w == wanted),
        AttrOp::Dash => v
            .strip_prefix(wanted)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-')),
        AttrOp::Prefix => !wanted.is_empty() && v.starts_with(wanted),
        AttrOp::Suffix => !wanted.is_empty() && v.ends_with(wanted),
        AttrOp::Contains => !wanted.is_empty() && v.contains(wanted),
    }
}

fn has_relative<E: ElementLike>(link: Combinator, s: &Selector, e: E) -> bool {
    let children = || std::iter::successors(e.first_child(), E::next);
    match link {
        Combinator::Child => children().any(|c| matches(s, c)),
        Combinator::Descendant => children().any(|c| any_inside(s, c)),
        Combinator::NextSibling => e.next().is_some_and(|n| matches(s, n)),
        Combinator::LaterSibling => std::iter::successors(e.next(), E::next).any(|n| matches(s, n)),
    }
}

fn any_inside<E: ElementLike>(s: &Selector, e: E) -> bool {
    matches(s, e) || std::iter::successors(e.first_child(), E::next).any(|c| any_inside(s, c))
}
