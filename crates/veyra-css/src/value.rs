//! Typed CSS values.
use crate::tokenizer::{format_num, tokenize, Token};

#[derive(Debug, Clone, PartialEq)]
pub enum LengthUnit {
    Px, Em, Rem, Percent, Vw, Vh, Vmin, Vmax, Pt, Pc, In, Cm, Mm, Q, Ch, Ex,
    // M228: container query length units.
    Cqw, Cqh, Cqi, Cqb, Cqmin, Cqmax,
    Other(String),
}

impl LengthUnit {
    pub fn from_unit(unit: &str) -> LengthUnit {
        match unit.to_ascii_lowercase().as_str() {
            "px" => LengthUnit::Px,
            "em" => LengthUnit::Em,
            "rem" => LengthUnit::Rem,
            "%" => LengthUnit::Percent,
            "vw" => LengthUnit::Vw,
            "vh" => LengthUnit::Vh,
            "vmin" => LengthUnit::Vmin,
            "vmax" => LengthUnit::Vmax,
            "pt" => LengthUnit::Pt,
            "pc" => LengthUnit::Pc,
            "in" => LengthUnit::In,
            "cm" => LengthUnit::Cm,
            "mm" => LengthUnit::Mm,
            "q" => LengthUnit::Q,
            "ch" => LengthUnit::Ch,
            "ex" => LengthUnit::Ex,
            "cqw" => LengthUnit::Cqw,
            "cqh" => LengthUnit::Cqh,
            "cqi" => LengthUnit::Cqi,
            "cqb" => LengthUnit::Cqb,
            "cqmin" => LengthUnit::Cqmin,
            "cqmax" => LengthUnit::Cqmax,
            other => LengthUnit::Other(other.to_string()),
        }
    }
    pub fn to_css(&self) -> &'static str {
        match self {
            LengthUnit::Px => "px", LengthUnit::Em => "em", LengthUnit::Rem => "rem",
            LengthUnit::Percent => "%", LengthUnit::Vw => "vw", LengthUnit::Vh => "vh",
            LengthUnit::Vmin => "vmin", LengthUnit::Vmax => "vmax", LengthUnit::Pt => "pt",
            LengthUnit::Pc => "pc", LengthUnit::In => "in", LengthUnit::Cm => "cm",
            LengthUnit::Mm => "mm", LengthUnit::Q => "q", LengthUnit::Ch => "ch",
            LengthUnit::Ex => "ex", LengthUnit::Cqw => "cqw", LengthUnit::Cqh => "cqh",
            LengthUnit::Cqi => "cqi", LengthUnit::Cqb => "cqb",
            LengthUnit::Cqmin => "cqmin", LengthUnit::Cqmax => "cqmax",
            LengthUnit::Other(_) => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Color {
    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 1.0 }
    }
    pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Color { r, g, b, a: a.clamp(0.0, 1.0) }
    }
    pub fn to_css(&self) -> String {
        if (self.a - 1.0).abs() < f32::EPSILON {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("rgba({}, {}, {}, {})", self.r, self.g, self.b, self.a)
        }
    }
}

pub const NAMED_COLORS: &[(&str, (u8, u8, u8))] = &[
    ("black", (0, 0, 0)), ("white", (255, 255, 255)), ("red", (255, 0, 0)),
    ("green", (0, 128, 0)), ("blue", (0, 0, 255)), ("yellow", (255, 255, 0)),
    ("cyan", (0, 255, 255)), ("magenta", (255, 0, 255)), ("gray", (128, 128, 128)),
    ("grey", (128, 128, 128)), ("orange", (255, 165, 0)), ("purple", (128, 0, 128)),
    ("pink", (255, 192, 203)), ("brown", (165, 42, 42)), ("lime", (0, 255, 0)),
    ("navy", (0, 0, 128)), ("teal", (0, 128, 128)), ("olive", (128, 128, 0)),
    ("maroon", (128, 0, 0)), ("aqua", (0, 255, 255)), ("fuchsia", (255, 0, 255)),
    ("silver", (192, 192, 192)), ("gold", (255, 215, 0)), ("indigo", (75, 0, 130)),
    ("violet", (238, 130, 238)), ("coral", (255, 127, 80)), ("salmon", (250, 128, 114)),
    ("khaki", (240, 230, 140)), ("beige", (245, 245, 220)), ("ivory", (255, 255, 240)),
    ("crimson", (220, 20, 60)), ("tomato", (255, 99, 71)), ("skyblue", (135, 206, 235)),
    ("steelblue", (70, 130, 180)), ("darkgray", (169, 169, 169)), ("lightgray", (211, 211, 211)),
    ("darkgrey", (169, 169, 169)), ("lightgrey", (211, 211, 211)), ("rebeccapurple", (102, 51, 153)),
];

