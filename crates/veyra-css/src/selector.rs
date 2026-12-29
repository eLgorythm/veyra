//! Selector AST + parsing (no matching here, no regex).
//! Grammar: Selectors 4 subset (M264: state pseudos, complex
//! `:is`/`:where`/`:not`, relative `:has`). Namespaces (`*|div`)
//! are rejected as a parse error (documented gap).
use crate::error::CssError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttrOp {
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttrSelector {
    pub name: String,
    pub op: Option<AttrOp>,
    pub value: Option<String>,
    pub case_insensitive: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PseudoClass {
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    NthChild(i32, i32),
    NthLastChild(i32, i32),
    NthOfType(i32, i32),
    NthLastOfType(i32, i32),
    OnlyOfType,
    /// M264: complex selector list (Selectors 4). Specificity =
    /// max argument. Not forgiving: an invalid argument makes
    /// the whole selector invalid.
    Not(Vec<ComplexSelector>),
    /// M264: forgiving selector list; specificity = max argument.
    Is(Vec<ComplexSelector>),
    /// M264: forgiving selector list; specificity = zero.
    Where(Vec<ComplexSelector>),
    /// M264: relative selector list; specificity = max argument.
    Has(Vec<RelativeSelector>),
    // M264: interaction / form state.
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    Checked,
    Disabled,
    Enabled,
    Link,
    AnyLink,
    /// Privacy: never matches (Selectors 4 / HTML).
    Visited,
    Target,
    Lang(String),
    Dir(String),
    Root,
    Empty,
    Modal,
    Defined,
    PopoverOpen,
    Fullscreen,
    // M252: form validity + sibling pseudos.
    Valid,
    Invalid,
    UserValid,
    UserInvalid,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Default,
    Indeterminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PseudoElement {
    Before,
    After,
    Backdrop,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeSelector {
    Universal,
    Tag(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompoundSelector {
    pub type_selector: Option<TypeSelector>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSelector>,
    pub pseudo_classes: Vec<PseudoClass>,
    pub pseudo_element: Option<PseudoElement>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    AdjacentSibling,
    GeneralSibling,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComplexSelector {
    pub parts: Vec<(Option<Combinator>, CompoundSelector)>,
}

/// M264: one `:has()` argument — a complex selector anchored to
/// the scoping element by `combinator` (Descendant when omitted,
/// per Selectors 4 relative-selector desugaring `:scope <comb>
/// <complex>`).
#[derive(Debug, Clone, PartialEq)]
pub struct RelativeSelector {
    pub combinator: Combinator,
    pub complex: ComplexSelector,
}

impl RelativeSelector {
    pub fn to_css(&self) -> String {
        match self.combinator {
            Combinator::Descendant => self.complex.to_css(),
            Combinator::Child => format!("> {}", self.complex.to_css()),
            Combinator::AdjacentSibling => format!("+ {}", self.complex.to_css()),
            Combinator::GeneralSibling => format!("~ {}", self.complex.to_css()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectorList(pub Vec<ComplexSelector>);

impl SelectorList {
    pub fn parse(input: &str) -> Result<SelectorList, CssError> {
        let mut p = SelParser { chars: input.chars().collect(), pos: 0, depth: 0 };
        p.parse_list()
    }
    pub fn specificity(&self) -> (u32, u32, u32) {
        self.0.iter().map(|c| c.specificity()).max().unwrap_or((0, 0, 0))
    }
    pub fn to_css(&self) -> String {
        self.0.iter().map(|c| c.to_css()).collect::<Vec<_>>().join(", ")
    }
}

impl ComplexSelector {
    pub fn specificity(&self) -> (u32, u32, u32) {
        let mut a = 0u32;
        let mut b = 0u32;
        let mut c = 0u32;
        for (_, comp) in &self.parts {
            comp.add_specificity(&mut a, &mut b, &mut c);
        }
        (a, b, c)
    }
    pub fn to_css(&self) -> String {
        let mut out = String::new();
        for (i, (comb, comp)) in self.parts.iter().enumerate() {
            if i > 0 {
                match comb {
                    Some(Combinator::Descendant) => out.push(' '),
                    Some(Combinator::Child) => out.push_str(" > "),
                    Some(Combinator::AdjacentSibling) => out.push_str(" + "),
                    Some(Combinator::GeneralSibling) => out.push_str(" ~ "),
                    None => {}
                }
            }
            out.push_str(&comp.to_css());
        }
        out
    }
}

fn max_arg_specificity(args: &[ComplexSelector], depth: usize) -> (u32, u32, u32) {
    let refs: Vec<&ComplexSelector> = args.iter().collect();
    max_arg_specificity_refs(&refs, depth)
}

fn max_arg_specificity_refs(args: &[&ComplexSelector], depth: usize) -> (u32, u32, u32) {
    if depth > MAX_NOT_DEPTH {
        return (0, 0, 0);
    }
    args.iter()
        .map(|complex| {
            let (mut a, mut b, mut c) = (0, 0, 0);
            for (_, comp) in &complex.parts {
                comp.add_specificity_depth(&mut a, &mut b, &mut c, depth);
            }
            (a, b, c)
        })
        .max()
        .unwrap_or((0, 0, 0))
}

impl CompoundSelector {
    fn add_specificity(&self, a: &mut u32, b: &mut u32, c: &mut u32) {
        self.add_specificity_depth(a, b, c, 0);
    }

    fn add_specificity_depth(&self, a: &mut u32, b: &mut u32, c: &mut u32, depth: usize) {
        if depth > MAX_NOT_DEPTH {
            return;
        }
        if self.id.is_some() {
            *a += 1;
        }
        *b += self.classes.len() as u32 + self.attrs.len() as u32;
        for pc in &self.pseudo_classes {
            match pc {
                // M264 Selectors 4: :is/:not/:has contribute the
                // specificity of their most specific argument
                // (the pseudo-class itself adds nothing);
                // :where contributes zero.
                PseudoClass::Not(args) | PseudoClass::Is(args) => {
                    let (ia, ib, ic) = max_arg_specificity(args, depth + 1);
                    *a += ia;
                    *b += ib;
                    *c += ic;
                }
                PseudoClass::Has(args) => {
                    let complexes: Vec<&ComplexSelector> =
                        args.iter().map(|r| &r.complex).collect();
                    let (ia, ib, ic) = max_arg_specificity_refs(&complexes, depth + 1);
                    *a += ia;
                    *b += ib;
                    *c += ic;
                }
                PseudoClass::Where(_) => {}
                _ => *b += 1,
            }
        }
        match &self.type_selector {
            Some(TypeSelector::Tag(_)) => *c += 1,
            _ => {}
        }
        if self.pseudo_element.is_some() {
            *c += 1;
        }
    }
    pub fn to_css(&self) -> String {
        self.to_css_depth(0)
    }

    fn to_css_depth(&self, depth: usize) -> String {
        let mut out = String::new();
        if depth > MAX_NOT_DEPTH {
            return out;
        }
        match &self.type_selector {
            Some(TypeSelector::Universal) => out.push('*'),
            Some(TypeSelector::Tag(t)) => out.push_str(t),
            None => {}
        }
        if let Some(id) = &self.id {
            out.push('#');
            out.push_str(id);
        }
        for cl in &self.classes {
            out.push('.');
            out.push_str(cl);
        }
        for attr in &self.attrs {
            out.push('[');
            out.push_str(&attr.name);
            if let Some(op) = &attr.op {
                out.push_str(match op {
                    AttrOp::Equals => "=",
                    AttrOp::Includes => "~=",
                    AttrOp::DashMatch => "|=",
                    AttrOp::Prefix => "^=",
                    AttrOp::Suffix => "$=",
                    AttrOp::Substring => "*=",
                });
                if let Some(v) = &attr.value {
                    out.push('"');
                    out.push_str(v);
                    out.push('"');
                }
            }
            if attr.case_insensitive {
                out.push_str(" i");
            }
            out.push(']');
        }
        for pc in &self.pseudo_classes {
            out.push(':');
            out.push_str(&match pc {
                PseudoClass::FirstChild => "first-child".to_string(),
                PseudoClass::LastChild => "last-child".to_string(),
                PseudoClass::OnlyChild => "only-child".to_string(),
                PseudoClass::FirstOfType => "first-of-type".to_string(),
                PseudoClass::LastOfType => "last-of-type".to_string(),
                PseudoClass::NthChild(a, b) => format!("nth-child({})", nth_to_string(*a, *b)),
                PseudoClass::NthLastChild(a, b) => format!("nth-last-child({})", nth_to_string(*a, *b)),
                PseudoClass::NthOfType(a, b) => format!("nth-of-type({})", nth_to_string(*a, *b)),
                PseudoClass::NthLastOfType(a, b) => {
                    format!("nth-last-of-type({})", nth_to_string(*a, *b))
                }
                PseudoClass::OnlyOfType => "only-of-type".to_string(),
                PseudoClass::Not(args) => format!(
                    "not({})",
                    args.iter().map(|c| c.to_css()).collect::<Vec<_>>().join(", ")
                ),
                PseudoClass::Is(args) => format!(
                    "is({})",
                    args.iter().map(|c| c.to_css()).collect::<Vec<_>>().join(", ")
                ),
                PseudoClass::Where(args) => format!(
                    "where({})",
                    args.iter().map(|c| c.to_css()).collect::<Vec<_>>().join(", ")
                ),
                PseudoClass::Has(args) => format!(
                    "has({})",
                    args.iter().map(|r| r.to_css()).collect::<Vec<_>>().join(", ")
                ),
                PseudoClass::Hover => "hover".to_string(),
                PseudoClass::Active => "active".to_string(),
                PseudoClass::Focus => "focus".to_string(),
                PseudoClass::FocusVisible => "focus-visible".to_string(),
                PseudoClass::FocusWithin => "focus-within".to_string(),
                PseudoClass::Checked => "checked".to_string(),
                PseudoClass::Disabled => "disabled".to_string(),
                PseudoClass::Enabled => "enabled".to_string(),
                PseudoClass::Link => "link".to_string(),
                PseudoClass::AnyLink => "any-link".to_string(),
                PseudoClass::Visited => "visited".to_string(),
                PseudoClass::Target => "target".to_string(),
                PseudoClass::Lang(l) => format!("lang({l})"),
                PseudoClass::Dir(d) => format!("dir({d})"),
                PseudoClass::Root => "root".to_string(),
                PseudoClass::Empty => "empty".to_string(),
                PseudoClass::Modal => "modal".to_string(),
                PseudoClass::PopoverOpen => "popover-open".to_string(),
                PseudoClass::Fullscreen => "fullscreen".to_string(),
                PseudoClass::Defined => "defined".to_string(),
                PseudoClass::Valid => "valid".to_string(),
                PseudoClass::Invalid => "invalid".to_string(),
                PseudoClass::UserValid => "user-valid".to_string(),
                PseudoClass::UserInvalid => "user-invalid".to_string(),
                PseudoClass::Required => "required".to_string(),
                PseudoClass::Optional => "optional".to_string(),
                PseudoClass::ReadOnly => "read-only".to_string(),
                PseudoClass::ReadWrite => "read-write".to_string(),
                PseudoClass::PlaceholderShown => "placeholder-shown".to_string(),
                PseudoClass::Default => "default".to_string(),
                PseudoClass::Indeterminate => "indeterminate".to_string(),
            });
        }
        if let Some(pe) = &self.pseudo_element {
            out.push_str(match pe {
                PseudoElement::Before => "::before",
                PseudoElement::After => "::after",
                PseudoElement::Backdrop => "::backdrop",
            });
        }
        out
    }
}

fn nth_to_string(a: i32, b: i32) -> String {
    if a == 0 {
        return format!("{b}");
    }
    let a_str = match a {
        1 => "n".to_string(),
        -1 => "-n".to_string(),
        _ => format!("{a}n"),
    };
    if b == 0 {
        a_str
    } else if b > 0 {
        format!("{a_str}+{b}")
    } else {
        format!("{a_str}{b}")
    }
}

/// Parse An+B: "odd"→(2,1) "even"→(2,0) "n"→(1,0) "2n+1"→(2,1) "-n+3"→(-1,3) "5"→(0,5).
pub fn parse_nth(input: &str) -> Option<(i32, i32)> {
    let s: String = input.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    if s == "odd" {
        return Some((2, 1));
    }
    if s == "even" {
        return Some((2, 0));
    }
    if !s.contains('n') {
        return s.parse::<i32>().ok().map(|b| (0, b));
    }
    let (a_part, b_part) = s.split_once('n')?;
    let a: i32 = match a_part {
        "" | "+" => 1,
        "-" => -1,
        _ => a_part.parse().ok()?,
    };
    let b: i32 = match b_part {
        "" => 0,
        _ => {
            let t = b_part.strip_prefix('+').unwrap_or(b_part);
            t.parse().ok()?
        }
    };
    Some((a, b))
}

/// M203 A200-H19: maximum `:not()` nesting depth. Beyond this
/// the selector is a parse error, never a stack overflow.
pub const MAX_NOT_DEPTH: usize = 64;

struct SelParser {
    chars: Vec<char>,
    pos: usize,
    /// `:not()` nesting depth (H19 cap).
    depth: usize,
}

impl SelParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.pos + n).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }
    fn skip_ws(&mut self) -> bool {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
        self.pos != start
    }
    fn err(&self, msg: &str) -> CssError {
        CssError::new(msg, self.pos)
    }

    fn parse_ident(&mut self) -> Result<String, CssError> {
        let mut out = String::new();
        // Optional leading '-'
        if self.peek() == Some('-') {
            out.push('-');
            self.pos += 1;
        }
        // Escape or name-start
        match self.peek() {
            Some('\\') => {
                self.pos += 1;
                match self.consume_escape_char()? {
                    Some(ch) => out.push(ch),
                    None => return Err(self.err("invalid escape in identifier")),
                }
            }
            Some(c) if is_ident_start(c) => {
                out.push(c);
                self.pos += 1;
            }
            _ => return Err(self.err("expected identifier")),
        }
        loop {
            match self.peek() {
                Some(c) if is_ident_char(c) => {
                    out.push(c);
                    self.pos += 1;
                }
                Some('\\') => {
                    self.pos += 1;
                    match self.consume_escape_char()? {
                        Some(ch) => out.push(ch),
                        None => break,
                    }
                }
                _ => break,
            }
        }
        if out == "-" || out.is_empty() {
            return Err(self.err("expected identifier"));
        }
        Ok(out)
    }

    /// After a `\` has been consumed; returns the decoded char.
    fn consume_escape_char(&mut self) -> Result<Option<char>, CssError> {
        match self.peek() {
            None => Ok(Some('\u{FFFD}')),
            Some(c) if c.is_ascii_hexdigit() => {
                let mut value: u32 = 0;
                let mut count = 0;
                while count < 6 {
                    match self.peek() {
                        Some(h) if h.is_ascii_hexdigit() => {
                            value = value * 16 + h.to_digit(16).unwrap_or(0);
                            self.pos += 1;
                            count += 1;
                        }
                        _ => break,
                    }
                }
                if matches!(self.peek(), Some(c) if c.is_whitespace()) {
                    self.pos += 1;
                    if self.chars.get(self.pos.wrapping_sub(1)).copied() == Some('\r')
                        && self.peek() == Some('\n')
                    {
                        self.pos += 1;
                    }
                }
                if value == 0 || value > 0x10FFFF || (0xD800..0xE000).contains(&value) {
                    Ok(Some('\u{FFFD}'))
                } else {
                    Ok(char::from_u32(value))
                }
            }
            Some(c) if c == '\n' || c == '\r' || c == '\u{000C}' => Ok(None),
            Some(c) => {
                self.pos += 1;
                Ok(Some(c))
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, CssError> {
        let quote = self.bump().ok_or_else(|| self.err("expected string"))?;
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated string in selector")),
                Some(c) if c == quote => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some('\n') | Some('\r') => return Err(self.err("newline in string")),
                Some('\\') => {
                    self.pos += 1;
                    match self.consume_escape_char()? {
                        Some(ch) => out.push(ch),
                        None => {}
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    fn parse_list(&mut self) -> Result<SelectorList, CssError> {
        let mut list = Vec::new();
        self.skip_ws();
        if self.peek().is_none() {
            return Err(self.err("empty selector"));
        }
        loop {
            let complex = self.parse_complex()?;
            list.push(complex);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek().is_none() {
                        return Err(self.err("trailing comma in selector list"));
                    }
                }
                None => break,
                Some(c) => return Err(self.err(&format!("unexpected `{c}` in selector list"))),
            }
        }
        Ok(SelectorList(list))
    }

    /// M264: selector list inside `:is`/`:where`/`:not` (`(` already
    /// consumed, consumes the closing `)`). Forgiving lists
    /// (`:is`/`:where`) drop invalid arguments; `:not` propagates
    /// the error. An empty list is always invalid; a forgiving
    /// list whose arguments are all invalid yields an empty vec
    /// (matches nothing, still a valid selector).
    fn parse_selector_list_arg(
        &mut self,
        forgiving: bool,
    ) -> Result<Vec<ComplexSelector>, CssError> {
        let mut out = Vec::new();
        let mut saw_any = false;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(')') => {
                    self.pos += 1;
                    if !saw_any {
                        return Err(self.err("empty selector list argument"));
                    }
                    return Ok(out);
                }
                None => return Err(self.err("unterminated functional pseudo-class")),
                _ => {}
            }
            saw_any = true;
            let start = self.pos;
            match self.parse_complex() {
                Ok(complex) if !complex_has_pseudo_element(&complex) => out.push(complex),
                Ok(_) if forgiving => {}
                Ok(_) => {
                    return Err(self.err("pseudo-elements are not allowed here"));
                }
                Err(e) => {
                    if !forgiving {
                        return Err(e);
                    }
                    self.pos = start;
                    self.recover_to_list_sep()?;
                }
            }
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.pos += 1;
                }
                Some(')') => {}
                _ => {
                    if !forgiving {
                        return Err(self.err("expected `,` or `)` in selector list argument"));
                    }
                    self.recover_to_list_sep()?;
                    if self.peek() == Some(',') {
                        self.pos += 1;
                    }
                }
            }
        }
    }

    /// M264: relative selector list inside `:has` (`(` consumed,
    /// consumes `)`). Not forgiving; `:has` inside `:has` and
    /// pseudo-elements are invalid.
    fn parse_relative_list(&mut self) -> Result<Vec<RelativeSelector>, CssError> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(')') => {
                    self.pos += 1;
                    if out.is_empty() {
                        return Err(self.err("empty :has() argument"));
                    }
                    return Ok(out);
                }
                None => return Err(self.err("unterminated :has()")),
                _ => {}
            }
            let combinator = match self.peek() {
                Some('>') => {
                    self.pos += 1;
                    Combinator::Child
                }
                Some('+') => {
                    self.pos += 1;
                    Combinator::AdjacentSibling
                }
                Some('~') => {
                    self.pos += 1;
                    Combinator::GeneralSibling
                }
                _ => Combinator::Descendant,
            };
            self.skip_ws();
            let complex = self.parse_complex()?;
            if complex_has_pseudo_element(&complex) {
                return Err(self.err("pseudo-elements are not allowed in :has()"));
            }
            if complex_contains_has(&complex) {
                return Err(self.err(":has() cannot be nested inside :has()"));
            }
            out.push(RelativeSelector { combinator, complex });
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.pos += 1;
                }
                Some(')') => {}
                _ => return Err(self.err("expected `,` or `)` in :has() argument")),
            }
        }
    }

    /// Forgiving-list recovery: skip to the next top-level `,` or
    /// `)` (not consumed), honoring nested parens/brackets/strings.
    fn recover_to_list_sep(&mut self) -> Result<(), CssError> {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated functional pseudo-class")),
                Some('"') | Some('\'') => {
                    self.parse_string()?;
                }
                Some('(') | Some('[') => {
                    depth += 1;
                    self.pos += 1;
                }
                Some(')') if depth == 0 => return Ok(()),
                Some(')') | Some(']') => {
                    depth = depth.saturating_sub(1);
                    self.pos += 1;
                }
                Some(',') if depth == 0 => return Ok(()),
                Some(_) => {
                    self.pos += 1;
                }
            }
        }
    }

    fn parse_complex(&mut self) -> Result<ComplexSelector, CssError> {
        let mut parts = Vec::new();
        let first = self.parse_compound()?;
        parts.push((None, first));
        loop {
            let had_ws = self.skip_ws();
            match self.peek() {
                Some('>') => {
                    self.pos += 1;
                    self.skip_ws();
                    let comp = self.parse_compound()?;
                    parts.push((Some(Combinator::Child), comp));
                }
                Some('+') => {
                    self.pos += 1;
                    self.skip_ws();
                    let comp = self.parse_compound()?;
                    parts.push((Some(Combinator::AdjacentSibling), comp));
                }
                Some('~') => {
                    self.pos += 1;
                    self.skip_ws();
                    let comp = self.parse_compound()?;
                    parts.push((Some(Combinator::GeneralSibling), comp));
                }
                Some(',') | Some(')') | None => break,
                Some(_) if had_ws => {
                    let comp = self.parse_compound()?;
                    parts.push((Some(Combinator::Descendant), comp));
                }
                Some(c) => return Err(self.err(&format!("unexpected `{c}` in selector"))),
            }
        }
        Ok(ComplexSelector { parts })
    }

    fn parse_compound(&mut self) -> Result<CompoundSelector, CssError> {
        let mut comp = CompoundSelector::default();
        // Optional type / universal
        match self.peek() {
            Some('*') => {
                self.pos += 1;
                if self.peek() == Some('|') {
                    return Err(self.err("namespaces in selectors are not supported"));
                }
                comp.type_selector = Some(TypeSelector::Universal);
            }
            Some(c) if is_ident_start(c) || c == '-' || c == '\\' => {
                let name = self.parse_ident()?;
                if self.peek() == Some('|') {
                    return Err(self.err("namespaces in selectors are not supported"));
                }
                comp.type_selector = Some(TypeSelector::Tag(name.to_ascii_lowercase()));
            }
            _ => {}
        }
        loop {
            match self.peek() {
                Some('#') => {
                    self.pos += 1;
                    let id = self.parse_ident()?;
                    if comp.id.is_some() {
                        return Err(self.err("multiple ids in compound selector"));
                    }
                    comp.id = Some(id);
                }
                Some('.') => {
                    self.pos += 1;
                    let class = self.parse_ident()?;
                    comp.classes.push(class);
                }
                Some('[') => {
                    let attr = self.parse_attr()?;
                    comp.attrs.push(attr);
                }
                Some(':') => {
                    if self.peek_at(1) == Some(':') {
                        self.pos += 2;
                        let name = self.parse_ident()?.to_ascii_lowercase();
                        let pe = match name.as_str() {
                            "before" => PseudoElement::Before,
                            "after" => PseudoElement::After,
                            "backdrop" => PseudoElement::Backdrop,
                            _ => return Err(self.err(&format!("unknown pseudo-element `::{name}`"))),
                        };
                        if comp.pseudo_element.is_some() {
                            return Err(self.err("multiple pseudo-elements"));
                        }
                        comp.pseudo_element = Some(pe);
                        // Pseudo-element must be last.
                        return Ok(comp);
                    }
                    self.pos += 1;
                    let name = self.parse_ident()?.to_ascii_lowercase();
                    match name.as_str() {
                        "before" => {
                            comp.pseudo_element = Some(PseudoElement::Before);
                            return Ok(comp);
                        }
                        "after" => {
                            comp.pseudo_element = Some(PseudoElement::After);
                            return Ok(comp);
                        }
                        "first-child" => comp.pseudo_classes.push(PseudoClass::FirstChild),
                        "last-child" => comp.pseudo_classes.push(PseudoClass::LastChild),
                        "only-child" => comp.pseudo_classes.push(PseudoClass::OnlyChild),
                        "first-of-type" => comp.pseudo_classes.push(PseudoClass::FirstOfType),
                        "last-of-type" => comp.pseudo_classes.push(PseudoClass::LastOfType),
                        "root" => comp.pseudo_classes.push(PseudoClass::Root),
                        "empty" => comp.pseudo_classes.push(PseudoClass::Empty),
                        "modal" => comp.pseudo_classes.push(PseudoClass::Modal),
                        "popover-open" => {
                            comp.pseudo_classes.push(PseudoClass::PopoverOpen)
                        }
                        "fullscreen" => comp.pseudo_classes.push(PseudoClass::Fullscreen),
                        "defined" => comp.pseudo_classes.push(PseudoClass::Defined),
                        "valid" => comp.pseudo_classes.push(PseudoClass::Valid),
                        "invalid" => comp.pseudo_classes.push(PseudoClass::Invalid),
                        "user-valid" => comp.pseudo_classes.push(PseudoClass::UserValid),
                        "user-invalid" => comp.pseudo_classes.push(PseudoClass::UserInvalid),
                        "required" => comp.pseudo_classes.push(PseudoClass::Required),
                        "optional" => comp.pseudo_classes.push(PseudoClass::Optional),
                        "read-only" => comp.pseudo_classes.push(PseudoClass::ReadOnly),
                        "read-write" => comp.pseudo_classes.push(PseudoClass::ReadWrite),
                        "placeholder-shown" => {
                            comp.pseudo_classes.push(PseudoClass::PlaceholderShown)
                        }
                        "default" => comp.pseudo_classes.push(PseudoClass::Default),
                        "indeterminate" => {
                            comp.pseudo_classes.push(PseudoClass::Indeterminate)
                        }
                        "only-of-type" => comp.pseudo_classes.push(PseudoClass::OnlyOfType),
                        "hover" => comp.pseudo_classes.push(PseudoClass::Hover),
                        "active" => comp.pseudo_classes.push(PseudoClass::Active),
                        "focus" => comp.pseudo_classes.push(PseudoClass::Focus),
                        "focus-visible" => comp.pseudo_classes.push(PseudoClass::FocusVisible),
                        "focus-within" => comp.pseudo_classes.push(PseudoClass::FocusWithin),
                        "checked" => comp.pseudo_classes.push(PseudoClass::Checked),
                        "disabled" => comp.pseudo_classes.push(PseudoClass::Disabled),
                        "enabled" => comp.pseudo_classes.push(PseudoClass::Enabled),
                        "link" => comp.pseudo_classes.push(PseudoClass::Link),
                        "any-link" => comp.pseudo_classes.push(PseudoClass::AnyLink),
                        "visited" => comp.pseudo_classes.push(PseudoClass::Visited),
                        "target" => comp.pseudo_classes.push(PseudoClass::Target),
                        "lang" | "dir" => {
                            self.skip_ws();
                            if self.bump() != Some('(') {
                                return Err(self.err("expected `(` after functional pseudo-class"));
                            }
                            self.skip_ws();
                            let arg = match self.peek() {
                                Some('"') | Some('\'') => self.parse_string()?,
                                _ => self.parse_ident()?,
                            };
                            self.skip_ws();
                            if self.bump() != Some(')') {
                                return Err(self.err("expected `)` after pseudo-class argument"));
                            }
                            let arg = arg.to_ascii_lowercase();
                            if name == "dir" && arg != "ltr" && arg != "rtl" {
                                return Err(self.err(":dir() takes ltr or rtl"));
                            }
                            comp.pseudo_classes.push(if name == "lang" {
                                PseudoClass::Lang(arg)
                            } else {
                                PseudoClass::Dir(arg)
                            });
                        }
                        "is" | "where" | "not" | "has" => {
                            self.skip_ws();
                            if self.bump() != Some('(') {
                                return Err(self.err("expected `(` after functional pseudo-class"));
                            }
                            if self.depth >= MAX_NOT_DEPTH {
                                return Err(self.err("functional pseudo-class nested too deep"));
                            }
                            self.depth += 1;
                            let parsed = match name.as_str() {
                                "has" => self.parse_relative_list().map(|args| {
                                    PseudoClass::Has(args)
                                }),
                                "not" => self
                                    .parse_selector_list_arg(false)
                                    .map(PseudoClass::Not),
                                "is" => self
                                    .parse_selector_list_arg(true)
                                    .map(PseudoClass::Is),
                                _ => self
                                    .parse_selector_list_arg(true)
                                    .map(PseudoClass::Where),
                            };
                            self.depth -= 1;
                            comp.pseudo_classes.push(parsed?);
                        }
                        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                            self.skip_ws();
                            if self.bump() != Some('(') {
                                return Err(self.err("expected `(` after nth pseudo-class"));
                            }
                            let inner = self.read_until_paren()?;
                            let (a, b) = parse_nth(&inner)
                                .ok_or_else(|| self.err("invalid An+B in nth pseudo-class"))?;
                            let pc = match name.as_str() {
                                "nth-child" => PseudoClass::NthChild(a, b),
                                "nth-last-child" => PseudoClass::NthLastChild(a, b),
                                "nth-last-of-type" => PseudoClass::NthLastOfType(a, b),
                                _ => PseudoClass::NthOfType(a, b),
                            };
                            comp.pseudo_classes.push(pc);
                        }
                        _ => return Err(self.err(&format!("unknown pseudo-class `:{name}`"))),
                    }
                }
                _ => break,
            }
        }
        if comp.type_selector.is_none()
            && comp.id.is_none()
            && comp.classes.is_empty()
            && comp.attrs.is_empty()
            && comp.pseudo_classes.is_empty()
            && comp.pseudo_element.is_none()
        {
            return Err(self.err("empty compound selector"));
        }
        Ok(comp)
    }

    /// Read until the matching `)` (cursor is just after `(`); consumes the `)`.
    fn read_until_paren(&mut self) -> Result<String, CssError> {
        let mut out = String::new();
        let mut depth = 1usize;
        loop {
            match self.bump() {
                None => return Err(self.err("unterminated `(` in pseudo-class")),
                Some('(') => {
                    depth += 1;
                    out.push('(');
                }
                Some(')') => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                    out.push(')');
                }
                Some(c) => out.push(c),
            }
        }
    }

    fn parse_attr(&mut self) -> Result<AttrSelector, CssError> {
        // '[' already peeked
        self.pos += 1;
        self.skip_ws();
        let name = self.parse_ident()?.to_ascii_lowercase();
        self.skip_ws();
        let op = match self.peek() {
            Some('=') => {
                self.pos += 1;
                Some(AttrOp::Equals)
            }
            Some('~') if self.peek_at(1) == Some('=') => {
                self.pos += 2;
                Some(AttrOp::Includes)
            }
            Some('|') if self.peek_at(1) == Some('=') => {
                self.pos += 2;
                Some(AttrOp::DashMatch)
            }
            Some('^') if self.peek_at(1) == Some('=') => {
                self.pos += 2;
                Some(AttrOp::Prefix)
            }
            Some('$') if self.peek_at(1) == Some('=') => {
                self.pos += 2;
                Some(AttrOp::Suffix)
            }
            Some('*') if self.peek_at(1) == Some('=') => {
                self.pos += 2;
                Some(AttrOp::Substring)
            }
            Some(']') => None,
            _ => return Err(self.err("expected attribute operator or `]`")),
        };
        let mut value = None;
        let mut case_insensitive = false;
        if op.is_some() {
            self.skip_ws();
            let v = match self.peek() {
                Some('"') | Some('\'') => self.parse_string()?,
                Some(_) => self.parse_ident()?,
                None => return Err(self.err("expected attribute value")),
            };
            value = Some(v);
            self.skip_ws();
            // Optional i/s flag
            if matches!(self.peek(), Some('i') | Some('I') | Some('s') | Some('S')) {
                // Flag must be a lone ident followed by ws or ']'
                let flag_pos = self.pos;
                let flag = self.parse_ident()?;
                if flag.eq_ignore_ascii_case("i") {
                    case_insensitive = true;
                } else if flag.eq_ignore_ascii_case("s") {
                    case_insensitive = false;
                } else {
                    self.pos = flag_pos;
                }
                self.skip_ws();
            }
        }
        if self.bump() != Some(']') {
            return Err(self.err("expected `]` in attribute selector"));
        }
        Ok(AttrSelector { name, op, value, case_insensitive })
    }
}

