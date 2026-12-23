//! Property values.

use super::color::{parse_color, Color};
use super::selector::{split_commas, unescape};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Keyword(String),
    Length(f32, Unit),
    Percentage(f32),
    Number(f32),
    Color(Color),
    String(String),
    /// Space-separated (`margin: 10px 20px`).
    List(Vec<Value>),
    /// Comma-separated (`font-family: a, b`).
    Commas(Vec<Value>),
    /// `calc()`, `min()`, `max()`, `clamp()`.
    Calc(Box<Calc>),
    /// Any other function: name in lower case, arguments as written.
    Function(String, String),
    /// Contains `var()`: parsed once the variables of the element are known.
    Var(String),
    None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Px,
    Em,
    Rem,
}

/// Arithmetic over lengths, resolved when the font size is known.
#[derive(Debug, Clone, PartialEq)]
pub enum Calc {
    Value(Value),
    Add(Box<Calc>, Box<Calc>),
    /// By a plain number.
    Scale(Box<Calc>, f32),
    Min(Vec<Calc>),
    Max(Vec<Calc>),
}

/// Result of a [`Calc`]: `px + percent` of a base, kept between two bounds.
/// Covers what pages write (`min(100%, 1200px)`, `calc(100% - 2rem)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Linear {
    pub px: f32,
    pub percent: f32,
    pub min: f32,
    pub max: f32,
}

impl Linear {
    pub fn px(px: f32) -> Self {
        Self {
            px,
            percent: 0.0,
            min: f32::NEG_INFINITY,
            max: f32::INFINITY,
        }
    }

    pub fn at(&self, base: f32) -> f32 {
        (self.px + self.percent * base / 100.0)
            .min(self.max)
            .max(self.min)
    }

    /// Its value, if it does not depend on the base.
    pub fn constant(&self) -> Option<f32> {
        (self.percent == 0.0).then(|| self.at(0.0))
    }

    fn add(self, o: Self) -> Self {
        // The bounds move only by a constant; two percentages rarely have any.
        let shift = |bound: f32, by: Self| bound + by.constant().unwrap_or(0.0);
        let (a, b) = if self.constant().is_some() {
            (o, self)
        } else {
            (self, o)
        };
        Self {
            px: a.px + b.constant().unwrap_or(b.px),
            percent: a.percent + b.percent,
            min: shift(a.min, b),
            max: shift(a.max, b),
        }
    }

    fn scale(self, by: f32) -> Self {
        let (a, b) = (self.min * by, self.max * by);
        let fix = |v: f32, other: f32| if v.is_nan() { other } else { v };
        Self {
            px: self.px * by,
            percent: self.percent * by,
            min: fix(a.min(b), f32::NEG_INFINITY),
            max: fix(a.max(b), f32::INFINITY),
        }
    }
}

impl Calc {
    pub fn resolve(&self, em: f32) -> Linear {
        match self {
            Calc::Value(v) => match v {
                Value::Length(n, unit) => Linear::px(resolve_px(*n, *unit, em)),
                Value::Percentage(p) => Linear {
                    percent: *p,
                    ..Linear::px(0.0)
                },
                Value::Number(n) => Linear::px(*n),
                Value::Calc(c) => c.resolve(em),
                _ => Linear::px(0.0),
            },
            Calc::Add(a, b) => a.resolve(em).add(b.resolve(em)),
            Calc::Scale(a, by) => a.resolve(em).scale(*by),
            Calc::Min(list) => Self::pick(list, em, |a, b| a.min(b), |l, c| l.max = l.max.min(c)),
            Calc::Max(list) => Self::pick(list, em, |a, b| a.max(b), |l, c| l.min = l.min.max(c)),
        }
    }