#[derive(Debug, Clone, PartialEq)]
pub enum CssValue {
    Keyword(String),
    Number(f64),
    Length(f64, LengthUnit),
    Percentage(f64),
    Color(Color),
    Url(String),
    Str(String),
    Function(String, Vec<CssValue>),
    List(Vec<CssValue>),
    /// A parenthesised group — a CSS Syntax "simple block".
    /// M87: `calc()` needs grouping for precedence
    /// (`calc((10px + 5px) * 2)` ≠ `calc(10px + 5px * 2)`),
    /// so the parser keeps `(`…`)` instead of swallowing the
    /// parens. Any other consumer sees a Group where it used
    /// to see the flat contents — the match sites below handle
    /// it explicitly.
    Group(Vec<CssValue>),
    Var(String),
    Initial,
    Inherit,
    Unset,
}

/// M203 A200-H19: maximum function/group nesting depth in a
/// parsed value (`calc(calc(...))`, `((((...))))`). Beyond this
/// the nested construct is skipped iteratively and replaced by
/// an empty keyword (an invalid value), never a stack overflow.
pub const MAX_VALUE_DEPTH: usize = 128;

impl CssValue {
    pub fn parse(input: &str) -> CssValue {
        let vals = Self::parse_list(input);
        if vals.len() == 1 {
            vals.into_iter().next().unwrap()
        } else if vals.is_empty() {
            CssValue::Keyword(String::new())
        } else {
            CssValue::List(vals)
        }
    }

    pub fn parse_list(input: &str) -> Vec<CssValue> {
        let tokens = tokenize(input);
        let mut parser = ValueParser { tokens: &tokens, pos: 0, depth: 0 };
        parser.parse_list()
    }

    pub fn to_css(&self) -> String {
        self.to_css_depth(0)
    }

    fn to_css_depth(&self, depth: usize) -> String {
        // H19: a programmatically built value can be deeper than
        // the parser cap; serialize bounded instead of recursing
        // until the stack overflows.
        if depth > MAX_VALUE_DEPTH {
            return String::new();
        }
        match self {
            CssValue::Keyword(s) => serialize_keyword(s),
            CssValue::Number(v) => format_num(*v),
            CssValue::Length(v, u) => {
                if let LengthUnit::Other(s) = u {
                    format!("{}{}", format_num(*v), s)
                } else {
                    format!("{}{}", format_num(*v), u.to_css())
                }
            }
            CssValue::Percentage(v) => format!("{}%", format_num(*v)),
            CssValue::Color(c) => c.to_css(),
            CssValue::Url(s) => format!("url({})", serialize_string(s)),
            CssValue::Str(s) => serialize_string(s),
            CssValue::Function(name, args) => {
                // M207 A200-M25: var(--x, fallback) — the first
                // arg is a Var node whose standalone form is
                // var(--x); inside the function it must render as
                // the bare name, not var(var(--x), ...).
                if name == "var" {
                    if let Some(CssValue::Var(varname)) = args.first() {
                        if args.len() == 1 {
                            return format!("var({varname})");
                        }
                        let fallback: Vec<String> = args[1..]
                            .iter()
                            .map(|a| a.to_css_depth(depth + 1))
                            .collect();
                        return format!("var({varname}, {})", fallback.join(" "));
                    }
                }
                // M266: `anchor(--btn bottom, 10px)` — name and
                // side are space-separated, the fallback follows
                // a comma (the parser drops the comma, so the
                // boundary is rebuilt from the grammar: at most
                // two leading name/side/dimension components).
                if name == "anchor" || name == "anchor-size" {
                    let is_head = |a: &CssValue| match a {
                        CssValue::Keyword(k) => {
                            k.starts_with("--")
                                || matches!(
                                    k.as_str(),
                                    "top" | "right" | "bottom" | "left" | "start" | "end"
                                        | "self-start" | "self-end" | "inside" | "outside"
                                        | "width" | "height" | "block" | "inline"
                                        | "self-block" | "self-inline"
                                )
                        }
                        CssValue::Percentage(_) => name == "anchor",
                        _ => false,
                    };
                    let head = args.iter().take(2).take_while(|a| is_head(a)).count();
                    let head_s: Vec<String> =
                        args[..head].iter().map(|a| a.to_css_depth(depth + 1)).collect();
                    if head == args.len() {
                        return format!("{}({})", name, head_s.join(" "));
                    }
                    let fb: Vec<String> =
                        args[head..].iter().map(|a| a.to_css_depth(depth + 1)).collect();
                    return format!("{}({}, {})", name, head_s.join(" "), fb.join(" "));
                }
                let inner: Vec<String> = args.iter().map(|a| a.to_css_depth(depth + 1)).collect();
                // `calc()` terms are space-separated
                // (`calc(100% - 20px)`), NOT comma-separated
                // like `rgb(255, 0, 0)`.
                let sep = if name == "calc" { " " } else { ", " };
                format!("{}({})", name, inner.join(sep))
            }
            CssValue::List(items) => items.iter().map(|i| i.to_css_depth(depth + 1)).collect::<Vec<_>>().join(" "),
            CssValue::Group(items) => {
                let inner: Vec<String> = items.iter().map(|a| a.to_css_depth(depth + 1)).collect();
                format!("({})", inner.join(" "))
            }
            CssValue::Var(name) => format!("var({name})"),
            CssValue::Initial => "initial".to_string(),
            CssValue::Inherit => "inherit".to_string(),
            CssValue::Unset => "unset".to_string(),
        }
    }

