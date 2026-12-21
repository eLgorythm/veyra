//! Compiled stylesheets (M11): per-rule work hoisted from the
//! per-element path to stylesheet-add time, plus a rule index used
//! as a pre-filter.
//!
//! Before M11, `collect_matched_declarations` iterated ALL rules
//! for every element and, per matched declaration, ran
//! `expand_shorthand` + `PropertyId::from_name` + `validate_value`
//! — the same rule's declarations re-expanded and re-validated for
//! every element they matched. The compiled form does each of those
//! exactly once per rule:
//!
//! - `specificity` (walks the selectors),
//! - shorthand expansion + property-id resolution + validation,
//! - `@media` condition evaluation (`media_applies` is a pure
//!   function of the condition string and the viewport — M12
//!   Fase B: the compiled rules are viewport-specific, so a
//!   viewport change recompiles when the sheets are
//!   media-dependent).
//!
//! The rule index buckets rules by the key of the rightmost
//! compound selector — id (`#x`), first class (`.x`), tag
//! (`div`), or `Other` (no id/class/tag: `[attr]`, `:nth-child`,
//! `*`, `:root`, …). Per element only the candidate buckets are
//! tried (the element's id, its classes, its tag, plus `Other`).
//! Indexing is a **pre-filter only**: candidates are tested with
//! the full matcher in original rule order, so which declarations
//! match, their specificity, and their order are unchanged — the
//! cascade logic after matching is untouched. The M11 style hash
//! (`m11_style_hashes_unchanged`) pins this.
//!
//! Key-choice safety: a rule is bucketed under the FIRST class of
//! its rightmost compound (or its id / tag). Lookup checks ALL of
//! the element's classes, so a rule is found iff the element has
//! the rule's key class — and a rule requiring class `a` can never
//! match an element without `a`. Same for id and tag.

use crate::supports::supports_condition;
use std::collections::HashMap;
use veyra_css::{ComplexSelector, CssRule, CssValue, SelectorList, Stylesheet, TypeSelector, Viewport};
use veyra_dom::NodeRef;

use crate::cascade::{media_applies, Origin};
use crate::properties::{expand_shorthand, validate_value, PropertyId};

/// One declaration after expansion + validation (parse-time work,
/// done once per rule, not once per element).
#[derive(Debug, Clone)]
pub struct CompiledDecl {
    pub property: PropertyId,
    pub value: CssValue,
    pub important: bool,
}

/// One style rule, flattened out of `@media` / `@supports` and
/// compiled. `seq` is the global sequence across all sheets
/// (document order) — the cascade `order` tie-breaker is assigned
/// from it, so flattening never changes declaration order.
#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub selectors: SelectorList,
    pub specificity: (u32, u32, u32),
    pub decls: Vec<CompiledDecl>,
    pub origin: Origin,
    pub seq: usize,
    /// M219: cascade-layer order index (first-appearance
    /// order across all sheets); `None` = unlayered.
    pub layer: Option<usize>,
    /// M223: enclosing `@container` queries (outermost
    /// first). Empty for ordinary rules; a non-empty list is
    /// evaluated per element against its ancestor containers
    /// (compile time cannot know container sizes).
    pub containers: Vec<ContainerQuery>,
}

/// M223: one `@container [name] <condition>` gate on a rule.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerQuery {
    pub name: Option<String>,
    pub condition: String,
}

/// M219: layer-name registry for one `compile_sheets` pass.
/// Order is first appearance (statement, block, or import
/// layer) in document order, per CSS Cascade 5 §3.2.
/// Anonymous layers get a unique synthetic name per block.
#[derive(Default)]
struct LayerOrder {
    map: HashMap<String, usize>,
    anon: usize,
}

impl LayerOrder {
    fn register(&mut self, name: &str) -> usize {
        if let Some(&idx) = self.map.get(name) {
            return idx;
        }
        let idx = self.map.len();
        self.map.insert(name.to_string(), idx);
        idx
    }
    fn anonymous(&mut self, parent: Option<&str>) -> (usize, String) {
        self.anon += 1;
        let name = format!("{}\0anon{}", parent.unwrap_or(""), self.anon);
        let idx = self.register(&name);
        (idx, name)
    }
}

