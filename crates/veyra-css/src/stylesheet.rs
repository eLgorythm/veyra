//! CSSOM types: Stylesheet, CssRule, StyleRule, Declaration,
//! CssStyleDeclaration.
use crate::error::CssError;
use crate::selector::SelectorList;
use crate::value::CssValue;

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    pub property: String,
    pub value: CssValue,
    pub important: bool,
    pub raw_value: String,
}

impl Declaration {
    pub fn to_css(&self) -> String {
        if self.important {
            format!("{}: {} !important", self.property, self.raw_value)
        } else {
            format!("{}: {}", self.property, self.raw_value)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CssStyleDeclaration {
    pub declarations: Vec<Declaration>,
}

impl CssStyleDeclaration {
    pub fn get(&self, property: &str) -> Option<&Declaration> {
        // M207 A200-M26: custom properties are case-sensitive.
        if property.starts_with("--") {
            return self.declarations.iter().rev().find(|d| d.property == property);
        }
        let lower = property.to_ascii_lowercase();
        self.declarations.iter().rev().find(|d| d.property.to_ascii_lowercase() == lower)
    }
    pub fn set(&mut self, property: &str, value: CssValue, important: bool) {
        let raw = value.to_css();
        let prop = property.to_string();
        let same = |d: &Declaration| {
            if prop.starts_with("--") {
                d.property == prop
            } else {
                d.property.eq_ignore_ascii_case(&prop)
            }
        };
        if let Some(slot) = self.declarations.iter_mut().rev().find(|d| same(d)) {
            slot.value = value;
            slot.important = important;
            slot.raw_value = raw;
        } else {
            self.declarations.push(Declaration { property: prop, value, important, raw_value: raw });
        }
    }
    pub fn remove(&mut self, property: &str) -> bool {
        let before = self.declarations.len();
        if property.starts_with("--") {
            self.declarations.retain(|d| d.property != property);
        } else {
            self.declarations.retain(|d| !d.property.eq_ignore_ascii_case(property));
        }
        self.declarations.len() != before
    }
    pub fn to_css(&self) -> String {
        self.declarations.iter().map(|d| d.to_css()).collect::<Vec<_>>().join("; ")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StyleRule {
    pub selectors: SelectorList,
    pub declarations: CssStyleDeclaration,
}

/// M265: one keyframe block inside `@keyframes` — the
/// selector list resolved to offsets in [0, 1] (`from` = 0,
/// `to` = 1, `N%` = N/100), the original selector text for
/// CSSOM `keyText`, and its declarations (`!important` in a
/// keyframe is ignored per CSS Animations, stripped at
/// parse time).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeRule {
    pub offsets: Vec<f64>,
    pub key_text: String,
    pub declarations: CssStyleDeclaration,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CssRule {
    Style(StyleRule),
    Media { condition: String, rules: Vec<CssRule> },
    Import {
        url: String,
        media: String,
        /// M219: `@import ... supports(<condition>)` — the
        /// condition text inside `supports(...)`, evaluated
        /// by the importer (veyra-style evaluator).
        supports: Option<String>,
        /// M219: `@import ... layer` / `layer(name)` —
        /// `None` = unlayered, `Some(None)` = anonymous
        /// layer, `Some(Some(name))` = named layer.
        layer: Option<Option<String>>,
    },
    /// M219: `@layer name { ... }` / `@layer { ... }`
    /// (anonymous when `name` is `None`).
    Layer { name: Option<String>, rules: Vec<CssRule> },
    /// M219: `@layer a, b.c;` order declaration.
    LayerStatement { names: Vec<String> },
    FontFace { declarations: CssStyleDeclaration },
    /// M265: `@keyframes <name> { <keyframe blocks> }`.
    Keyframes { name: String, frames: Vec<KeyframeRule> },
    Supports { condition: String, rules: Vec<CssRule> },
    /// M223: `@container [name] <condition> { ... }` — size
    /// queries against the nearest ancestor container.
    Container { name: Option<String>, condition: String, rules: Vec<CssRule> },
    Unknown { name: String, prelude: String, block: Option<String> },
}

impl CssRule {
    pub fn to_css(&self) -> String {
        self.to_css_depth(0)
    }

    fn to_css_depth(&self, depth: usize) -> String {
        // M203 A200-H19: the parser caps nesting at
        // MAX_AT_RULE_DEPTH; this also bounds serialization of
        // a programmatically built rule tree.
        if depth > crate::parser::MAX_AT_RULE_DEPTH {
            return String::new();
        }
        match self {
            CssRule::Style(r) => format!("{} {{ {} }}", r.selectors.to_css(), r.declarations.to_css()),
            CssRule::Media { condition, rules } => {
                let inner: Vec<String> = rules.iter().map(|r| r.to_css_depth(depth + 1)).collect();
                format!("@media {condition} {{ {} }}", inner.join(" "))
            }
            CssRule::Import { url, media, supports, layer } => {
                let mut out = format!("@import url(\"{url}\")");
                match layer {
                    Some(Some(name)) => out.push_str(&format!(" layer({name})")),
                    Some(None) => out.push_str(" layer"),
                    None => {}
                }
                if let Some(cond) = supports {
                    out.push_str(&format!(" supports({cond})"));
                }
                if !media.is_empty() {
                    out.push(' ');
                    out.push_str(media);
                }
                out.push(';');
                out
            }
            CssRule::Layer { name, rules } => {
                let inner: Vec<String> = rules.iter().map(|r| r.to_css_depth(depth + 1)).collect();
                match name {
                    Some(name) => format!("@layer {name} {{ {} }}", inner.join(" ")),
                    None => format!("@layer {{ {} }}", inner.join(" ")),
                }
            }
            CssRule::LayerStatement { names } => {
                format!("@layer {};", names.join(", "))
            }
            CssRule::FontFace { declarations } => {
                format!("@font-face {{ {} }}", declarations.to_css())
            }
            CssRule::Keyframes { name, frames } => {
                let inner: Vec<String> = frames
                    .iter()
                    .map(|f| format!("{} {{ {} }}", f.key_text, f.declarations.to_css()))
                    .collect();
                format!("@keyframes {name} {{ {} }}", inner.join(" "))
            }
            CssRule::Supports { condition, rules } => {
                let inner: Vec<String> = rules.iter().map(|r| r.to_css_depth(depth + 1)).collect();
                format!("@supports {condition} {{ {} }}", inner.join(" "))
            }
            CssRule::Container { name, condition, rules } => {
                let inner: Vec<String> = rules.iter().map(|r| r.to_css_depth(depth + 1)).collect();
                match name {
                    Some(name) => format!("@container {name} {condition} {{ {} }}", inner.join(" ")),
                    None => format!("@container {condition} {{ {} }}", inner.join(" ")),
                }
            }
            CssRule::Unknown { name, prelude, block } => match block {
                Some(b) => format!("@{name} {prelude} {{ {b} }}"),
                None => format!("@{name} {prelude};"),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stylesheet {
    pub rules: Vec<CssRule>,
    pub errors: Vec<CssError>,
}

impl Stylesheet {
    pub fn parse(input: &str) -> Stylesheet {
        crate::parser::parse_stylesheet(input)
    }
    pub fn errors(&self) -> &[CssError] {
        &self.errors
    }
    pub fn to_css(&self) -> String {
        self.rules.iter().map(|r| r.to_css()).collect::<Vec<_>>().join("\n")
    }
    pub fn style_rules(&self) -> Vec<&StyleRule> {
        let mut out = Vec::new();
        collect_style_rules(&self.rules, &mut out);
        out
    }
}

fn collect_style_rules<'a>(rules: &'a [CssRule], out: &mut Vec<&'a StyleRule>) {
    // Iterative (explicit stack, order-preserving) so a deep
    // rule tree cannot overflow the call stack (H19).
    let mut stack: Vec<&'a CssRule> = rules.iter().rev().collect();
    while let Some(r) = stack.pop() {
        match r {
            CssRule::Style(s) => out.push(s),
            CssRule::Media { rules, .. }
            | CssRule::Supports { rules, .. }
            | CssRule::Layer { rules, .. }
            | CssRule::Container { rules, .. } => {
                stack.extend(rules.iter().rev());
            }
            _ => {}
        }
    }
}

/// Parse a declaration list (e.g. an inline `style` attribute).
pub fn parse_inline_style(input: &str) -> CssStyleDeclaration {
    crate::parser::parse_declaration_list(input)
}