    fn pick(
        list: &[Calc],
        em: f32,
        choose: fn(f32, f32) -> f32,
        limit: fn(&mut Linear, f32),
    ) -> Linear {
        let mut constant: Option<f32> = None;
        let mut relative: Option<Linear> = None;
        for v in list.iter().map(|c| c.resolve(em)) {
            match v.constant() {
                Some(c) => constant = Some(constant.map_or(c, |old| choose(old, c))),
                None => relative = relative.or(Some(v)),
            }
        }
        match (relative, constant) {
            (Some(mut r), Some(c)) => {
                limit(&mut r, c);
                r
            }
            (Some(r), None) => r,
            (None, c) => Linear::px(c.unwrap_or(0.0)),
        }
    }

    /// Value of an expression without lengths.
    fn number(&self) -> Option<f32> {
        Some(match self {
            Calc::Value(Value::Number(n)) => *n,
            Calc::Value(_) => return None,
            Calc::Add(a, b) => a.number()? + b.number()?,
            Calc::Scale(a, by) => a.number()? * by,
            Calc::Min(l) => l
                .iter()
                .map(Self::number)
                .try_fold(f32::MAX, |a, b| Some(a.min(b?)))?,
            Calc::Max(l) => l
                .iter()
                .map(Self::number)
                .try_fold(f32::MIN, |a, b| Some(a.max(b?)))?,
        })
    }
}

pub fn resolve_px(n: f32, unit: Unit, em: f32) -> f32 {
    match unit {
        Unit::Px => n,
        Unit::Em => n * em,
        Unit::Rem => n * crate::root_font_size(),
    }
}

/// Parse the value of a property. Never fails: what is not understood is a
/// keyword.
pub fn parse_value(s: &str) -> Value {
    let s = s.trim();
    if s.is_empty() {
        return Value::None;
    }
    if has_var(s) {
        return Value::Var(s.to_string());
    }
    let list = |parts: Vec<&str>| parts.into_iter().map(parse_value).collect();
    let commas = split_commas(s);
    if commas.len() > 1 {
        return Value::Commas(list(commas));
    }
    let words = split_words(s);
    if words.len() > 1 {
        return Value::List(list(words));
    }
    parse_single(s)
}

pub(crate) fn has_var(s: &str) -> bool {
    s.contains("var(") || s.contains("env(") || s.contains("attr(")
}

fn parse_single(s: &str) -> Value {
    if s.starts_with(['"', '\'']) {
        return Value::String(unquote(s));
    }
    if let Some((name, args)) = s.strip_suffix(')').and_then(|r| r.split_once('(')) {
        let name = name.to_ascii_lowercase();
        if name != "url" && args.bytes().filter(|c| *c == b'(').count() > MAX_NESTING {
            return Value::None;
        }
        return match name.as_str() {
            "url" | "src" => Value::Function("url".into(), unquote(args.trim())),
            "calc" | "min" | "max" | "clamp" | "-webkit-calc" => match parse_calc(&name, args) {
                Some(c) => match c.number() {
                    Some(n) => Value::Number(n),
                    None => Value::Calc(Box::new(c)),
                },
                None => Value::None,
            },
            _ => match parse_color(s) {
                Some(c) => Value::Color(c),
                None => Value::Function(name, args.trim().to_string()),
            },
        };
    }
    let first = s.as_bytes()[0];
    if first.is_ascii_digit() || matches!(first, b'.' | b'-' | b'+') {
        if let Some(v) = parse_dimension(s) {
            return v;
        }
    }
    match parse_color(s) {
        Some(c) => Value::Color(c),
        None => Value::Keyword(s.to_lowercase()),
    }
}

