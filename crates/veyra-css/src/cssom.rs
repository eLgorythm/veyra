//! M239: live CSSOM model (Editor's Draft CSSOM) — the shared
//! sheet/rule state behind `CSSStyleSheet`, `cssRules`,
//! `insertRule`/`deleteRule`, constructable stylesheets and
//! `adoptedStyleSheets`.
//!
//! Design (riset Guin 2026-12-24 + parent verification): the
//! parsed AST is a tree of shared nodes (`Rc<RefCell<RuleNode>>`)
//! so a rule object keeps identity across accesses and mutations
//! (insert/delete/replace) are visible through every held
//! reference. The cascade still consumes plain `Stylesheet`
//! values: `SheetState::materialize` clones the current tree at
//! collect time, which is the coarse-but-correct invalidation
//! Tier 1 promises (every collect re-reads live state; the
//! change kind is recorded for a future selective invalidator).
//!
//! This crate has no DOM dependency, so owner/constructor
//! document links are opaque node pointers (`usize`, 0 = none);
//! the JS layer resolves them back to wrappers. Adopter roots
//! are likewise recorded by pointer with multiplicity (the same
//! sheet adopted twice in one root counts twice).
//!
//! Honest cuts (Tier 2 / recorded remainders):
//! - Unknown at-rules (`@page`, `@counter-style`, …) are
//!   dropped when a parsed sheet enters the model — the
//!   parser keeps them as `CssRule::Unknown` for
//!   serialization, but CSSOM has no interface for them
//!   here yet, and exposing a fake rule object would be
//!   worse. `@namespace` IS modeled (insert/delete guards
//!   need it) and `@keyframes` IS modeled since M265
//!   (CSS Animations tier 1).
//! - Nested declarations / style-rule nesting are not parsed
//!   by the underlying parser, so grouping insert of a bare
//!   declaration is a `SyntaxError` (Tier 2).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::parser::parse_single_rule;
use crate::selector::SelectorList;
use crate::stylesheet::{CssRule, CssStyleDeclaration, StyleRule, Stylesheet};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub type SheetRef = Rc<RefCell<SheetState>>;
pub type RuleRef = Rc<RefCell<RuleNode>>;

/// What kind of mutation last touched a sheet. Recorded so a
/// future selective invalidator has the classification from
/// day one; Tier 1 invalidation is full recollect regardless.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Insertion,
    Removal,
    DeclarationsOnly,
    SelectorOrCondition,
    SheetSetOrderChange,
    GenericFull,
}

/// CSSOM error taxonomy (ED names; the JS layer maps these to
/// `DOMException`s of the same name).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CssomError {
    Security,
    NotAllowed,
    Syntax,
    IndexSize,
    Hierarchy,
    InvalidState,
    NotFound,
}

impl CssomError {
    pub fn name(self) -> &'static str {
        match self {
            CssomError::Security => "SecurityError",
            CssomError::NotAllowed => "NotAllowedError",
            CssomError::Syntax => "SyntaxError",
            CssomError::IndexSize => "IndexSizeError",
            CssomError::Hierarchy => "HierarchyRequestError",
            CssomError::InvalidState => "InvalidStateError",
            CssomError::NotFound => "NotFoundError",
        }
    }
}

/// One live CSS style sheet: the ED state items.
pub struct SheetState {
    pub id: u64,
    pub rules: Vec<RuleRef>,
    /// Media query list (serialized queries, list order).
    pub media: Vec<String>,
    pub disabled: bool,
    pub title: String,
    pub alternate: bool,
    /// Location (href): absolute URL of the first request, the
    /// constructor document's base URL for constructed sheets,
    /// or `None` for embedded (`<style>`) sheets.
    pub href: Option<String>,
    pub origin_clean: bool,
    pub constructed: bool,
    pub disallow_modification: bool,
    /// Node pointer of the constructor document (0 = none).
    pub constructor_document: usize,
    /// Stylesheet base URL (constructed sheets only; `None`
    /// falls back to the location / document base URL).
    pub stylesheet_base_url: Option<String>,
    /// Node pointer of the owner element (0 = none).
    pub owner_node: usize,
    /// The `@import` rule that included this sheet, if any.
    pub parent_rule: Option<Weak<RefCell<RuleNode>>>,
    /// `<style>` text last synced into `rules` (the JS/style
    /// layers re-parse when the element text diverges).
    pub source_text: Option<String>,
    /// Adopter root node pointers, with multiplicity.
    pub adopters: Vec<usize>,
    pub last_change: Option<ChangeKind>,
    pub generation: u64,
    /// Set by every CSSOM mutation; the engine clears it after
    /// re-expanding a mutated external sheet into the cascade.
    pub cssom_mutated: bool,
    /// Last-seen owner `media`/`disabled` attribute values, so
    /// attribute changes sync into the state without clobbering
    /// CSSOM-side mutations between attribute writes.
    pub sync_media_attr: Option<String>,
    pub sync_disabled_attr: Option<bool>,
}