    pub fn as_keyword(&self) -> Option<&str> {
        match self {
            CssValue::Keyword(s) => Some(s.as_str()),
            _ => None,
        }
    }
    pub fn is_var(&self) -> bool {
        matches!(self, CssValue::Var(_))
            || matches!(self, CssValue::Function(n, _) if n == "var")
    }
}

/// M207 A200-M25: CSSOM serialize-a-string: quote, escaping
/// `"` and `\\` as characters and control characters (incl.
/// newline) as code-point escapes. The old raw interpolation
/// produced invalid CSS for any string containing a quote.
fn serialize_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\{:x} ", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// M207 A200-M25: a keyword that is not a valid identifier
/// (escape-decoded idents like `a:b`, hash remnants like `#x`)
/// serializes escaped; valid idents and single delimiters
/// (`/`, `+`, …) pass through.
fn serialize_keyword(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 1 {
        return s.to_string();
    }
    let valid_start = |c: char| c.is_ascii_alphabetic() || c == '_' || (c as u32) >= 0x80;
    let valid_char = |c: char| valid_start(c) || c.is_ascii_digit() || c == '-';
    let ident_ok = (valid_start(chars[0])
        || (chars[0] == '-' && (valid_start(chars[1]) || chars[1] == '-')))
        && chars.iter().all(|&c| valid_char(c));
    if ident_ok {
        return s.to_string();
    }
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if valid_char(c) && !(i == 0 && c.is_ascii_digit()) {
            out.push(c);
        } else if (c as u32) < 0x20 || c as u32 == 0x7f {
            out.push_str(&format!("\\{:x} ", c as u32));
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

struct ValueParser<'a> {
    tokens: &'a [Token],
    pos: usize,
    /// Function/group nesting depth (H19 cap).
    depth: usize,
}

impl<'a> ValueParser<'a> {
    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }
    fn skip_trivia(&mut self) {
        while matches!(self.peek(), Token::Whitespace | Token::Comment(_)) {
            self.pos += 1;
        }
    }
    fn parse_list(&mut self) -> Vec<CssValue> {
        let mut out = Vec::new();
        loop {
            self.skip_trivia();
            match self.peek() {
                Token::Eof | Token::RParen | Token::RBrace | Token::Semicolon => break,
                Token::Comma => {
                    self.pos += 1;
                }
                _ => {
                    if let Some(v) = self.parse_component() {
                        out.push(v);
                    } else {
                        break;
                    }
                }
            }
        }
        out
    }

    /// Collect component values until the matching `)` (or
    /// EOF). A bare `(` starts a nested group, kept as
    /// `CssValue::Group` (CSS Syntax "simple block") — `calc()`
    /// needs the grouping for precedence; the old code only
    /// depth-counted parens and swallowed them, so
    /// `calc((10px + 5px) * 2)` parsed identically to
    /// `calc(10px + 5px * 2)`.
    fn collect_args(&mut self) -> Vec<CssValue> {
        let mut args = Vec::new();
        loop {
            self.skip_trivia();
            match self.peek() {
                Token::Eof | Token::RParen => {
                    self.pos += 1;
                    break;
                }
                Token::LParen => {
                    self.pos += 1;
                    if self.depth >= MAX_VALUE_DEPTH {
                        // H19: skip the group iteratively.
                        self.skip_balanced();
                        args.push(CssValue::Keyword(String::new()));
                    } else {
                        self.depth += 1;
                        let inner = self.collect_args();
                        self.depth -= 1;
                        args.push(CssValue::Group(inner));
                    }
                }
                Token::Comma => {
                    self.pos += 1;
                }
                _ => {
                    if let Some(v) = self.parse_component() {
                        args.push(v);
                    } else {
                        break;
                    }
                }
            }
        }
        args
    }

    /// Skip tokens until the `)` matching an already-consumed
    /// `(` / function token, iteratively (H19: the skipped
    /// construct may itself nest tens of thousands deep).
    fn skip_balanced(&mut self) {
        let mut depth = 1usize;
        loop {
            match self.peek() {
                Token::Eof => break,
                Token::Function(_) | Token::LParen => {
                    depth += 1;
                    self.pos += 1;
                }
                Token::RParen => {
                    depth -= 1;
                    self.pos += 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => self.pos += 1,
            }
        }
    }

    /// Parse one component value; returns None at a terminator.
    fn parse_component(&mut self) -> Option<CssValue> {
        self.skip_trivia();
        match self.peek().clone() {
            Token::Number { value, .. } => {
                self.pos += 1;
                Some(CssValue::Number(value))
            }
            Token::Percentage { value } => {
                self.pos += 1;
                Some(CssValue::Percentage(value))
            }
            Token::Dimension { value, unit } => {
                self.pos += 1;
                Some(CssValue::Length(value, LengthUnit::from_unit(&unit)))
            }
            Token::Hash { value, .. } => {
                self.pos += 1;
                match parse_hex_color(&value) {
                    Some(c) => Some(CssValue::Color(c)),
                    None => Some(CssValue::Keyword(format!("#{value}"))),
                }
            }
            Token::Str(s) => {
                self.pos += 1;
                Some(CssValue::Str(s))
            }
            Token::Url(s) => {
                self.pos += 1;
                Some(CssValue::Url(s))
            }
            Token::Ident(name) => {
                self.pos += 1;
                // M207 A200-M26: custom property names are
                // case-sensitive; var(--MyColor) must not fold to
                // --mycolor (the declaration keeps its case).
                if name.starts_with("--") {
                    return Some(CssValue::Keyword(name.clone()));
                }
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "initial" => Some(CssValue::Initial),
                    "inherit" => Some(CssValue::Inherit),
                    "unset" => Some(CssValue::Unset),
                    _ => {
                        if let Some(c) = named_color(&lower) {
                            Some(CssValue::Color(c))
                        } else {
                            Some(CssValue::Keyword(lower))
                        }
                    }
                }
            }
            Token::Function(name) => {
                let fname = name.to_ascii_lowercase();
                self.pos += 1; // consume Function token (incl. `(`)
                if self.depth >= MAX_VALUE_DEPTH {
                    // H19: skip the whole function iteratively;
                    // the empty keyword makes the value invalid.
                    self.skip_balanced();
                    return Some(CssValue::Keyword(String::new()));
                }
                self.depth += 1;
                let args = self.collect_args();
                self.depth -= 1;
                Some(finish_function(&fname, args))
            }
            Token::Delim(c) => {
                self.pos += 1;
                Some(CssValue::Keyword(c.to_string()))
            }
            Token::BadString | Token::BadUrl => {
                self.pos += 1;
                Some(CssValue::Keyword(String::new()))
            }
            _ => None,
        }
    }
}