fn parse_dimension(s: &str) -> Option<Value> {
    // An `e` followed by a digit is an exponent; otherwise it starts a unit.
    let bytes = s.as_bytes();
    let end = (0..bytes.len())
        .find(|&i| {
            let exponent = matches!(bytes[i], b'e' | b'E')
                && bytes
                    .get(i + 1)
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-'));
            !(bytes[i].is_ascii_digit() || matches!(bytes[i], b'.' | b'-' | b'+') || exponent)
        })
        .unwrap_or(s.len());
    let n = s[..end].parse::<f32>().ok()?;
    let (vw, vh) = crate::viewport();
    let px = |v: f32| Some(Value::Length(v, Unit::Px));
    match s[end..].to_ascii_lowercase().as_str() {
        "" => Some(Value::Number(n)),
        "%" => Some(Value::Percentage(n)),
        "px" => px(n),
        "em" => Some(Value::Length(n, Unit::Em)),
        "rem" => Some(Value::Length(n, Unit::Rem)),
        "ch" | "ex" => Some(Value::Length(n * 0.5, Unit::Em)),
        "lh" | "rlh" => Some(Value::Length(n * 1.2, Unit::Em)),
        "pt" => px(n * 4.0 / 3.0),
        "pc" => px(n * 16.0),
        "in" => px(n * 96.0),
        "cm" => px(n * 96.0 / 2.54),
        "mm" => px(n * 96.0 / 25.4),
        "q" => px(n * 96.0 / 101.6),
        "vw" | "svw" | "lvw" | "dvw" | "vi" | "cqw" | "cqi" => px(n * vw / 100.0),
        "vh" | "svh" | "lvh" | "dvh" | "vb" | "cqh" | "cqb" => px(n * vh / 100.0),
        "vmin" | "cqmin" => px(n * vw.min(vh) / 100.0),
        "vmax" | "cqmax" => px(n * vw.max(vh) / 100.0),
        _ => None,
    }
}

/// Remove quotes and escapes.
pub(crate) fn unquote(s: &str) -> String {
    let inner = match s.as_bytes() {
        [q @ (b'"' | b'\''), .., end] if q == end => &s[1..s.len() - 1],
        _ => s,
    };
    if !inner.contains('\\') {
        return inner.to_string();
    }
    let mut out = String::with_capacity(inner.len());
    let mut pos = 0;
    while let Some(c) = inner[pos..].chars().next() {
        pos += c.len_utf8();
        if c == '\\' {
            out.extend(unescape(inner, &mut pos));
        } else {
            out.push(c);
        }
    }
    out
}