impl SheetState {
    pub fn new() -> SheetRef {
        Rc::new(RefCell::new(SheetState {
            id: next_id(),
            rules: Vec::new(),
            media: Vec::new(),
            disabled: false,
            title: String::new(),
            alternate: false,
            href: None,
            origin_clean: true,
            constructed: false,
            disallow_modification: false,
            constructor_document: 0,
            stylesheet_base_url: None,
            owner_node: 0,
            parent_rule: None,
            source_text: None,
            adopters: Vec::new(),
            last_change: None,
            generation: 0,
            cssom_mutated: false,
            sync_media_attr: None,
            sync_disabled_attr: None,
        }))
    }

    /// A sheet whose rules come from a parsed `Stylesheet`.
    pub fn from_stylesheet(sheet: &Stylesheet) -> SheetRef {
        let state = SheetState::new();
        let rules = rules_from_css(&sheet.rules);
        set_parents(&rules, &state, None);
        state.borrow_mut().rules = rules;
        state
    }

    /// Replace the rule list with a parsed sheet's rules
    /// (replace/replaceSync, `<style>` text re-sync). Old
    /// rules lose their parent links (ED remove semantics);
    /// the list object identity is the JS layer's concern —
    /// it caches one `CSSRuleList` per sheet.
    pub fn replace_with_stylesheet(state: &SheetRef, sheet: &Stylesheet, drop_imports: bool) {
        let mut rules = rules_from_css(&sheet.rules);
        if drop_imports {
            rules.retain(|r| !matches!(r.borrow().kind, RuleKind::Import { .. }));
        }
        set_parents(&rules, state, None);
        let old = {
            let mut s = state.borrow_mut();
            s.last_change = Some(ChangeKind::GenericFull);
            s.generation += 1;
            s.cssom_mutated = true;
            std::mem::replace(&mut s.rules, rules)
        };
        for rule in &old {
            clear_parents(rule);
        }
    }

    /// Clone the current tree into a plain cascade `Stylesheet`.
    pub fn materialize(state: &SheetRef) -> Stylesheet {
        let rules = state
            .borrow()
            .rules
            .iter()
            .map(|r| r.borrow().kind.to_css_rule())
            .collect();
        Stylesheet {
            rules,
            errors: Vec::new(),
        }
    }

    pub fn note_change(state: &SheetRef, kind: ChangeKind) {
        let mut s = state.borrow_mut();
        s.last_change = Some(kind);
        s.generation += 1;
        s.cssom_mutated = true;
    }

    /// ED `CSSStyleSheet.insertRule`: origin-clean →
    /// disallow → parse → @import-into-constructed → insert
    /// (index/hierarchy/namespace checks inside, in that
    /// order). Parse therefore precedes the index check.
    pub fn insert_rule(state: &SheetRef, text: &str, index: usize) -> Result<usize, CssomError> {
        {
            let s = state.borrow();
            if !s.origin_clean {
                return Err(CssomError::Security);
            }
            if s.disallow_modification {
                return Err(CssomError::NotAllowed);
            }
        }
        let node = parse_rule_node(text)?;
        if state.borrow().constructed && matches!(node.borrow().kind, RuleKind::Import { .. }) {
            return Err(CssomError::Syntax);
        }
        {
            let mut s = state.borrow_mut();
            insert_into(&mut s.rules, node.clone(), index, false)?;
        }
        set_parents(std::slice::from_ref(&node), state, None);
        let mut s = state.borrow_mut();
        s.last_change = Some(ChangeKind::Insertion);
        s.generation += 1;
        s.cssom_mutated = true;
        Ok(index)
    }