fn finish_function(name: &str, args: Vec<CssValue>) -> CssValue {
    match name {
        "rgb" | "rgba" => {
            if let Some(c) = parse_rgb_args(name, &args) {
                return CssValue::Color(c);
            }
            CssValue::Function(name.to_string(), args)
        }
        "hsl" | "hsla" => {
            if let Some(c) = parse_hsl_args(&args) {
                return CssValue::Color(c);
            }
            CssValue::Function(name.to_string(), args)
        }
        "var" => {
            // var(--x) or var(--x, fallback...)
            if let Some(first) = args.first() {
                if let CssValue::Keyword(k) = first {
                    if let Some(varname) = k.strip_prefix("--") {
                        if args.len() == 1 {
                            return CssValue::Var(format!("--{varname}"));
                        }
                        let fallback = if args.len() == 2 {
                            args[1].clone()
                        } else {
                            CssValue::List(args[1..].to_vec())
                        };
                        return CssValue::Function(
                            "var".to_string(),
                            vec![CssValue::Var(format!("--{varname}")), fallback],
                        );
                    }
                }
            }
            CssValue::Function(name.to_string(), args)
        }
        _ => CssValue::Function(name.to_string(), args),
    }
}

fn component_number(v: &CssValue) -> Option<f64> {
    match v {
        CssValue::Number(n) => Some(*n),
        CssValue::Percentage(p) => Some(*p),
        _ => None,
    }
}