/// Split at white space outside parentheses and strings; `/` stands alone.
pub fn split_words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start, mut quote) = (0i32, 0, None);
    let mut escaped = false;
    for (i, c) in s.bytes().enumerate() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match (quote, c) {
            (_, b'\\') => escaped = true,
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'(') => depth += 1,
            (None, b')') => depth -= 1,
            (None, c) if depth <= 0 && (c.is_ascii_whitespace() || c == b'/') => {
                if i > start {
                    out.push(&s[start..i]);
                }
                if c == b'/' {
                    out.push("/");
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn parse_calc(name: &str, args: &str) -> Option<Calc> {
    if name.ends_with("calc") {
        return CalcParser::new(args).whole();
    }
    let mut list = split_commas(args)
        .into_iter()
        .map(|a| CalcParser::new(a).whole())
        .collect::<Option<Vec<_>>>()?;
    match name {
        "min" => Some(Calc::Min(list)),
        "max" => Some(Calc::Max(list)),
        _ if list.len() == 3 => {
            let high = list.pop()?;
            let value = list.pop()?;
            let low = list.pop()?;
            Some(Calc::Max(vec![low, Calc::Min(vec![value, high])]))
        }
        _ => None,
    }
}

/// Functions inside one value: they are parsed recursively.
const MAX_NESTING: usize = 200;

struct CalcParser<'a> {
    rest: &'a str,
}

impl<'a> CalcParser<'a> {
    fn new(rest: &'a str) -> Self {
        Self { rest }
    }

    fn whole(mut self) -> Option<Calc> {
        let c = self.sum()?;
        self.rest.trim().is_empty().then_some(c)
    }

    fn operator(&mut self, allowed: &str) -> Option<char> {
        let trimmed = self.rest.trim_start();
        let c = trimmed.chars().next().filter(|c| allowed.contains(*c))?;
        self.rest = &trimmed[1..];
        Some(c)
    }

    fn sum(&mut self) -> Option<Calc> {
        let mut left = self.product()?;
        while let Some(op) = self.operator("+-") {
            let right = self.product()?;
            let right = if op == '-' {
                Calc::Scale(Box::new(right), -1.0)
            } else {
                right
            };
            left = Calc::Add(Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn product(&mut self) -> Option<Calc> {
        let mut left = self.term()?;
        while let Some(op) = self.operator("*/") {
            let right = self.term()?;
            left = match (op, left.number(), right.number()) {
                ('*', _, Some(n)) => Calc::Scale(Box::new(left), n),
                ('*', Some(n), None) => Calc::Scale(Box::new(right), n),
                ('/', _, Some(n)) if n != 0.0 => Calc::Scale(Box::new(left), 1.0 / n),
                _ => return None,
            };
        }
        Some(left)
    }

    fn term(&mut self) -> Option<Calc> {
        let s = self.rest.trim_start();
        // A term ends at white space or an operator outside parentheses. A sign
        // is part of the number at its start or in its exponent.
        let mut depth = 0;
        let mut end = s.len();
        let mut previous = ' ';
        for (i, c) in s.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            let exponent = matches!(previous, 'e' | 'E')
                && s[..i - usize::from(i > 0)].ends_with(|c: char| c.is_ascii_digit());
            let stop = match c {
                c if c.is_whitespace() => true,
                '*' | '/' => true,
                '+' | '-' => {
                    i > 0 && !exponent && s.starts_with(|c: char| !c.is_ascii_alphabetic())
                }
                _ => false,
            };
            if depth < 0 || (depth == 0 && stop) {
                end = i;
                break;
            }
            previous = c;
        }
        self.rest = &s[end..];
        let word = &s[..end];
        if let Some((name, args)) = word.strip_suffix(')').and_then(|w| w.split_once('(')) {
            let inner = CalcParser::new(args);
            return match name.to_ascii_lowercase().as_str() {
                "" | "calc" => inner.whole(),
                name => parse_calc(name, args),
            };
        }
        match word {
            "infinity" => Some(Calc::Value(Value::Number(1e6))),
            "pi" => Some(Calc::Value(Value::Number(std::f32::consts::PI))),
            _ if word.is_empty() => None,
            _ => parse_dimension(word).map(Calc::Value),
        }
    }
}

impl Value {
    /// Back to CSS text, for the properties kept as text.
    pub fn to_css(&self) -> String {
        let join =
            |list: &[Value], by: &str| list.iter().map(Value::to_css).collect::<Vec<_>>().join(by);
        match self {
            Value::Keyword(k) => k.clone(),
            Value::String(s) => format!("\"{s}\""),
            Value::Length(n, Unit::Px) => format!("{n}px"),
            Value::Length(n, Unit::Em) => format!("{n}em"),
            Value::Length(n, Unit::Rem) => format!("{}px", n * crate::root_font_size()),
            Value::Percentage(p) => format!("{p}%"),
            Value::Number(n) => n.to_string(),
            Value::Color(c) => {
                if c.a == 255 {
                    format!("rgb({}, {}, {})", c.r, c.g, c.b)
                } else {
                    let a = (f32::from(c.a) / 255.0 * 1000.0).round() / 1000.0;
                    format!("rgba({}, {}, {}, {a})", c.r, c.g, c.b)
                }
            }
            Value::List(l) => join(l, " "),
            Value::Commas(l) => join(l, ", "),
            Value::Function(name, args) => format!("{name}({args})"),
            Value::Calc(c) => match c.resolve(16.0) {
                l if l.percent == 0.0 => format!("{}px", l.at(0.0)),
                l => format!("calc({}% + {}px)", l.percent, l.px),
            },
            Value::Var(s) => s.clone(),
            Value::None => String::new(),
        }
    }
}