    /// ED `CSSStyleSheet.deleteRule`: origin-clean → disallow
    /// → remove (index, then namespace guard).
    pub fn delete_rule(state: &SheetRef, index: usize) -> Result<(), CssomError> {
        {
            let s = state.borrow();
            if !s.origin_clean {
                return Err(CssomError::Security);
            }
            if s.disallow_modification {
                return Err(CssomError::NotAllowed);
            }
        }
        let removed = {
            let mut s = state.borrow_mut();
            let removed = remove_from(&mut s.rules, index)?;
            s.last_change = Some(ChangeKind::Removal);
            s.generation += 1;
            s.cssom_mutated = true;
            removed
        };
        clear_parents(&removed);
        Ok(())
    }
}

/// One live CSS rule.
pub struct RuleNode {
    pub id: u64,
    pub kind: RuleKind,
    pub parent_sheet: Weak<RefCell<SheetState>>,
    pub parent_rule: Option<Weak<RefCell<RuleNode>>>,
}

pub enum RuleKind {
    Style {
        selectors: SelectorList,
        declarations: CssStyleDeclaration,
    },
    Media {
        condition: String,
        media: Vec<String>,
        rules: Vec<RuleRef>,
    },
    Supports {
        condition: String,
        rules: Vec<RuleRef>,
    },
    Container {
        name: Option<String>,
        condition: String,
        rules: Vec<RuleRef>,
    },
    Layer {
        name: Option<String>,
        rules: Vec<RuleRef>,
    },
    LayerStatement {
        names: Vec<String>,
    },
    Import {
        url: String,
        media: Vec<String>,
        supports: Option<String>,
        layer: Option<Option<String>>,
        sheet: Option<SheetRef>,
    },
    FontFace {
        declarations: CssStyleDeclaration,
    },
    Namespace {
        prefix: Option<String>,
        url: String,
    },
    /// M265: `@keyframes <name> { ... }` (CSSKeyframesRule).
    Keyframes {
        name: String,
        rules: Vec<RuleRef>,
    },
    /// M265: one keyframe block (CSSKeyframeRule). Only
    /// valid inside `Keyframes`.
    Keyframe {
        key_text: String,
        offsets: Vec<f64>,
        declarations: CssStyleDeclaration,
    },
}

impl RuleKind {
    pub fn type_number(&self) -> u16 {
        match self {
            RuleKind::Style { .. } => 1,
            RuleKind::Import { .. } => 3,
            RuleKind::Media { .. } => 4,
            RuleKind::FontFace { .. } => 5,
            RuleKind::Keyframes { .. } => 7,
            RuleKind::Keyframe { .. } => 8,
            RuleKind::Namespace { .. } => 10,
            RuleKind::Supports { .. } => 12,
            // Container / layer / layer-statement postdate the
            // frozen enumeration.
            _ => 0,
        }
    }

    pub fn is_grouping(&self) -> bool {
        matches!(
            self,
            RuleKind::Media { .. }
                | RuleKind::Supports { .. }
                | RuleKind::Container { .. }
                | RuleKind::Layer { .. }
        )
    }

    pub fn children(&self) -> Option<&Vec<RuleRef>> {
        match self {
            RuleKind::Media { rules, .. }
            | RuleKind::Supports { rules, .. }
            | RuleKind::Container { rules, .. }
            | RuleKind::Layer { rules, .. }
            | RuleKind::Keyframes { rules, .. } => Some(rules),
            _ => None,
        }
    }

    pub fn children_mut(&mut self) -> Option<&mut Vec<RuleRef>> {
        match self {
            RuleKind::Media { rules, .. }
            | RuleKind::Supports { rules, .. }
            | RuleKind::Container { rules, .. }
            | RuleKind::Layer { rules, .. }
            | RuleKind::Keyframes { rules, .. } => Some(rules),
            _ => None,
        }
    }