/// Flatten + compile all sheets (UA first, then author, in the
/// order given) into one rule list in document order. `@media`
/// rules compile only when their condition applies at
/// `viewport` (nested `@media` requires the outer condition to
/// apply too — the recursion only visits inner rules when the
/// outer condition holds).
pub fn compile_sheets(sheets: &[(Stylesheet, Origin)], viewport: &Viewport) -> Vec<CompiledRule> {
    let mut out = Vec::new();
    let mut layers = LayerOrder::default();
    for (sheet, origin) in sheets {
        compile_rules(&sheet.rules, *origin, &mut out, viewport, &mut layers, None, None, &[]);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn compile_rules(
    rules: &[CssRule],
    origin: Origin,
    out: &mut Vec<CompiledRule>,
    viewport: &Viewport,
    layers: &mut LayerOrder,
    layer: Option<usize>,
    layer_path: Option<&str>,
    containers: &[ContainerQuery],
) {
    for rule in rules {
        match rule {
            CssRule::Style(style_rule) => {
                let mut decls = Vec::new();
                for decl in &style_rule.declarations.declarations {
                    for expanded in expand_shorthand(decl) {
                        let prop = PropertyId::from_name(&expanded.property);
                        if matches!(prop, PropertyId::Unknown(_)) {
                            continue;
                        }
                        if !validate_value(&prop, &expanded.value) {
                            continue;
                        }
                        decls.push(CompiledDecl {
                            property: prop,
                            value: expanded.value.clone(),
                            important: expanded.important,
                        });
                    }
                }
                out.push(CompiledRule {
                    selectors: style_rule.selectors.clone(),
                    specificity: style_rule.selectors.specificity(),
                    decls,
                    origin,
                    seq: out.len(),
                    layer,
                    containers: containers.to_vec(),
                });
            }
            CssRule::Media { condition, rules } => {
                if media_applies(condition, viewport) {
                    compile_rules(rules, origin, out, viewport, layers, layer, layer_path, containers);
                }
            }
            CssRule::Supports { condition, rules } => {
                // M147: the condition is evaluated (CSS
                // Conditional 3 §3); a false condition compiles
                // nothing.
                if supports_condition(condition) {
                    compile_rules(rules, origin, out, viewport, layers, layer, layer_path, containers);
                }
            }
            CssRule::Layer { name, rules } => {
                // M219: nested layers are dotted paths; an
                // anonymous layer is a fresh layer per block.
                let (idx, path) = match name {
                    Some(name) => {
                        let path = match layer_path {
                            Some(parent) => format!("{parent}.{name}"),
                            None => name.clone(),
                        };
                        (layers.register(&path), path)
                    }
                    None => layers.anonymous(layer_path),
                };
                compile_rules(rules, origin, out, viewport, layers, Some(idx), Some(&path), containers);
            }
            CssRule::Container { name, condition, rules } => {
                // M223: always compile; per-element filtering
                // happens in collect (sizes are layout output).
                let mut nested = containers.to_vec();
                nested.push(ContainerQuery {
                    name: name.clone(),
                    condition: condition.clone(),
                });
                compile_rules(rules, origin, out, viewport, layers, layer, layer_path, &nested);
            }
            CssRule::LayerStatement { names } => {
                // M219: order declaration only — registers
                // names at first appearance, compiles nothing.
                for name in names {
                    let path = match layer_path {
                        Some(parent) => format!("{parent}.{name}"),
                        None => name.clone(),
                    };
                    layers.register(&path);
                }
            }
            _ => {}
        }
    }
}

/// Index key: the most selective part of a rightmost compound.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum IndexKey {
    Id(String),
    Class(String),
    Tag(String),
    Other,
}

fn key_for_selector(sel: &ComplexSelector) -> IndexKey {
    let Some((_, comp)) = sel.parts.last() else {
        return IndexKey::Other;
    };
    if let Some(id) = &comp.id {
        return IndexKey::Id(id.clone());
    }
    if let Some(class) = comp.classes.first() {
        return IndexKey::Class(class.clone());
    }
    match &comp.type_selector {
        Some(TypeSelector::Tag(tag)) => IndexKey::Tag(tag.to_ascii_lowercase()),
        _ => IndexKey::Other,
    }
}

/// Rule index: bucketed rule positions into a flat compiled rule
/// list. Built once per compute pass (or cached in `StyleEngine`
/// while the sheets are unchanged). Four maps (not one keyed
/// enum) so lookups take `&str` without allocating a key.
#[derive(Debug, Default)]
pub struct RuleIndex {
    by_id: HashMap<String, Vec<usize>>,
    by_class: HashMap<String, Vec<usize>>,
    by_tag: HashMap<String, Vec<usize>>,
    other: Vec<usize>,
}

impl RuleIndex {
    pub fn new(rules: &[CompiledRule]) -> Self {
        let mut index = RuleIndex::default();
        for (i, rule) in rules.iter().enumerate() {
            // One bucket entry per distinct key across the rule's
            // selectors (a rule with `div.x, .y` is reachable via
            // both keys).
            let mut keys: Vec<IndexKey> =
                rule.selectors.0.iter().map(key_for_selector).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                match key {
                    IndexKey::Id(id) => index.by_id.entry(id).or_default().push(i),
                    IndexKey::Class(class) => index.by_class.entry(class).or_default().push(i),
                    IndexKey::Tag(tag) => index.by_tag.entry(tag).or_default().push(i),
                    IndexKey::Other => index.other.push(i),
                }
            }
        }
        index
    }

    /// Candidate rule positions for `node`, in `seq` order
    /// (deduplicated — a rule reachable via two of the element's
    /// keys is tried once). The caller still runs the full matcher
    /// on each candidate; this only narrows the scan.
    pub fn candidates(&self, node: &NodeRef) -> Vec<usize> {
        let borrowed = node.borrow();
        let mut out: Vec<usize> = Vec::new();
        if let Some(id) = borrowed.get_attribute("id") {
            if let Some(v) = self.by_id.get(id) {
                out.extend_from_slice(v);
            }
        }
        let classes = borrowed.get_attribute("class").unwrap_or("");
        for class in classes.split_ascii_whitespace() {
            if let Some(v) = self.by_class.get(class) {
                out.extend_from_slice(v);
            }
        }
        if let Some(tag) = borrowed.tag_name() {
            if let Some(v) = self.by_tag.get(&tag.to_ascii_lowercase()) {
                out.extend_from_slice(v);
            }
        }
        out.extend_from_slice(&self.other);
        out.sort_unstable();
        out.dedup();
        out
    }
}