fn parse_rgb_args(_name: &str, args: &[CssValue]) -> Option<Color> {
    if args.len() < 3 {
        return None;
    }
    // Support "rgb(1 2 3 / 0.5)" style: '/' is a Keyword("/") component.
    let mut nums: Vec<f64> = Vec::new();
    let mut alpha = 1.0f32;
    let mut after_slash = false;
    for a in args {
        if let CssValue::Keyword(k) = a {
            if k == "/" {
                after_slash = true;
                continue;
            }
        }
        let is_pct = matches!(a, CssValue::Percentage(_));
        let n = component_number(a)?;
        if after_slash {
            alpha = if is_pct { (n / 100.0) as f32 } else { n as f32 };
        } else if nums.len() >= 3 {
            // Comma form rgb(r,g,b,a): 4th component is alpha.
            alpha = if is_pct { (n / 100.0) as f32 } else { n as f32 };
        } else {
            nums.push(if is_pct { n * 255.0 / 100.0 } else { n });
        }
    }
    if nums.len() < 3 {
        return None;
    }
    Some(Color::rgba(
        nums[0].round().clamp(0.0, 255.0) as u8,
        nums[1].round().clamp(0.0, 255.0) as u8,
        nums[2].round().clamp(0.0, 255.0) as u8,
        alpha,
    ))
}

fn parse_hsl_args(args: &[CssValue]) -> Option<Color> {
    if args.len() < 3 {
        return None;
    }
    let mut nums: Vec<f64> = Vec::new();
    let mut alpha = 1.0f32;
    let mut after_slash = false;
    for a in args {
        if let CssValue::Keyword(k) = a {
            if k == "/" {
                after_slash = true;
                continue;
            }
        }
        let is_pct = matches!(a, CssValue::Percentage(_));
        let n = component_number(a)?;
        if after_slash {
            alpha = if is_pct { (n / 100.0) as f32 } else { n as f32 };
        } else if nums.len() >= 3 {
            alpha = if is_pct { (n / 100.0) as f32 } else { n as f32 };
        } else {
            nums.push(n);
        }
    }
    if nums.len() < 3 {
        return None;
    }
    let h = ((nums[0] % 360.0) + 360.0) % 360.0 / 360.0;
    let s = (nums[1] / 100.0).clamp(0.0, 1.0);
    let l = (nums[2] / 100.0).clamp(0.0, 1.0);
    let (r, g, b) = hsl_to_rgb(h, s, l);
    Some(Color::rgba(r, g, b, alpha))
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |t: f64| -> u8 {
        let mut t = t;
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        let c = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (c * 255.0).round().clamp(0.0, 255.0) as u8
    };
    (f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

fn named_color(name: &str) -> Option<Color> {
    if name == "transparent" {
        return Some(Color::rgba(0, 0, 0, 0.0));
    }
    NAMED_COLORS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, (r, g, b))| Color::rgb(*r, *g, *b))
}

fn parse_hex_color(hex: &str) -> Option<Color> {
    let h = hex.as_bytes();
    let nib = |i: usize| -> Option<u8> {
        (h.get(i)?).is_ascii_hexdigit().then(|| {
            let c = *h.get(i).unwrap() as char;
            c.to_digit(16).unwrap() as u8
        })
    };
    let dup = |i: usize| -> Option<u8> {
        let n = nib(i)?;
        Some(n * 16 + n)
    };
    let pair = |i: usize| -> Option<u8> {
        Some(nib(i)? * 16 + nib(i + 1)?)
    };
    match h.len() {
        3 => Some(Color::rgb(dup(0)?, dup(1)?, dup(2)?)),
        4 => Some(Color::rgba(dup(0)?, dup(1)?, dup(2)?, dup(3)? as f32 / 15.0)),
        6 => Some(Color::rgb(pair(0)?, pair(2)?, pair(4)?)),
        8 => Some(Color::rgba(pair(0)?, pair(2)?, pair(4)?, pair(6)? as f32 / 255.0)),
        _ => None,
    }
}