    pub fn to_css_rule(&self) -> CssRule {
        match self {
            RuleKind::Style {
                selectors,
                declarations,
            } => CssRule::Style(StyleRule {
                selectors: selectors.clone(),
                declarations: declarations.clone(),
            }),
            RuleKind::Media {
                condition, rules, ..
            } => CssRule::Media {
                condition: condition.clone(),
                rules: rules.iter().map(|r| r.borrow().kind.to_css_rule()).collect(),
            },
            RuleKind::Supports { condition, rules } => CssRule::Supports {
                condition: condition.clone(),
                rules: rules.iter().map(|r| r.borrow().kind.to_css_rule()).collect(),
            },
            RuleKind::Container {
                name,
                condition,
                rules,
            } => CssRule::Container {
                name: name.clone(),
                condition: condition.clone(),
                rules: rules.iter().map(|r| r.borrow().kind.to_css_rule()).collect(),
            },
            RuleKind::Layer { name, rules } => CssRule::Layer {
                name: name.clone(),
                rules: rules.iter().map(|r| r.borrow().kind.to_css_rule()).collect(),
            },
            RuleKind::LayerStatement { names } => CssRule::LayerStatement {
                names: names.clone(),
            },
            RuleKind::Import {
                url,
                media,
                supports,
                layer,
                ..
            } => CssRule::Import {
                url: url.clone(),
                media: media.join(", "),
                supports: supports.clone(),
                layer: layer.clone(),
            },
            RuleKind::FontFace { declarations } => CssRule::FontFace {
                declarations: declarations.clone(),
            },
            RuleKind::Keyframes { name, rules } => CssRule::Keyframes {
                name: name.clone(),
                frames: rules
                    .iter()
                    .filter_map(|r| match &r.borrow().kind {
                        RuleKind::Keyframe {
                            key_text,
                            offsets,
                            declarations,
                        } => Some(crate::stylesheet::KeyframeRule {
                            offsets: offsets.clone(),
                            key_text: key_text.clone(),
                            declarations: declarations.clone(),
                        }),
                        _ => None,
                    })
                    .collect(),
            },
            RuleKind::Keyframe {
                key_text,
                declarations,
                ..
            } => CssRule::Unknown {
                name: "keyframe".to_string(),
                prelude: key_text.clone(),
                block: Some(declarations.to_css()),
            },
            RuleKind::Namespace { prefix, url } => CssRule::Unknown {
                name: "namespace".to_string(),
                prelude: match prefix {
                    Some(p) => format!("{p} url(\"{url}\")"),
                    None => format!("url(\"{url}\")"),
                },
                block: None,
            },
        }
    }

    pub fn css_text(&self) -> String {
        if let RuleKind::Keyframe {
            key_text,
            declarations,
            ..
        } = self
        {
            return format!("{key_text} {{ {} }}", declarations.to_css());
        }
        self.to_css_rule().to_css()
    }
}

fn new_rule(kind: RuleKind) -> RuleRef {
    Rc::new(RefCell::new(RuleNode {
        id: next_id(),
        kind,
        parent_sheet: Weak::new(),
        parent_rule: None,
    }))
}

fn set_parents(rules: &[RuleRef], sheet: &SheetRef, parent: Option<&RuleRef>) {
    for rule in rules {
        {
            let mut node = rule.borrow_mut();
            node.parent_sheet = Rc::downgrade(sheet);
            node.parent_rule = parent.map(Rc::downgrade);
        }
        let children = rule.borrow().kind.children().cloned();
        if let Some(children) = children {
            set_parents(&children, sheet, Some(rule));
        }
    }
}

fn clear_parents(rule: &RuleRef) {
    let children = {
        let mut node = rule.borrow_mut();
        node.parent_sheet = Weak::new();
        node.parent_rule = None;
        node.kind.children().cloned()
    };
    if let Some(children) = children {
        for child in &children {
            clear_parents(child);
        }
    }
}

/// Convert parsed rules into live nodes. Unknown at-rules are
/// dropped except `@namespace`, which is modeled; `@charset`
/// is not a rule in the model (ED: it never appears in
/// `cssRules`).
pub fn rules_from_css(rules: &[CssRule]) -> Vec<RuleRef> {
    let mut out = Vec::new();
    for rule in rules {
        if let Some(node) = rule_from_css(rule) {
            out.push(node);
        }
    }
    out
}