fn complex_has_pseudo_element(complex: &ComplexSelector) -> bool {
    complex.parts.iter().any(|(_, c)| c.pseudo_element.is_some())
}

fn complex_contains_has(complex: &ComplexSelector) -> bool {
    fn compound_contains_has(c: &CompoundSelector) -> bool {
        c.pseudo_classes.iter().any(|pc| match pc {
            PseudoClass::Has(_) => true,
            PseudoClass::Not(args) | PseudoClass::Is(args) | PseudoClass::Where(args) => {
                args.iter().any(complex_contains_has)
            }
            _ => false,
        })
    }
    complex.parts.iter().any(|(_, c)| compound_contains_has(c))
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || (c as u32) >= 0x80
}
fn is_ident_char(c: char) -> bool {
    is_ident_start(c) || c.is_ascii_digit() || c == '-'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinators_and_specificity() {
        let s = SelectorList::parse("div > p.intro + span ~ a").unwrap();
        assert_eq!(s.0[0].parts.len(), 4);
        assert_eq!(s.0[0].specificity(), (0, 1, 4));
        let s2 = SelectorList::parse("#a .b div").unwrap();
        assert_eq!(s2.specificity(), (1, 1, 1));
        assert_eq!(SelectorList::parse("*").unwrap().specificity(), (0, 0, 0));
        assert_eq!(SelectorList::parse("div::before").unwrap().specificity(), (0, 0, 2));
        assert_eq!(SelectorList::parse("div:not(.x)").unwrap().specificity(), (0, 1, 1));
    }

    #[test]
    fn attr_and_pseudo() {
        let s = SelectorList::parse("[href^=\"https\" i][data-x~=y]").unwrap();
        assert_eq!(s.0[0].parts[0].1.attrs.len(), 2);
        assert!(s.0[0].parts[0].1.attrs[0].case_insensitive);
        assert_eq!(SelectorList::parse("li:nth-child(2n+1)").unwrap().0[0].parts[0].1.pseudo_classes.len(), 1);
        assert!(SelectorList::parse("p:first-child, :root, :empty").is_ok());
        assert!(SelectorList::parse("div:unknown").is_err());
        assert!(SelectorList::parse("div::marker").is_err());
        assert!(SelectorList::parse("div | span").is_err());
    }

    #[test]
    fn nth_forms() {
        assert_eq!(parse_nth("odd"), Some((2, 1)));
        assert_eq!(parse_nth("even"), Some((2, 0)));
        assert_eq!(parse_nth("n"), Some((1, 0)));
        assert_eq!(parse_nth("2n+1"), Some((2, 1)));
        assert_eq!(parse_nth("-n+3"), Some((-1, 3)));
        assert_eq!(parse_nth("5"), Some((0, 5)));
        assert_eq!(parse_nth("3n-2"), Some((3, -2)));
        assert_eq!(parse_nth("bogus"), None);
    }

    // M203 A200-H19: 50k nested :not() is a parse error, not a
    // stack overflow (and not O(n^2) copying). M264: :not takes
    // a complex selector list (Selectors 4).
    #[test]
    fn deeply_nested_not_is_capped_not_crashing() {
        let deep = format!("{}div{}", ":not(".repeat(50_000), ")".repeat(50_000));
        assert!(SelectorList::parse(&deep).is_err());
        assert!(SelectorList::parse("div:not(:not(.x))").is_ok());
        assert!(SelectorList::parse("div:not(span > p)").is_ok());
        assert!(SelectorList::parse("div:not(.x, .y)").is_ok());
        assert!(SelectorList::parse("div:not()").is_err());
        assert!(SelectorList::parse("div:not(:bogus)").is_err());
        assert_eq!(
            SelectorList::parse("div:not(.x)").unwrap().to_css(),
            "div:not(.x)"
        );
    }

    #[test]
    fn m264_functional_specificity_and_forgiving() {
        // :is/:not/:has = max argument; :where = zero.
        assert_eq!(SelectorList::parse(":is(#a, .b)").unwrap().specificity(), (1, 0, 0));
        assert_eq!(SelectorList::parse(":where(#a, .b)").unwrap().specificity(), (0, 0, 0));
        assert_eq!(SelectorList::parse("div:not(#a)").unwrap().specificity(), (1, 0, 1));
        assert_eq!(SelectorList::parse("div:has(> .x)").unwrap().specificity(), (0, 1, 1));
        assert_eq!(SelectorList::parse(":hover:focus").unwrap().specificity(), (0, 2, 0));
        // Forgiving: invalid :is/:where arguments drop, valid stay.
        let s = SelectorList::parse(":is(.a, :bogus, div > )").unwrap();
        assert_eq!(s.to_css(), ":is(.a)");
        assert!(SelectorList::parse(":is(:bogus)").is_ok());
        assert!(SelectorList::parse(":is()").is_err());
        assert!(SelectorList::parse(":has(:has(.x))").is_err());
        assert!(SelectorList::parse(":has(> .x, + .y, .z)").is_ok());
        assert_eq!(
            SelectorList::parse("div:has(> .x)").unwrap().to_css(),
            "div:has(> .x)"
        );
        assert!(SelectorList::parse("a:any-link:visited").is_ok());
        assert!(SelectorList::parse(":lang(en):dir(rtl)").is_ok());
        assert!(SelectorList::parse(":dir(sideways)").is_err());
    }

    #[test]
    fn round_trip() {
        let s = SelectorList::parse("div#main .item[data-x=\"y\"]:first-child").unwrap();
        assert_eq!(s.to_css(), "div#main .item[data-x=\"y\"]:first-child");
    }
}