/// Parse a color from any CSS color syntax: `#hex`, named color,
/// `rgb()/rgba()/hsl()/hsla()`. Returns `None` when not a color.
pub fn parse_color(input: &str) -> Option<Color> {
    let v = CssValue::parse(input.trim());
    match v {
        CssValue::Color(c) => Some(c),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse_color("#f00"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(parse_color("#ff000080"), Some(Color::rgba(255, 0, 0, 128.0 / 255.0)));
        assert_eq!(parse_color("rgb(1, 2, 3)"), Some(Color::rgb(1, 2, 3)));
        assert_eq!(parse_color("rgba(1,2,3,0.5)"), Some(Color::rgba(1, 2, 3, 0.5)));
        assert_eq!(parse_color("hsl(0, 100%, 50%)"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(parse_color("red"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(parse_color("transparent"), Some(Color::rgba(0, 0, 0, 0.0)));
        assert_eq!(parse_color("notacolor"), None);
        assert_eq!(parse_color("#12345"), None);
    }

    #[test]
    fn values() {
        assert_eq!(CssValue::parse("10px"), CssValue::Length(10.0, LengthUnit::Px));
        assert_eq!(CssValue::parse("50%"), CssValue::Percentage(50.0));
        assert_eq!(CssValue::parse("1.5"), CssValue::Number(1.5));
        assert_eq!(CssValue::parse("var(--x)"), CssValue::Var("--x".to_string()));
        assert!(matches!(CssValue::parse("var(--x, red)"), CssValue::Function(n, _) if n == "var"));
        assert_eq!(CssValue::parse("inherit"), CssValue::Inherit);
        assert_eq!(CssValue::parse("url(a.png)"), CssValue::Url("a.png".to_string()));
        assert_eq!(CssValue::parse("\"hi\""), CssValue::Str("hi".to_string()));
        let list = CssValue::parse_list("Arial, sans-serif");
        assert_eq!(list.len(), 2);
    }

    // M203 A200-H19: deeply nested functions/groups degrade to
    // an invalid value, never a stack overflow; ordinary
    // nesting still parses.
    #[test]
    fn deeply_nested_values_are_capped_not_crashing() {
        let deep_fn = format!("{}1px{}", "calc(".repeat(50_000), ")".repeat(50_000));
        let v = CssValue::parse(&deep_fn);
        assert!(v.to_css().len() < 100_000, "serialization stays bounded");
        let deep_group = format!("calc({}1px{})", "(".repeat(50_000), ")".repeat(50_000));
        let v2 = CssValue::parse(&deep_group);
        assert!(v2.to_css().len() < 100_000);
        // A following component after the capped construct is
        // still reachable (skip consumed exactly one construct).
        let mixed = format!("{}1px{} 2px", "calc(".repeat(50_000), ")".repeat(50_000));
        assert_eq!(CssValue::parse_list(&mixed).len(), 2);
        assert_eq!(
            CssValue::parse("calc(calc(calc(1px)))").to_css(),
            "calc(calc(calc(1px)))"
        );
    }

    // M87: parenthesised groups survive parsing (needed for
    // calc precedence), and calc serializes space-joined —
    // the generic Function arm's `", "` was wrong for calc.
    #[test]
    fn groups_and_calc_serialization() {
        assert_eq!(
            CssValue::parse("calc((10px + 5px) * 2)"),
            CssValue::Function(
                "calc".to_string(),
                vec![
                    CssValue::Group(vec![
                        CssValue::Length(10.0, LengthUnit::Px),
                        CssValue::Keyword("+".to_string()),
                        CssValue::Length(5.0, LengthUnit::Px),
                    ]),
                    CssValue::Keyword("*".to_string()),
                    CssValue::Number(2.0),
                ]
            )
        );
        assert_eq!(
            CssValue::parse("calc(100% - 20px)").to_css(),
            "calc(100% - 20px)"
        );
        assert_eq!(
            CssValue::parse("calc((10px + 5px) * 2)").to_css(),
            "calc((10px + 5px) * 2)"
        );
        // Comma-joined functions are untouched (`rgb()` folds
        // into a Color, so `translate()` is the witness).
        assert_eq!(
            CssValue::parse("translate(10px, 20px)").to_css(),
            "translate(10px, 20px)"
        );
    }
}