fn rule_from_css(rule: &CssRule) -> Option<RuleRef> {
    let kind = match rule {
        CssRule::Style(r) => RuleKind::Style {
            selectors: r.selectors.clone(),
            declarations: r.declarations.clone(),
        },
        CssRule::Media { condition, rules } => RuleKind::Media {
            media: parse_media_list(condition),
            condition: condition.clone(),
            rules: rules_from_css(rules),
        },
        CssRule::Supports { condition, rules } => RuleKind::Supports {
            condition: condition.clone(),
            rules: rules_from_css(rules),
        },
        CssRule::Container {
            name,
            condition,
            rules,
        } => RuleKind::Container {
            name: name.clone(),
            condition: condition.clone(),
            rules: rules_from_css(rules),
        },
        CssRule::Layer { name, rules } => RuleKind::Layer {
            name: name.clone(),
            rules: rules_from_css(rules),
        },
        CssRule::LayerStatement { names } => RuleKind::LayerStatement {
            names: names.clone(),
        },
        CssRule::Import {
            url,
            media,
            supports,
            layer,
        } => RuleKind::Import {
            url: url.clone(),
            media: parse_media_list(media),
            supports: supports.clone(),
            layer: layer.clone(),
            sheet: None,
        },
        CssRule::FontFace { declarations } => RuleKind::FontFace {
            declarations: declarations.clone(),
        },
        CssRule::Keyframes { name, frames } => RuleKind::Keyframes {
            name: name.clone(),
            rules: frames
                .iter()
                .map(|f| {
                    new_rule(RuleKind::Keyframe {
                        key_text: f.key_text.clone(),
                        offsets: f.offsets.clone(),
                        declarations: f.declarations.clone(),
                    })
                })
                .collect(),
        },
        CssRule::Unknown { name, prelude, .. } if name.eq_ignore_ascii_case("namespace") => {
            let (prefix, url) = parse_namespace_prelude(prelude)?;
            RuleKind::Namespace { prefix, url }
        }
        CssRule::Unknown { .. } => return None,
    };
    Some(new_rule(kind))
}

/// `@namespace [prefix] (url(...) | "string")` prelude.
fn parse_namespace_prelude(prelude: &str) -> Option<(Option<String>, String)> {
    let text = prelude.trim();
    let (prefix, rest) = if let Some(stripped) = text.strip_prefix("url(") {
        (None, stripped)
    } else if text.starts_with('"') || text.starts_with('\'') {
        (None, text)
    } else {
        let mut parts = text.splitn(2, char::is_whitespace);
        let prefix = parts.next()?.to_string();
        let rest = parts.next()?.trim_start();
        (Some(prefix), rest.strip_prefix("url(").unwrap_or(rest))
    };
    let url = rest
        .trim()
        .trim_end_matches(')')
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string();
    if url.is_empty() {
        return None;
    }
    Some((prefix, url))
}

/// Parse exactly one rule for `insertRule` (ED parse a CSS
/// rule): empty input, trailing garbage, an invalid selector,
/// `@charset`, or an unrecognized at-rule are syntax errors.
pub fn parse_rule_node(text: &str) -> Result<RuleRef, CssomError> {
    let rule = parse_single_rule(text).ok_or(CssomError::Syntax)?;
    rule_from_css(&rule).ok_or(CssomError::Syntax)
}

/// M265: parse one keyframe block for
/// `CSSKeyframesRule.appendRule` (`"50% { opacity: .5 }"`).
pub fn parse_keyframe_rule_node(text: &str) -> Result<RuleRef, CssomError> {
    let sheet = Stylesheet::parse(&format!("@keyframes __veyra_append {{ {text} }}"));
    match sheet.rules.into_iter().next() {
        Some(CssRule::Keyframes { frames, .. }) if frames.len() == 1 => {
            let f = &frames[0];
            Ok(new_rule(RuleKind::Keyframe {
                key_text: f.key_text.clone(),
                offsets: f.offsets.clone(),
                declarations: f.declarations.clone(),
            }))
        }
        _ => Err(CssomError::Syntax),
    }
}

fn is_import_or_layer_statement(kind: &RuleKind) -> bool {
    matches!(
        kind,
        RuleKind::Import { .. } | RuleKind::LayerStatement { .. }
    )
}

/// ED insert a CSS rule, minus the parse step (callers parse
/// first at sheet level, after the index check at grouping
/// level — the order difference is the whole point).
fn insert_into(
    list: &mut Vec<RuleRef>,
    node: RuleRef,
    index: usize,
    grouping: bool,
) -> Result<(), CssomError> {
    if index > list.len() {
        return Err(CssomError::IndexSize);
    }
    {
        let new_kind = &node.borrow().kind;
        if grouping
            && matches!(
                new_kind,
                RuleKind::Import { .. } | RuleKind::Namespace { .. }
            )
        {
            // @import/@namespace are only valid at sheet level.
            return Err(CssomError::Hierarchy);
        }
        match new_kind {
            RuleKind::Namespace { .. } => {
                // ED step 7: namespace into a list holding
                // anything but @import/@namespace.
                if list.iter().any(|r| {
                    !matches!(
                        r.borrow().kind,
                        RuleKind::Import { .. } | RuleKind::Namespace { .. }
                    )
                }) {
                    return Err(CssomError::InvalidState);
                }
            }
            RuleKind::Import { .. } => {
                // @import must precede everything except
                // @import and @layer statements.
                if list[..index]
                    .iter()
                    .any(|r| !is_import_or_layer_statement(&r.borrow().kind))
                {
                    return Err(CssomError::Hierarchy);
                }
            }
            RuleKind::LayerStatement { .. } => {}
            _ => {
                // Inserting a normal rule before a leading
                // @import/@namespace would strand it late.
                if let Some(next) = list[index..]
                    .iter()
                    .find(|r| !matches!(r.borrow().kind, RuleKind::LayerStatement { .. }))
                {
                    if matches!(
                        next.borrow().kind,
                        RuleKind::Import { .. } | RuleKind::Namespace { .. }
                    ) && list[..index]
                        .iter()
                        .all(|r| is_import_or_layer_statement(&r.borrow().kind)
                            || matches!(r.borrow().kind, RuleKind::Namespace { .. }))
                    {
                        return Err(CssomError::Hierarchy);
                    }
                }
            }
        }
    }
    list.insert(index, node);
    Ok(())
}

/// ED remove a CSS rule: index, then the namespace guard.
fn remove_from(list: &mut Vec<RuleRef>, index: usize) -> Result<RuleRef, CssomError> {
    if index >= list.len() {
        return Err(CssomError::IndexSize);
    }
    if matches!(list[index].borrow().kind, RuleKind::Namespace { .. })
        && list.iter().any(|r| {
            !matches!(
                r.borrow().kind,
                RuleKind::Import { .. } | RuleKind::Namespace { .. }
            )
        })
    {
        return Err(CssomError::InvalidState);
    }
    Ok(list.remove(index))
}

/// ED `CSSGroupingRule.insertRule`: the index check comes
/// BEFORE parsing (the algorithm is entered directly).
pub fn grouping_insert_rule(
    parent: &RuleRef,
    text: &str,
    index: usize,
) -> Result<usize, CssomError> {
    let sheet = parent.borrow().parent_sheet.upgrade();
    {
        let node = parent.borrow();
        let Some(children) = node.kind.children() else {
            return Err(CssomError::Hierarchy);
        };
        if index > children.len() {
            return Err(CssomError::IndexSize);
        }
    }
    let node = parse_rule_node(text)?;
    {
        let mut parent_node = parent.borrow_mut();
        let children = parent_node
            .kind
            .children_mut()
            .ok_or(CssomError::Hierarchy)?;
        insert_into(children, node.clone(), index, true)?;
    }
    if let Some(sheet) = &sheet {
        set_parents(std::slice::from_ref(&node), sheet, Some(parent));
        SheetState::note_change(sheet, ChangeKind::Insertion);
    }
    Ok(index)
}

/// ED `CSSGroupingRule.deleteRule`.
pub fn grouping_delete_rule(parent: &RuleRef, index: usize) -> Result<(), CssomError> {
    let sheet = parent.borrow().parent_sheet.upgrade();
    let removed = {
        let mut parent_node = parent.borrow_mut();
        let children = parent_node
            .kind
            .children_mut()
            .ok_or(CssomError::Hierarchy)?;
        remove_from(children, index)?
    };
    clear_parents(&removed);
    if let Some(sheet) = &sheet {
        SheetState::note_change(sheet, ChangeKind::Removal);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// MediaList helpers
// ---------------------------------------------------------------------------

/// Split a media query list on top-level commas. Empty text
/// is the empty list. Queries keep author spelling (trimmed,
/// whitespace collapsed); serialization is therefore stable
/// but not canonicalized beyond that (Tier 1).
pub fn parse_media_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in text.chars() {
        match c {
            '(' => {
                depth += 1;
                current.push(c);
            }
            ')' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth <= 0 => {
                let q = normalize_query(&current);
                if !q.is_empty() {
                    out.push(q);
                }
                current.clear();
            }
            _ => current.push(c),
        }
    }
    let q = normalize_query(&current);
    if !q.is_empty() {
        out.push(q);
    }
    out
}

fn normalize_query(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn media_list_text(list: &[String]) -> String {
    list.join(", ")
}

/// ED `MediaList.appendMedium`: a query that fails to parse
/// becomes `not all`; appending an existing query is a no-op.
/// Tier 1 parse check: balanced parens and non-empty.
pub fn media_list_append(list: &mut Vec<String>, medium: &str) {
    let query = normalize_query(medium);
    if query.is_empty() {
        return;
    }
    let balanced = {
        let mut depth = 0i32;
        let mut ok = true;
        for c in query.chars() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth < 0 {
                        ok = false;
                    }
                }
                _ => {}
            }
        }
        ok && depth == 0
    };
    let query = if balanced { query } else { "not all".to_string() };
    if list.iter().any(|q| q.eq_ignore_ascii_case(&query)) {
        return;
    }
    list.push(query);
}

/// ED `MediaList.deleteMedium`: `NotFoundError` when no
/// matching query was removed.
pub fn media_list_delete(list: &mut Vec<String>, medium: &str) -> Result<(), CssomError> {
    let query = normalize_query(medium);
    let before = list.len();
    list.retain(|q| !q.eq_ignore_ascii_case(&query));
    if list.len() == before {
        return Err(CssomError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet_of(css: &str) -> SheetRef {
        SheetState::from_stylesheet(&Stylesheet::parse(css))
    }

    #[test]
    fn insert_delete_and_identity() {
        let sheet = sheet_of("p { color: red }");
        let first = sheet.borrow().rules[0].clone();
        assert_eq!(
            SheetState::insert_rule(&sheet, "div { color: blue }", 1),
            Ok(1)
        );
        assert_eq!(sheet.borrow().rules.len(), 2);
        assert!(Rc::ptr_eq(&sheet.borrow().rules[0], &first));
        SheetState::delete_rule(&sheet, 0).unwrap();
        assert_eq!(sheet.borrow().rules.len(), 1);
        assert!(first.borrow().parent_sheet.upgrade().is_none());
        let css = SheetState::materialize(&sheet).to_css();
        assert!(css.contains("div"), "{css}");
    }

    #[test]
    fn sheet_insert_error_order_parse_before_index() {
        let sheet = sheet_of("p { color: red }");
        // Garbage + out-of-range index: SyntaxError wins (parse first).
        assert_eq!(
            SheetState::insert_rule(&sheet, "!!! {", 99),
            Err(CssomError::Syntax)
        );
        // Valid rule + out-of-range: IndexSizeError.
        assert_eq!(
            SheetState::insert_rule(&sheet, "div { color: blue }", 99),
            Err(CssomError::IndexSize)
        );
        // Two rules at once, @charset, unknown at-rule: syntax.
        assert_eq!(
            SheetState::insert_rule(&sheet, "a {} b {}", 0),
            Err(CssomError::Syntax)
        );
        assert_eq!(
            SheetState::insert_rule(&sheet, "@charset \"utf-8\";", 0),
            Err(CssomError::Syntax)
        );
        assert_eq!(
            SheetState::insert_rule(&sheet, "@unknown x { }", 0),
            Err(CssomError::Syntax)
        );
        assert_eq!(
            SheetState::insert_rule(&sheet, "", 0),
            Err(CssomError::Syntax)
        );
    }

    #[test]
    fn import_and_namespace_constraints() {
        let sheet = sheet_of("p { color: red }");
        // Late @import: HierarchyRequestError.
        assert_eq!(
            SheetState::insert_rule(&sheet, "@import \"a.css\";", 1),
            Err(CssomError::Hierarchy)
        );
        // @namespace into a list with a style rule: InvalidStateError.
        assert_eq!(
            SheetState::insert_rule(&sheet, "@namespace url(\"urn:x\");", 0),
            Err(CssomError::InvalidState)
        );
        let sheet2 = sheet_of("@import \"a.css\";");
        // Style rule before the leading @import: Hierarchy.
        assert_eq!(
            SheetState::insert_rule(&sheet2, "p { color: red }", 0),
            Err(CssomError::Hierarchy)
        );
        // Namespace after import is fine; deleting it while a
        // style rule exists is not.
        SheetState::insert_rule(&sheet2, "@namespace url(\"urn:x\");", 1).unwrap();
        SheetState::insert_rule(&sheet2, "p { color: red }", 2).unwrap();
        assert_eq!(
            SheetState::delete_rule(&sheet2, 1),
            Err(CssomError::InvalidState)
        );
        assert_eq!(
            SheetState::delete_rule(&sheet2, 99),
            Err(CssomError::IndexSize)
        );
    }

    #[test]
    fn grouping_insert_index_before_parse() {
        let sheet = sheet_of("@media screen { p { color: red } }");
        let media = sheet.borrow().rules[0].clone();
        // Garbage + out-of-range: IndexSizeError wins in grouping.
        assert_eq!(
            grouping_insert_rule(&media, "!!! {", 99),
            Err(CssomError::IndexSize)
        );
        assert_eq!(grouping_insert_rule(&media, "div { color: blue }", 1), Ok(1));
        assert_eq!(
            grouping_insert_rule(&media, "@import \"a.css\";", 0),
            Err(CssomError::Hierarchy)
        );
        grouping_delete_rule(&media, 0).unwrap();
        let css = SheetState::materialize(&sheet).to_css();
        assert!(css.contains("div"), "{css}");
    }

    #[test]
    fn constructed_import_and_origin_clean() {
        let sheet = SheetState::new();
        sheet.borrow_mut().constructed = true;
        assert_eq!(
            SheetState::insert_rule(&sheet, "@import \"a.css\";", 0),
            Err(CssomError::Syntax)
        );
        sheet.borrow_mut().origin_clean = false;
        assert_eq!(
            SheetState::insert_rule(&sheet, "p {}", 0),
            Err(CssomError::Security)
        );
        assert_eq!(SheetState::delete_rule(&sheet, 0), Err(CssomError::Security));
    }

    #[test]
    fn replace_drops_imports_and_clears_parents() {
        let sheet = sheet_of("p { color: red }");
        let old = sheet.borrow().rules[0].clone();
        SheetState::replace_with_stylesheet(
            &sheet,
            &Stylesheet::parse("@import \"a.css\"; div { color: blue }"),
            true,
        );
        assert_eq!(sheet.borrow().rules.len(), 1);
        assert!(old.borrow().parent_sheet.upgrade().is_none());
    }

    #[test]
    fn media_list_ops() {
        let mut list = parse_media_list("screen and (min-width: 100px), print");
        assert_eq!(list.len(), 2);
        media_list_append(&mut list, "screen and (min-width: 100px)");
        assert_eq!(list.len(), 2);
        media_list_append(&mut list, "((broken");
        assert_eq!(list[2], "not all");
        media_list_delete(&mut list, "print").unwrap();
        assert_eq!(
            media_list_delete(&mut list, "print"),
            Err(CssomError::NotFound)
        );
        assert_eq!(parse_media_list("").len(), 0);
    }
}
