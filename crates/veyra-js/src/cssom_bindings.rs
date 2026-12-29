//! M239: live CSSOM bindings (Editor's Draft CSSOM) —
//! replaces the M223 snapshot (`document.styleSheets` fresh
//! plain objects, external `cssRules` empty) with the shared
//! live model in `veyra_css::cssom`.
//!
//! Surface (Tier 1 utuh, riset Guin 2026-12-24): live
//! `styleSheets`/`cssRules` with stable identity,
//! `insertRule`/`deleteRule` with ED error taxonomy and
//! check order, constructable `new CSSStyleSheet(init)` +
//! `replaceSync`/`replace` (@import dropped, never fetched),
//! `adoptedStyleSheets` ObservableArray on Document and
//! ShadowRoot (validation, cascade after same-root
//! style/link, duplicates kept, shared mutation propagates),
//! `MediaList` basics, a declaration surface consistent with
//! `element.style` (custom properties case-sensitive,
//! verbatim), honest read-only rule subtypes.
//!
//! Tier 2 / recorded remainders: nested-declaration grouping
//! insert (SyntaxError today), `conditionText` mutation
//! (getter only), full
//! serialization canonicalization, selective invalidation
//! (full recollect; change kind recorded), `@page`
//! serialization (spec undefined), named access
//! `styleSheets[title]`, `CSSStyleRule` grouping members
//! (no style-rule nesting in the AST — absent, not fake).
//!
//! Wrapper identity: one JS object per sheet/rule/list/
//! declaration, cached in `__veyra_refs` by model id (the
//! M194 refs-proto rule: no prototype captured in closures;
//! list/declaration methods close over plain-Rust model
//! references on the proxy target, the `element.style`
//! precedent).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction, JsProxy};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::symbol::JsSymbol;
use boa_engine::{js_string, Context, JsObject, JsString, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_css::cssom::{
    grouping_delete_rule, grouping_insert_rule, media_list_append, media_list_delete,
    media_list_text, parse_keyframe_rule_node, parse_media_list, parse_rule_node, ChangeKind,
    CssomError, RuleKind,
    RuleRef, SheetRef, SheetState,
};
use veyra_css::{parse_inline_style, CssStyleDeclaration, SelectorList, Stylesheet};
use veyra_dom::{descendants_inclusive, NodeKind, NodeRef};

use crate::bindings::{
    arg_string, build_abstract_constructor, define_accessor, define_data, get_from_refs, js_bool,
    js_str, mark_mutated, native_fn, promise_reject, promise_resolve, set_method, set_to_string_tag,
    store_in_refs, this_is_constructed, this_node, throw_dom_exception, type_error, wrap_node,
};
use crate::runtime::{boa_error_to_js, HostState, JsError};
use crate::style_bindings::{
    apply_declaration, canonical_index, declaration_valid, kebab_for_key, parse_single_declaration,
    trap_key_string,
};

type BoaError = boa_engine::JsError;

// ---------------------------------------------------------------------------
// Native data
// ---------------------------------------------------------------------------

pub(crate) struct SheetData {
    pub sheet: SheetRef,
    pub owner: Option<NodeRef>,
}

unsafe impl Trace for SheetData {
    custom_trace!(this, _mark, {});
}
impl Finalize for SheetData {}
impl boa_engine::JsData for SheetData {}

pub(crate) struct RuleData {
    pub rule: RuleRef,
}

unsafe impl Trace for RuleData {
    custom_trace!(this, _mark, {});
}
impl Finalize for RuleData {}
impl boa_engine::JsData for RuleData {}

#[derive(Clone)]
enum ListSource {
    StyleSheets(NodeRef),
    CssRulesSheet(SheetRef),
    CssRulesGroup(RuleRef),
    MediaSheet(SheetRef, Option<NodeRef>),
    MediaImport(RuleRef),
    MediaRule(RuleRef),
    Adopted(NodeRef),
}

pub(crate) struct ListTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub source: ListSource,
}

unsafe impl Trace for ListTrapData {
    custom_trace!(this, _mark, {});
}
impl Finalize for ListTrapData {}
impl boa_engine::JsData for ListTrapData {}

pub(crate) struct DeclTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub rule: RuleRef,
}

unsafe impl Trace for DeclTrapData {
    custom_trace!(this, _mark, {});
}
impl Finalize for DeclTrapData {}
impl boa_engine::JsData for DeclTrapData {}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn cssom_err(ctx: &mut Context, err: CssomError) -> BoaError {
    throw_dom_exception(ctx, err.name(), err.name())
}

fn proto_of(state: &Rc<RefCell<HostState>>, name: &str, ctx: &mut Context) -> JsObject {
    get_from_refs(state, &format!("__cssom_proto_{name}"), ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build())
}

fn this_sheet(this: &BoaValue) -> Result<(SheetRef, Option<NodeRef>), BoaError> {
    let obj = this
        .as_object()
        .ok_or_else(|| type_error("method called on a non-CSSStyleSheet object"))?;
    let data = obj
        .downcast_ref::<SheetData>()
        .ok_or_else(|| type_error("method called on a non-CSSStyleSheet object"))?;
    Ok((data.sheet.clone(), data.owner.clone()))
}

fn this_rule(this: &BoaValue) -> Result<RuleRef, BoaError> {
    let obj = this
        .as_object()
        .ok_or_else(|| type_error("method called on a non-CSSRule object"))?;
    let data = obj
        .downcast_ref::<RuleData>()
        .ok_or_else(|| type_error("method called on a non-CSSRule object"))?;
    Ok(data.rule.clone())
}

/// The document node governing `node` (composed: crosses
/// shadow boundaries through the host).
fn document_of(node: &NodeRef) -> Option<NodeRef> {
    let mut current = node.clone();
    loop {
        let (kind_is_doc, parent, host) = {
            let b = current.borrow();
            (
                matches!(b.kind, NodeKind::Document),
                b.parent.as_ref().and_then(|p| p.upgrade()),
                match &b.kind {
                    NodeKind::ShadowRoot { host, .. } => host.upgrade(),
                    _ => None,
                },
            )
        };
        if kind_is_doc {
            return Some(current);
        }
        if let Some(host) = host {
            current = host;
        } else if let Some(parent) = parent {
            current = parent;
        } else {
            return None;
        }
    }
}

/// This realm's document root + base URL (constructor
/// document for `new CSSStyleSheet()`).
fn realm_document(state: &Rc<RefCell<HostState>>) -> (NodeRef, String) {
    let (root, url) = {
        let shared = state.borrow().shared.clone();
        let shared = shared.borrow();
        (
            shared.document_root.clone(),
            shared
                .document_url
                .clone()
                .unwrap_or_else(|| "about:blank".to_string()),
        )
    };
    let base = veyra_core::document_base_url_from_root(&root, &url);
    (root, base)
}

fn resolve_against(base: &str, href: &str) -> Option<String> {
    veyra_core::parse_url(base)
        .ok()
        .and_then(|b| b.resolve(href).ok())
        .map(|u| u.to_href())
}

/// WebIDL `unsigned long` index: negative wraps huge (the
/// ED check order then reports IndexSizeError), fractional
/// truncates, NaN is 0.
fn arg_index(args: &[BoaValue], i: usize, ctx: &mut Context) -> usize {
    let n = args
        .get(i)
        .and_then(|v| v.to_number(ctx).ok())
        .unwrap_or(0.0);
    if n.is_nan() {
        0
    } else if n < 0.0 {
        usize::MAX
    } else if n > usize::MAX as f64 {
        usize::MAX
    } else {
        n.trunc() as usize
    }
}

// ---------------------------------------------------------------------------
// Wrappers (stable identity via refs cache)
// ---------------------------------------------------------------------------

pub(crate) fn wrap_sheet(
    state: &Rc<RefCell<HostState>>,
    sheet: &SheetRef,
    owner: Option<NodeRef>,
    ctx: &mut Context,
) -> JsObject {
    let key = format!("__cssom_sheet_{}", sheet.borrow().id);
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if owner.is_some() {
            if let Some(mut data) = obj.downcast_mut::<SheetData>() {
                if data.owner.is_none() {
                    data.owner = owner;
                }
            }
        }
        return obj;
    }
    let proto = proto_of(state, "CSSStyleSheet", ctx);
    let obj = ObjectInitializer::with_native_data_and_proto(
        SheetData {
            sheet: sheet.clone(),
            owner,
        },
        proto,
        ctx,
    )
    .build();
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    obj
}

fn rule_proto_name(kind: &RuleKind) -> &'static str {
    match kind {
        RuleKind::Style { .. } => "CSSStyleRule",
        RuleKind::Media { .. } => "CSSMediaRule",
        RuleKind::Supports { .. } => "CSSSupportsRule",
        RuleKind::Container { .. } => "CSSContainerRule",
        RuleKind::Layer { .. } => "CSSLayerBlockRule",
        RuleKind::LayerStatement { .. } => "CSSLayerStatementRule",
        RuleKind::Import { .. } => "CSSImportRule",
        RuleKind::FontFace { .. } => "CSSFontFaceRule",
        RuleKind::Namespace { .. } => "CSSNamespaceRule",
        RuleKind::Keyframes { .. } => "CSSKeyframesRule",
        RuleKind::Keyframe { .. } => "CSSKeyframeRule",
    }
}

fn wrap_rule(
    state: &Rc<RefCell<HostState>>,
    rule: &RuleRef,
    ctx: &mut Context,
) -> JsObject {
    let key = format!("__cssom_rule_{}", rule.borrow().id);
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return obj;
    }
    let proto = proto_of(state, rule_proto_name(&rule.borrow().kind), ctx);
    let obj = ObjectInitializer::with_native_data_and_proto(
        RuleData { rule: rule.clone() },
        proto,
        ctx,
    )
    .build();
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    obj
}

/// The sheet state for a `<link rel=stylesheet>` node:
/// engine-populated after fetch; before that (or when the
/// fetch failed) an empty sheet with the resolved href —
/// `cssRules` is honestly empty, never fabricated.
fn link_sheet_state(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
) -> SheetRef {
    let href_attr = node
        .borrow()
        .get_attribute("href")
        .unwrap_or("")
        .to_string();
    let (_root, base) = realm_document(state);
    let resolved = resolve_against(&base, &href_attr);
    if let Some(existing) = veyra_style::sheet_state_of(node) {
        // href changed under a not-yet-loaded sheet: follow it.
        let mut s = existing.borrow_mut();
        if !s.cssom_mutated && s.rules.is_empty() {
            if let Some(r) = &resolved {
                s.href = Some(r.clone());
            }
        }
        drop(s);
        veyra_style::sync_owner_attrs(node, &existing);
        return existing;
    }
    let sheet = SheetState::new();
    {
        let mut s = sheet.borrow_mut();
        s.href = resolved;
        s.owner_node = Rc::as_ptr(node) as usize;
    }
    veyra_style::attach_sheet_state(node, &sheet);
    veyra_style::sync_owner_attrs(node, &sheet);
    sheet
}

/// A root's own sheets in tree order (style/link), adopted
/// excluded — the `styleSheets` list content.
fn root_sheet_states(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
) -> Vec<(SheetRef, NodeRef)> {
    let mut out = Vec::new();
    for node in descendants_inclusive(root) {
        let (tag, ty, rel) = {
            let b = node.borrow();
            (
                b.tag_name_lower().unwrap_or_default(),
                b.get_attribute("type").unwrap_or("").to_string(),
                b.get_attribute("rel").unwrap_or("").to_string(),
            )
        };
        if tag == "style" {
            if ty.is_empty() || ty.eq_ignore_ascii_case("text/css") {
                out.push((veyra_style::style_element_sheet(&node), node));
            }
        } else if tag == "link"
            && rel
                .split_whitespace()
                .any(|t| t.eq_ignore_ascii_case("stylesheet"))
        {
            out.push((link_sheet_state(state, &node), node));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Live list proxies (StyleSheetList / CSSRuleList / MediaList /
// adoptedStyleSheets ObservableArray)
// ---------------------------------------------------------------------------

fn media_vec(source: &ListSource) -> Vec<String> {
    match source {
        ListSource::MediaSheet(sheet, owner) => {
            if let Some(owner) = owner {
                veyra_style::sync_owner_attrs(owner, sheet);
            }
            sheet.borrow().media.clone()
        }
        ListSource::MediaImport(rule) => match &rule.borrow().kind {
            RuleKind::Import { media, .. } => media.clone(),
            _ => Vec::new(),
        },
        ListSource::MediaRule(rule) => match &rule.borrow().kind {
            RuleKind::Media { media, .. } => media.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn set_media_vec(source: &ListSource, list: Vec<String>) {
    match source {
        ListSource::MediaSheet(sheet, _) => {
            sheet.borrow_mut().media = list;
            SheetState::note_change(sheet, ChangeKind::SelectorOrCondition);
        }
        ListSource::MediaImport(rule) => {
            if let RuleKind::Import { media, .. } = &mut rule.borrow_mut().kind {
                *media = list;
            }
            note_rule_change(rule, ChangeKind::SelectorOrCondition);
        }
        ListSource::MediaRule(rule) => {
            let text = media_list_text(&list);
            if let RuleKind::Media {
                media, condition, ..
            } = &mut rule.borrow_mut().kind
            {
                *media = list;
                *condition = if text.is_empty() {
                    "all".to_string()
                } else {
                    text
                };
            }
            note_rule_change(rule, ChangeKind::SelectorOrCondition);
        }
        _ => {}
    }
}

fn note_rule_change(rule: &RuleRef, kind: ChangeKind) {
    if let Some(sheet) = rule.borrow().parent_sheet.upgrade() {
        SheetState::note_change(&sheet, kind);
    }
}

fn list_len(source: &ListSource, state: &Rc<RefCell<HostState>>) -> usize {
    match source {
        ListSource::StyleSheets(root) => root_sheet_states(state, root).len(),
        ListSource::CssRulesSheet(sheet) => sheet.borrow().rules.len(),
        ListSource::CssRulesGroup(rule) => rule
            .borrow()
            .kind
            .children()
            .map(|c| c.len())
            .unwrap_or(0),
        ListSource::MediaSheet(..) | ListSource::MediaImport(_) | ListSource::MediaRule(_) => {
            media_vec(source).len()
        }
        ListSource::Adopted(root) => veyra_style::adopted_sheets_of(root).len(),
    }
}

fn list_item(
    source: &ListSource,
    state: &Rc<RefCell<HostState>>,
    index: usize,
    ctx: &mut Context,
) -> Option<BoaValue> {
    match source {
        ListSource::StyleSheets(root) => root_sheet_states(state, root)
            .get(index)
            .map(|(sheet, owner)| {
                BoaValue::from(wrap_sheet(state, sheet, Some(owner.clone()), ctx))
            }),
        ListSource::CssRulesSheet(sheet) => sheet
            .borrow()
            .rules
            .get(index)
            .cloned()
            .map(|r| BoaValue::from(wrap_rule(state, &r, ctx))),
        ListSource::CssRulesGroup(rule) => rule
            .borrow()
            .kind
            .children()
            .and_then(|c| c.get(index).cloned())
            .map(|r| BoaValue::from(wrap_rule(state, &r, ctx))),
        ListSource::MediaSheet(..) | ListSource::MediaImport(_) | ListSource::MediaRule(_) => {
            media_vec(source).get(index).map(|q| js_str(q))
        }
        ListSource::Adopted(root) => veyra_style::adopted_sheets_of(root)
            .get(index)
            .map(|sheet| BoaValue::from(wrap_sheet(state, sheet, None, ctx))),
    }
}

fn list_items(
    source: &ListSource,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Vec<BoaValue> {
    (0..list_len(source, state))
        .filter_map(|i| list_item(source, state, i, ctx))
        .collect()
}

fn array_iterator(items: Vec<BoaValue>, ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let array = JsArray::from_iter(items, ctx);
    let obj = JsObject::from(array);
    let iter_fn = obj.get(JsSymbol::iterator(), ctx)?;
    let Some(func) = iter_fn.as_object().and_then(JsFunction::from_object) else {
        return Err(type_error("array iterator unavailable"));
    };
    func.call(&BoaValue::from(obj), &[], ctx)
}

fn list_trap_data(
    args: &[BoaValue],
) -> Result<(JsObject, Rc<RefCell<HostState>>, ListSource), BoaError> {
    let target = args
        .first()
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("list proxy trap called without a target"))?;
    let data = target
        .downcast_ref::<ListTrapData>()
        .ok_or_else(|| type_error("list proxy target has no trap data"))?;
    Ok((target.clone(), data.state.clone(), data.source.clone()))
}

fn list_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, source) = list_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("list proxy get trap called without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(idx) = canonical_index(&key_str) {
            return Ok(list_item(&source, &state, idx, ctx)
                .unwrap_or_else(BoaValue::undefined));
        }
    }
    target.get(pkey, ctx)
}

fn list_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, source) = list_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("list proxy set trap called without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    let value = args.get(2).cloned().unwrap_or_default();
    if let Some(key_str) = trap_key_string(&pkey) {
        if let ListSource::Adopted(root) = &source {
            if key_str == "length" {
                let n = value.to_number(ctx).unwrap_or(0.0);
                adopted_set_length(&state, root, n, ctx)?;
                return Ok(BoaValue::from(true));
            }
            if let Some(idx) = canonical_index(&key_str) {
                adopted_set_index(&state, root, idx, &value, ctx)?;
                return Ok(BoaValue::from(true));
            }
        } else if canonical_index(&key_str).is_some() || key_str == "length" {
            // Read-only indexed/length surface (StyleSheetList,
            // CSSRuleList, MediaList): silent no-op.
            return Ok(BoaValue::from(true));
        }
    }
    let ok = target.set(pkey, value, false, ctx)?;
    Ok(BoaValue::from(ok))
}

fn list_trap_delete(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, source) = list_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("list proxy delete trap called without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(idx) = canonical_index(&key_str) {
            if let ListSource::Adopted(root) = &source {
                // ObservableArray delete shifts down.
                let mut list = veyra_style::adopted_sheets_of(root);
                if idx < list.len() {
                    list.remove(idx);
                    commit_adopted(&state, root, list);
                }
            }
            return Ok(BoaValue::from(true));
        }
    }
    let ok = target.delete_property_or_throw(pkey, ctx)?;
    Ok(BoaValue::from(ok))
}

fn list_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, state, source) = list_trap_data(args)?;
    let keys: Vec<BoaValue> = (0..list_len(&source, &state))
        .map(|i| BoaValue::from(JsString::from(i.to_string())))
        .collect();
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

fn list_trap_get_own_property_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, state, source) = list_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("list proxy descriptor trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(idx) = canonical_index(&key_str) {
            if let Some(item) = list_item(&source, &state, idx, ctx) {
                let desc = ObjectInitializer::new(ctx).build();
                for (field, value) in [
                    ("value", item),
                    ("writable", BoaValue::from(true)),
                    ("enumerable", BoaValue::from(true)),
                    ("configurable", BoaValue::from(true)),
                ] {
                    define_data(&desc, field, value, true, true, true, ctx)
                        .map_err(|e| type_error(e.to_string()))?;
                }
                return Ok(BoaValue::from(desc));
            }
        }
    }
    Ok(BoaValue::undefined())
}

fn list_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, source) = list_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("list proxy has trap called without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(idx) = canonical_index(&key_str) {
            return Ok(BoaValue::from(idx < list_len(&source, &state)));
        }
    }
    Ok(BoaValue::from(target.has_property(pkey, ctx)?))
}

// ---------------------------------------------------------------------------
// adoptedStyleSheets (ObservableArray)
// ---------------------------------------------------------------------------

/// Element conversion + validation: a non-CSSStyleSheet is a
/// TypeError (WebIDL conversion); a non-constructed or
/// cross-document sheet is the ED `NotAllowedError`.
fn validate_adoptable(
    root: &NodeRef,
    value: &BoaValue,
    ctx: &mut Context,
) -> Result<SheetRef, BoaError> {
    let sheet = value
        .as_object()
        .and_then(|obj| {
            obj.downcast_ref::<SheetData>()
                .map(|data| data.sheet.clone())
        })
        .ok_or_else(|| {
            type_error("adoptedStyleSheets element is not a CSSStyleSheet")
        })?;
    let doc_ptr = document_of(root)
        .map(|d| Rc::as_ptr(&d) as usize)
        .unwrap_or(0);
    let (constructed, constructor_document) = {
        let s = sheet.borrow();
        (s.constructed, s.constructor_document)
    };
    if !constructed || constructor_document != doc_ptr {
        return Err(throw_dom_exception(
            ctx,
            "NotAllowedError",
            "adoptedStyleSheets: sheet is not a constructed stylesheet of this document",
        ));
    }
    Ok(sheet)
}

/// Replace a root's adopted list, maintaining each sheet's
/// adopter reverse index (with multiplicity — duplicates are
/// not deduplicated, ED final-sheets order).
fn commit_adopted(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    new_list: Vec<SheetRef>,
) {
    let root_ptr = Rc::as_ptr(root) as usize;
    let backing = veyra_style::adopted_list_ref(root);
    let old_list = backing.borrow().clone();
    for sheet in &old_list {
        let mut s = sheet.borrow_mut();
        if let Some(pos) = s.adopters.iter().position(|p| *p == root_ptr) {
            s.adopters.remove(pos);
        }
    }
    for sheet in &new_list {
        sheet.borrow_mut().adopters.push(root_ptr);
        SheetState::note_change(sheet, ChangeKind::SheetSetOrderChange);
    }
    *backing.borrow_mut() = new_list;
    mark_mutated(state);
}

fn adopted_set_index(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    index: usize,
    value: &BoaValue,
    ctx: &mut Context,
) -> Result<(), BoaError> {
    let sheet = validate_adoptable(root, value, ctx)?;
    let mut list = veyra_style::adopted_sheets_of(root);
    if index < list.len() {
        list[index] = sheet;
    } else if index == list.len() {
        list.push(sheet);
    } else {
        return Err(throw_dom_exception(
            ctx,
            "NotAllowedError",
            "adoptedStyleSheets: index beyond length",
        ));
    }
    commit_adopted(state, root, list);
    Ok(())
}

fn adopted_set_length(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    n: f64,
    ctx: &mut Context,
) -> Result<(), BoaError> {
    if n.is_nan() || n < 0.0 || n.fract() != 0.0 {
        return Err(throw_dom_exception(
            ctx,
            "RangeError",
            "adoptedStyleSheets: invalid length",
        ));
    }
    let mut list = veyra_style::adopted_sheets_of(root);
    if (n as usize) < list.len() {
        list.truncate(n as usize);
        commit_adopted(state, root, list);
        Ok(())
    } else if (n as usize) == list.len() {
        Ok(())
    } else {
        // Growing would insert undefined elements, which fail
        // validation.
        Err(throw_dom_exception(
            ctx,
            "NotAllowedError",
            "adoptedStyleSheets: cannot grow length with undefined elements",
        ))
    }
}

/// Assignment conversion: array / array-like (length +
/// indices, which covers another root's adoptedStyleSheets).
fn adopted_assign(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    value: &BoaValue,
    ctx: &mut Context,
) -> Result<(), BoaError> {
    let obj = value.as_object().ok_or_else(|| {
        type_error("adoptedStyleSheets: value is not an iterable of CSSStyleSheet")
    })?;
    let length = obj
        .get(js_string!("length"), ctx)
        .ok()
        .and_then(|v| v.to_number(ctx).ok())
        .filter(|n| n.is_finite() && *n >= 0.0)
        .ok_or_else(|| {
            type_error("adoptedStyleSheets: value is not an iterable of CSSStyleSheet")
        })? as usize;
    // Validate everything before mutating (atomic assignment).
    let mut sheets = Vec::with_capacity(length);
    for i in 0..length {
        let item = obj.get(JsString::from(i.to_string()), ctx)?;
        sheets.push(validate_adoptable(root, &item, ctx)?);
    }
    commit_adopted(state, root, sheets);
    Ok(())
}

fn install_adopted_members(
    target: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
) -> Result<(), BoaError> {
    let root_push = root.clone();
    set_method(target, ctx, state, "push", 1, move |_this, args, state, ctx| {
        let mut sheets = Vec::with_capacity(args.len());
        for arg in args {
            sheets.push(validate_adoptable(&root_push, arg, ctx)?);
        }
        let mut list = veyra_style::adopted_sheets_of(&root_push);
        list.extend(sheets);
        let len = list.len();
        commit_adopted(state, &root_push, list);
        Ok(BoaValue::from(len as f64))
    });
    let root_pop = root.clone();
    set_method(target, ctx, state, "pop", 0, move |_this, _args, state, ctx| {
        let mut list = veyra_style::adopted_sheets_of(&root_pop);
        match list.pop() {
            Some(sheet) => {
                commit_adopted(state, &root_pop, list);
                Ok(BoaValue::from(wrap_sheet(state, &sheet, None, ctx)))
            }
            None => Ok(BoaValue::undefined()),
        }
    });
    let root_shift = root.clone();
    set_method(target, ctx, state, "shift", 0, move |_this, _args, state, ctx| {
        let mut list = veyra_style::adopted_sheets_of(&root_shift);
        if list.is_empty() {
            return Ok(BoaValue::undefined());
        }
        let sheet = list.remove(0);
        commit_adopted(state, &root_shift, list);
        Ok(BoaValue::from(wrap_sheet(state, &sheet, None, ctx)))
    });
    let root_unshift = root.clone();
    set_method(target, ctx, state, "unshift", 1, move |_this, args, state, ctx| {
        let mut sheets = Vec::with_capacity(args.len());
        for arg in args {
            sheets.push(validate_adoptable(&root_unshift, arg, ctx)?);
        }
        let mut list = veyra_style::adopted_sheets_of(&root_unshift);
        sheets.extend(list);
        let len = sheets.len();
        commit_adopted(state, &root_unshift, sheets);
        Ok(BoaValue::from(len as f64))
    });
    let root_splice = root.clone();
    set_method(target, ctx, state, "splice", 2, move |_this, args, state, ctx| {
        let mut list = veyra_style::adopted_sheets_of(&root_splice);
        let len = list.len() as i64;
        let start_raw = args
            .first()
            .and_then(|v| v.to_number(ctx).ok())
            .unwrap_or(0.0) as i64;
        let start = if start_raw < 0 {
            (len + start_raw).max(0)
        } else {
            start_raw.min(len)
        } as usize;
        let delete_count = if args.len() < 2 {
            list.len() - start
        } else {
            let n = args[1].to_number(ctx).unwrap_or(0.0) as i64;
            n.clamp(0, (list.len() - start) as i64) as usize
        };
        let mut sheets = Vec::new();
        for arg in args.iter().skip(2) {
            sheets.push(validate_adoptable(&root_splice, arg, ctx)?);
        }
        let removed: Vec<SheetRef> = list
            .splice(start..start + delete_count, sheets)
            .collect();
        commit_adopted(state, &root_splice, list);
        let values: Vec<BoaValue> = removed
            .iter()
            .map(|s| BoaValue::from(wrap_sheet(state, s, None, ctx)))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    let root_index_of = root.clone();
    set_method(target, ctx, state, "indexOf", 1, move |_this, args, _state, ctx| {
        let _ = ctx;
        let Some(sheet) = args.first().and_then(|v| {
            v.as_object().and_then(|obj| {
                obj.downcast_ref::<SheetData>()
                    .map(|data| data.sheet.clone())
            })
        }) else {
            return Ok(BoaValue::from(-1));
        };
        let list = veyra_style::adopted_sheets_of(&root_index_of);
        let pos = list
            .iter()
            .position(|s| Rc::ptr_eq(s, &sheet))
            .map(|p| p as i64)
            .unwrap_or(-1);
        Ok(BoaValue::from(pos as f64))
    });
    let root_includes = root.clone();
    set_method(target, ctx, state, "includes", 1, move |_this, args, _state, _ctx| {
        let Some(sheet) = args.first().and_then(|v| {
            v.as_object().and_then(|obj| {
                obj.downcast_ref::<SheetData>()
                    .map(|data| data.sheet.clone())
            })
        }) else {
            return Ok(js_bool(false));
        };
        let list = veyra_style::adopted_sheets_of(&root_includes);
        Ok(js_bool(list.iter().any(|s| Rc::ptr_eq(s, &sheet))))
    });
    Ok(())
}

fn install_media_members(
    target: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    source: &ListSource,
) -> Result<(), BoaError> {
    let src = source.clone();
    let get = native_fn(ctx, "get mediaText", 0, state, move |_this, _args, _state, _ctx| {
        Ok(js_str(&media_list_text(&media_vec(&src))))
    });
    let src = source.clone();
    let set = native_fn(ctx, "set mediaText", 1, state, move |_this, args, state, ctx| {
        let text = arg_string(args, 0, ctx)?;
        set_media_vec(&src, parse_media_list(&text));
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(target, "mediaText", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let src = source.clone();
    set_method(target, ctx, state, "appendMedium", 1, move |_this, args, state, ctx| {
        let medium = arg_string(args, 0, ctx)?;
        let mut list = media_vec(&src);
        media_list_append(&mut list, &medium);
        set_media_vec(&src, list);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    let src = source.clone();
    set_method(target, ctx, state, "deleteMedium", 1, move |_this, args, state, ctx| {
        let medium = arg_string(args, 0, ctx)?;
        let mut list = media_vec(&src);
        media_list_delete(&mut list, &medium).map_err(|e| cssom_err(ctx, e))?;
        set_media_vec(&src, list);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    Ok(())
}

fn build_list_proxy(
    state: &Rc<RefCell<HostState>>,
    source: ListSource,
    proto_name: &str,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    let proto = proto_of(state, proto_name, ctx);
    let target = ObjectInitializer::with_native_data_and_proto(
        ListTrapData {
            state: state.clone(),
            source: source.clone(),
        },
        proto,
        ctx,
    )
    .build();
    // length + item + iterator on the target, closing over
    // the plain-Rust source (element.style precedent).
    let src = source.clone();
    let get = native_fn(ctx, "get length", 0, state, move |_this, _args, state, _ctx| {
        Ok(BoaValue::from(list_len(&src, state) as f64))
    });
    // adoptedStyleSheets length is writable (ObservableArray);
    // the setter routes through the same validation as the
    // proxy set trap.
    let set = match &source {
        ListSource::Adopted(root) => {
            let root = root.clone();
            Some(native_fn(ctx, "set length", 1, state, move |_this, args, state, ctx| {
                let n = args
                    .first()
                    .and_then(|v| v.to_number(ctx).ok())
                    .unwrap_or(0.0);
                adopted_set_length(state, &root, n, ctx)?;
                Ok(BoaValue::undefined())
            }))
        }
        _ => None,
    };
    define_accessor(&target, "length", Some(get), set, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let src = source.clone();
    set_method(&target, ctx, state, "item", 1, move |_this, args, state, ctx| {
        if args.is_empty() {
            return Err(type_error("item() requires an index argument"));
        }
        let idx = arg_index(args, 0, ctx);
        Ok(list_item(&src, state, idx, ctx).unwrap_or_else(BoaValue::null))
    });
    let src = source.clone();
    let iter = native_fn(ctx, "values", 0, state, move |_this, _args, state, ctx| {
        array_iterator(list_items(&src, state, ctx), ctx)
    });
    let _ = target.set(JsSymbol::iterator(), iter, false, ctx);
    match &source {
        ListSource::Adopted(root) => install_adopted_members(&target, ctx, state, root)?,
        ListSource::MediaSheet(..) | ListSource::MediaImport(_) | ListSource::MediaRule(_) => {
            install_media_members(&target, ctx, state, &source)?;
        }
        _ => {}
    }
    let proxy = JsProxy::builder(target)
        .get(list_trap_get)
        .set(list_trap_set)
        .delete_property(list_trap_delete)
        .own_keys(list_trap_own_keys)
        .get_own_property_descriptor(list_trap_get_own_property_descriptor)
        .has(list_trap_has)
        .build(ctx)?;
    Ok(JsObject::from(proxy))
}

fn cached_list(
    state: &Rc<RefCell<HostState>>,
    key: &str,
    source: ListSource,
    proto_name: &str,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    if let Some(obj) = get_from_refs(state, key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proxy = build_list_proxy(state, source, proto_name, ctx)?;
    store_in_refs(state, key, BoaValue::from(proxy.clone()), ctx);
    Ok(BoaValue::from(proxy))
}

fn style_sheets_list(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    cached_list(
        state,
        &format!("__cssom_sheets_{:p}", Rc::as_ptr(root)),
        ListSource::StyleSheets(root.clone()),
        "StyleSheetList",
        ctx,
    )
}

fn adopted_list(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    cached_list(
        state,
        &format!("__cssom_adopted_{:p}", Rc::as_ptr(root)),
        ListSource::Adopted(root.clone()),
        "CSSStyleSheetListAdopted",
        ctx,
    )
}

fn sheet_rules_list(
    state: &Rc<RefCell<HostState>>,
    sheet: &SheetRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    cached_list(
        state,
        &format!("__cssom_rules_sheet_{}", sheet.borrow().id),
        ListSource::CssRulesSheet(sheet.clone()),
        "CSSRuleList",
        ctx,
    )
}

fn group_rules_list(
    state: &Rc<RefCell<HostState>>,
    rule: &RuleRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    cached_list(
        state,
        &format!("__cssom_rules_group_{}", rule.borrow().id),
        ListSource::CssRulesGroup(rule.clone()),
        "CSSRuleList",
        ctx,
    )
}

fn media_list_value(
    state: &Rc<RefCell<HostState>>,
    source: ListSource,
    key: String,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    cached_list(state, &key, source, "MediaList", ctx)
}

// ---------------------------------------------------------------------------
// Declaration proxy (CSSStyleDeclaration for style/font-face rules)
// ---------------------------------------------------------------------------

fn rule_decls(rule: &RuleRef) -> CssStyleDeclaration {
    match &rule.borrow().kind {
        RuleKind::Style { declarations, .. } => declarations.clone(),
        RuleKind::FontFace { declarations } => declarations.clone(),
        RuleKind::Keyframe { declarations, .. } => declarations.clone(),
        _ => CssStyleDeclaration::default(),
    }
}

fn with_rule_decls<R>(
    rule: &RuleRef,
    f: impl FnOnce(&mut CssStyleDeclaration) -> R,
) -> Option<R> {
    let mut node = rule.borrow_mut();
    match &mut node.kind {
        RuleKind::Style { declarations, .. } => Some(f(declarations)),
        RuleKind::FontFace { declarations } => Some(f(declarations)),
        RuleKind::Keyframe { declarations, .. } => Some(f(declarations)),
        _ => None,
    }
}

fn decl_mutated(state: &Rc<RefCell<HostState>>, rule: &RuleRef) {
    note_rule_change(rule, ChangeKind::DeclarationsOnly);
    mark_mutated(state);
}

/// setProperty core, shared by the method and the named
/// setter. Custom names keep case; unsupported properties
/// and invalid values are silent no-ops (never fake-stored);
/// empty value removes.
fn decl_set_one(
    state: &Rc<RefCell<HostState>>,
    rule: &RuleRef,
    name: &str,
    value: &str,
    important: bool,
) {
    if value.is_empty() {
        let removed = with_rule_decls(rule, |decls| decls.remove(name));
        if removed == Some(true) {
            decl_mutated(state, rule);
        }
        return;
    }
    let Some(mut parsed) = parse_single_declaration(name, value) else {
        return;
    };
    if !declaration_valid(&parsed) {
        return;
    }
    if important {
        parsed.important = true;
    }
    with_rule_decls(rule, |decls| apply_declaration(decls, parsed));
    decl_mutated(state, rule);
}

fn decl_trap_data(
    args: &[BoaValue],
) -> Result<(JsObject, Rc<RefCell<HostState>>, RuleRef), BoaError> {
    let target = args
        .first()
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("declaration proxy trap without a target"))?;
    let data = target
        .downcast_ref::<DeclTrapData>()
        .ok_or_else(|| type_error("declaration proxy target has no trap data"))?;
    Ok((target.clone(), data.state.clone(), data.rule.clone()))
}

fn decl_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, rule) = decl_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("declaration get trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return target.get(pkey, ctx);
        }
        let decls = rule_decls(&rule);
        if let Some(idx) = canonical_index(&key_str) {
            return Ok(match decls.declarations.get(idx) {
                Some(d) => js_str(&d.property),
                None => BoaValue::undefined(),
            });
        }
        if let Some(kebab) = kebab_for_key(&key_str) {
            return Ok(match decls.get(&kebab) {
                Some(d) => js_str(&d.raw_value),
                None => js_str(""),
            });
        }
        if let Some(d) = decls.get(&key_str) {
            return Ok(js_str(&d.raw_value));
        }
        return Ok(BoaValue::undefined());
    }
    target.get(pkey, ctx)
}

fn decl_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, rule) = decl_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("declaration set trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            let value = args.get(2).cloned().unwrap_or_default();
            let ok = target.set(pkey, value, false, ctx)?;
            return Ok(BoaValue::from(ok));
        }
        if canonical_index(&key_str).is_some() || key_str.starts_with("--") {
            return Ok(BoaValue::from(true));
        }
        if let Some(kebab) = kebab_for_key(&key_str) {
            let value = arg_string(args, 2, ctx)?;
            decl_set_one(&state, &rule, &kebab, &value, false);
        }
        return Ok(BoaValue::from(true));
    }
    let value = args.get(2).cloned().unwrap_or_default();
    let ok = target.set(pkey, value, false, ctx)?;
    Ok(BoaValue::from(ok))
}

fn decl_trap_delete(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, rule) = decl_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("declaration delete trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if !target.has_property(JsString::from(key_str.as_str()), ctx)?
            && canonical_index(&key_str).is_none()
            && !key_str.starts_with("--")
        {
            if let Some(kebab) = kebab_for_key(&key_str) {
                decl_set_one(&state, &rule, &kebab, "", false);
                return Ok(BoaValue::from(true));
            }
        }
    }
    let ok = target.delete_property_or_throw(pkey, ctx)?;
    Ok(BoaValue::from(ok))
}

fn decl_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, rule) = decl_trap_data(args)?;
    let keys: Vec<BoaValue> = (0..rule_decls(&rule).declarations.len())
        .map(|i| BoaValue::from(JsString::from(i.to_string())))
        .collect();
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

fn decl_trap_get_own_property_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, rule) = decl_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("declaration descriptor trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(idx) = canonical_index(&key_str) {
            let decls = rule_decls(&rule);
            if let Some(d) = decls.declarations.get(idx) {
                let desc = ObjectInitializer::new(ctx).build();
                for (field, value) in [
                    ("value", js_str(&d.property)),
                    ("writable", BoaValue::from(true)),
                    ("enumerable", BoaValue::from(true)),
                    ("configurable", BoaValue::from(true)),
                ] {
                    define_data(&desc, field, value, true, true, true, ctx)
                        .map_err(|e| type_error(e.to_string()))?;
                }
                return Ok(BoaValue::from(desc));
            }
        }
    }
    Ok(BoaValue::undefined())
}

fn decl_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, rule) = decl_trap_data(args)?;
    let key = args
        .get(1)
        .ok_or_else(|| type_error("declaration has trap without a key"))?;
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return Ok(BoaValue::from(true));
        }
        let decls = rule_decls(&rule);
        if let Some(idx) = canonical_index(&key_str) {
            return Ok(BoaValue::from(idx < decls.declarations.len()));
        }
        if kebab_for_key(&key_str).is_some() {
            return Ok(BoaValue::from(true));
        }
        return Ok(BoaValue::from(decls.get(&key_str).is_some()));
    }
    Ok(BoaValue::from(target.has_property(pkey, ctx)?))
}

fn declaration_value(
    state: &Rc<RefCell<HostState>>,
    rule: &RuleRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let key = format!("__cssom_decl_{}", rule.borrow().id);
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proto = proto_of(state, "CSSStyleDeclaration", ctx);
    let target = ObjectInitializer::with_native_data_and_proto(
        DeclTrapData {
            state: state.clone(),
            rule: rule.clone(),
        },
        proto,
        ctx,
    )
    .build();
    install_declaration_members(&target, ctx, state, rule)?;
    let proxy = JsProxy::builder(target)
        .get(decl_trap_get)
        .set(decl_trap_set)
        .delete_property(decl_trap_delete)
        .own_keys(decl_trap_own_keys)
        .get_own_property_descriptor(decl_trap_get_own_property_descriptor)
        .has(decl_trap_has)
        .build(ctx)?;
    let obj = JsObject::from(proxy);
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    Ok(BoaValue::from(obj))
}

fn install_declaration_members(
    target: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    rule: &RuleRef,
) -> Result<(), BoaError> {
    let r = rule.clone();
    let get = native_fn(ctx, "get length", 0, state, move |_this, _args, _state, _ctx| {
        Ok(BoaValue::from(rule_decls(&r).declarations.len() as f64))
    });
    define_accessor(target, "length", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let r = rule.clone();
    let get = native_fn(ctx, "get cssText", 0, state, move |_this, _args, _state, _ctx| {
        Ok(js_str(&rule_decls(&r).to_css()))
    });
    let r = rule.clone();
    let set = native_fn(ctx, "set cssText", 1, state, move |_this, args, state, ctx| {
        let value = arg_string(args, 0, ctx)?;
        let mut decls = parse_inline_style(&value);
        decls.declarations.retain(|d| declaration_valid(d));
        with_rule_decls(&r, |slot| *slot = decls);
        decl_mutated(state, &r);
        Ok(BoaValue::undefined())
    });
    define_accessor(target, "cssText", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let r = rule.clone();
    let get = native_fn(ctx, "get parentRule", 0, state, move |_this, _args, state, ctx| {
        Ok(BoaValue::from(wrap_rule(state, &r, ctx)))
    });
    define_accessor(target, "parentRule", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let r = rule.clone();
    set_method(target, ctx, state, "getPropertyValue", 1, move |_this, args, _state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        let name = if raw.starts_with("--") {
            raw
        } else {
            raw.to_ascii_lowercase()
        };
        Ok(match rule_decls(&r).get(&name) {
            Some(d) => js_str(&d.raw_value),
            None => js_str(""),
        })
    });
    let r = rule.clone();
    set_method(target, ctx, state, "getPropertyPriority", 1, move |_this, args, _state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        let name = if raw.starts_with("--") {
            raw
        } else {
            raw.to_ascii_lowercase()
        };
        Ok(match rule_decls(&r).get(&name) {
            Some(d) if d.important => js_str("important"),
            _ => js_str(""),
        })
    });
    let r = rule.clone();
    set_method(target, ctx, state, "setProperty", 3, move |_this, args, state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        let name = if raw.starts_with("--") {
            raw
        } else {
            raw.to_ascii_lowercase()
        };
        let value = arg_string(args, 1, ctx)?;
        let priority = arg_string(args, 2, ctx)?;
        if !priority.is_empty() && !priority.eq_ignore_ascii_case("important") {
            return Ok(BoaValue::undefined());
        }
        if !name.starts_with("--") && kebab_for_key(&name).is_none() {
            return Ok(BoaValue::undefined());
        }
        decl_set_one(
            state,
            &r,
            &name,
            &value,
            priority.eq_ignore_ascii_case("important"),
        );
        Ok(BoaValue::undefined())
    });
    let r = rule.clone();
    set_method(target, ctx, state, "removeProperty", 1, move |_this, args, state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        let name = if raw.starts_with("--") {
            raw
        } else {
            raw.to_ascii_lowercase()
        };
        let old = rule_decls(&r)
            .get(&name)
            .map(|d| d.raw_value.clone())
            .unwrap_or_default();
        decl_set_one(state, &r, &name, "", false);
        Ok(js_str(&old))
    });
    let r = rule.clone();
    set_method(target, ctx, state, "item", 1, move |_this, args, _state, ctx| {
        if args.is_empty() {
            return Err(type_error("item() requires an index argument"));
        }
        let idx = arg_index(args, 0, ctx);
        Ok(match rule_decls(&r).declarations.get(idx) {
            Some(d) => js_str(&d.property),
            None => js_str(""),
        })
    });
    let r = rule.clone();
    let iter = native_fn(ctx, "values", 0, state, move |_this, _args, _state, ctx| {
        let names: Vec<BoaValue> = rule_decls(&r)
            .declarations
            .iter()
            .map(|d| js_str(&d.property))
            .collect();
        array_iterator(names, ctx)
    });
    let _ = target.set(JsSymbol::iterator(), iter, false, ctx);
    Ok(())
}

// ---------------------------------------------------------------------------
// Sheet / rule members + installation
// ---------------------------------------------------------------------------

fn media_text_of_value(value: &BoaValue, ctx: &mut Context) -> Result<String, BoaError> {
    if let Some(obj) = value.as_object() {
        if let Ok(media_text) = obj.get(js_string!("mediaText"), ctx) {
            if let Some(s) = media_text.as_string() {
                return Ok(s.to_std_string_lossy());
            }
        }
    }
    Ok(value.to_string(ctx)?.to_std_string_lossy())
}

fn set_sheet_disabled(
    state: &Rc<RefCell<HostState>>,
    sheet: &SheetRef,
    owner: &Option<NodeRef>,
    value: bool,
) {
    {
        let mut s = sheet.borrow_mut();
        s.disabled = value;
        s.sync_disabled_attr = Some(value);
    }
    if let Some(owner) = owner {
        if value {
            owner.borrow_mut().set_attribute("disabled", "");
        } else {
            owner.borrow_mut().remove_attribute("disabled");
        }
    }
    SheetState::note_change(sheet, ChangeKind::SheetSetOrderChange);
    mark_mutated(state);
}

/// ED replace/replaceSync core: constructed + not disallowed,
/// @import rules dropped (never fetched), disallow flag held
/// across the parse.
fn do_replace(
    state: &Rc<RefCell<HostState>>,
    sheet: &SheetRef,
    text: &str,
    ctx: &mut Context,
) -> Result<(), BoaError> {
    {
        let s = sheet.borrow();
        if !s.constructed || s.disallow_modification {
            return Err(throw_dom_exception(
                ctx,
                "NotAllowedError",
                "replace/replaceSync: sheet is not a constructed stylesheet",
            ));
        }
    }
    sheet.borrow_mut().disallow_modification = true;
    let parsed = Stylesheet::parse(text);
    SheetState::replace_with_stylesheet(sheet, &parsed, true);
    sheet.borrow_mut().disallow_modification = false;
    mark_mutated(state);
    Ok(())
}

fn install_style_sheet_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        this_sheet(this)?;
        Ok(js_str("text/css"))
    });
    define_accessor(proto, "type", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get href", 0, state, |this, _args, _state, _ctx| {
        let (sheet, _owner) = this_sheet(this)?;
        let href = sheet.borrow().href.clone();
        Ok(match &href {
            Some(href) => js_str(href),
            None => BoaValue::null(),
        })
    });
    define_accessor(proto, "href", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get title", 0, state, |this, _args, _state, _ctx| {
        let (sheet, owner) = this_sheet(this)?;
        if let Some(owner) = &owner {
            veyra_style::sync_owner_attrs(owner, &sheet);
        }
        let title = sheet.borrow().title.clone(); Ok(js_str(&title))
    });
    define_accessor(proto, "title", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get media", 0, state, |this, _args, state, ctx| {
        let (sheet, owner) = this_sheet(this)?;
        let key = format!("__cssom_media_sheet_{}", sheet.borrow().id);
        media_list_value(state, ListSource::MediaSheet(sheet, owner), key, ctx)
    });
    let set = native_fn(ctx, "set media", 1, state, |this, args, state, ctx| {
        // [PutForwards=mediaText]
        let (sheet, owner) = this_sheet(this)?;
        let text = media_text_of_value(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
        set_media_vec(
            &ListSource::MediaSheet(sheet, owner),
            parse_media_list(&text),
        );
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "media", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get disabled", 0, state, |this, _args, _state, _ctx| {
        let (sheet, owner) = this_sheet(this)?;
        if let Some(owner) = &owner {
            veyra_style::sync_owner_attrs(owner, &sheet);
        }
        let disabled = sheet.borrow().disabled; Ok(js_bool(disabled))
    });
    let set = native_fn(ctx, "set disabled", 1, state, |this, args, state, ctx| {
        let (sheet, owner) = this_sheet(this)?;
        let value = args
            .first()
            .map(|v| v.to_boolean())
            .unwrap_or(false);
        let _ = ctx;
        set_sheet_disabled(state, &sheet, &owner, value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "disabled", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get ownerNode", 0, state, |this, _args, state, ctx| {
        let (_sheet, owner) = this_sheet(this)?;
        Ok(match owner {
            Some(node) => BoaValue::from(wrap_node(&node, ctx, state)),
            None => BoaValue::null(),
        })
    });
    define_accessor(proto, "ownerNode", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get ownerRule", 0, state, |this, _args, state, ctx| {
        let (sheet, _owner) = this_sheet(this)?;
        let parent = sheet
            .borrow()
            .parent_rule
            .as_ref()
            .and_then(|w| w.upgrade());
        Ok(match parent {
            Some(rule) => BoaValue::from(wrap_rule(state, &rule, ctx)),
            None => BoaValue::null(),
        })
    });
    define_accessor(proto, "ownerRule", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(
        ctx,
        "get parentStyleSheet",
        0,
        state,
        |this, _args, state, ctx| {
            let (sheet, _owner) = this_sheet(this)?;
            let parent_sheet = sheet
                .borrow()
                .parent_rule
                .as_ref()
                .and_then(|w| w.upgrade())
                .and_then(|rule| rule.borrow().parent_sheet.upgrade());
            Ok(match parent_sheet {
                Some(parent) => {
                    BoaValue::from(wrap_sheet(state, &parent, None, ctx))
                }
                None => BoaValue::null(),
            })
        },
    );
    define_accessor(proto, "parentStyleSheet", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    Ok(())
}

/// Re-sync a `<style>` owner's text into its sheet state
/// before CSSOM reads/mutations (author textContent writes
/// win over the last synced parse).
fn resync_style_owner(sheet: &SheetRef, owner: &Option<NodeRef>) {
    if let Some(owner) = owner {
        if owner.borrow().tag_name_lower().as_deref() == Some("style") {
            let _ = veyra_style::style_element_sheet(owner);
        } else {
            veyra_style::sync_owner_attrs(owner, sheet);
        }
    }
}

fn install_css_style_sheet_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    for name in ["cssRules", "rules"] {
        let get = native_fn(ctx, "get cssRules", 0, state, |this, _args, state, ctx| {
            let (sheet, owner) = this_sheet(this)?;
            resync_style_owner(&sheet, &owner);
            if !sheet.borrow().origin_clean {
                return Err(throw_dom_exception(
                    ctx,
                    "SecurityError",
                    "cssRules: sheet is not origin-clean",
                ));
            }
            sheet_rules_list(state, &sheet, ctx)
        });
        define_accessor(proto, name, Some(get), None, ctx)
            .map_err(|e| type_error(e.to_string()))?;
    }
    set_method(proto, ctx, state, "insertRule", 2, |this, args, state, ctx| {
        let (sheet, owner) = this_sheet(this)?;
        resync_style_owner(&sheet, &owner);
        if args.is_empty() {
            return Err(type_error("insertRule: rule argument required"));
        }
        let text = arg_string(args, 0, ctx)?;
        let index = if args.len() > 1 {
            arg_index(args, 1, ctx)
        } else {
            0
        };
        let inserted = SheetState::insert_rule(&sheet, &text, index)
            .map_err(|e| cssom_err(ctx, e))?;
        mark_mutated(state);
        Ok(BoaValue::from(inserted as f64))
    });
    set_method(proto, ctx, state, "deleteRule", 1, |this, args, state, ctx| {
        let (sheet, owner) = this_sheet(this)?;
        resync_style_owner(&sheet, &owner);
        if args.is_empty() {
            return Err(type_error("deleteRule: index argument required"));
        }
        let index = arg_index(args, 0, ctx);
        SheetState::delete_rule(&sheet, index).map_err(|e| cssom_err(ctx, e))?;
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    // Deprecated ED members, over the same paths.
    set_method(proto, ctx, state, "addRule", 3, |this, args, state, ctx| {
        let (sheet, _owner) = this_sheet(this)?;
        let selector = arg_string(args, 0, ctx)?;
        let style = arg_string(args, 1, ctx)?;
        let index = if args.len() > 2 {
            arg_index(args, 2, ctx)
        } else {
            sheet.borrow().rules.len()
        };
        SheetState::insert_rule(&sheet, &format!("{selector} {{ {style} }}"), index)
            .map_err(|e| cssom_err(ctx, e))?;
        mark_mutated(state);
        Ok(BoaValue::from(-1))
    });
    set_method(proto, ctx, state, "removeRule", 1, |this, args, state, ctx| {
        let (sheet, _owner) = this_sheet(this)?;
        let index = if args.is_empty() {
            0
        } else {
            arg_index(args, 0, ctx)
        };
        SheetState::delete_rule(&sheet, index).map_err(|e| cssom_err(ctx, e))?;
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "replaceSync", 1, |this, args, state, ctx| {
        let (sheet, _owner) = this_sheet(this)?;
        let text = arg_string(args, 0, ctx)?;
        do_replace(state, &sheet, &text, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "replace", 1, |this, args, state, ctx| {
        let (sheet, _owner) = this_sheet(this)?;
        let text = arg_string(args, 0, ctx)?;
        match do_replace(state, &sheet, &text, ctx) {
            Ok(()) => promise_resolve(ctx, this.clone()),
            Err(err) => {
                let reason = err
                    .as_opaque()
                    .cloned()
                    .unwrap_or_else(|| js_str("NotAllowedError"));
                promise_reject(ctx, reason)
            }
        }
    });
    Ok(())
}

fn same_category(a: &RuleKind, b: &RuleKind) -> bool {
    use RuleKind::*;
    matches!(
        (a, b),
        (Style { .. }, Style { .. })
            | (Media { .. }, Media { .. })
            | (Supports { .. }, Supports { .. })
            | (Container { .. }, Container { .. })
            | (Layer { .. }, Layer { .. })
            | (LayerStatement { .. }, LayerStatement { .. })
            | (Import { .. }, Import { .. })
            | (FontFace { .. }, FontFace { .. })
            | (Namespace { .. }, Namespace { .. })
    )
}

fn install_css_rule_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    let get = native_fn(ctx, "get cssText", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let text = rule.borrow().kind.css_text(); Ok(js_str(&text))
    });
    let set = native_fn(ctx, "set cssText", 1, state, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let text = arg_string(args, 0, ctx)?;
        // ED: parse; on failure or type change, do nothing.
        let Ok(parsed) = parse_rule_node(&text) else {
            return Ok(BoaValue::undefined());
        };
        let new_kind = {
            let mut parsed_node = parsed.borrow_mut();
            std::mem::replace(
                &mut parsed_node.kind,
                RuleKind::LayerStatement { names: Vec::new() },
            )
        };
        let parent_sheet = rule.borrow().parent_sheet.clone();
        {
            let mut node = rule.borrow_mut();
            if !same_category(&node.kind, &new_kind) {
                return Ok(BoaValue::undefined());
            }
            node.kind = new_kind;
        }
        if let Some(children) = rule.borrow().kind.children().cloned() {
            for child in &children {
                let mut child_node = child.borrow_mut();
                child_node.parent_sheet = parent_sheet.clone();
                child_node.parent_rule = Some(Rc::downgrade(&rule));
            }
        }
        note_rule_change(&rule, ChangeKind::GenericFull);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "cssText", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get parentRule", 0, state, |this, _args, state, ctx| {
        let rule = this_rule(this)?;
        let parent = rule
            .borrow()
            .parent_rule
            .as_ref()
            .and_then(|w| w.upgrade());
        Ok(match parent {
            Some(parent) => BoaValue::from(wrap_rule(state, &parent, ctx)),
            None => BoaValue::null(),
        })
    });
    define_accessor(proto, "parentRule", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(
        ctx,
        "get parentStyleSheet",
        0,
        state,
        |this, _args, state, ctx| {
            let rule = this_rule(this)?;
            let sheet = rule.borrow().parent_sheet.upgrade();
            Ok(match sheet {
                Some(sheet) => BoaValue::from(wrap_sheet(state, &sheet, None, ctx)),
                None => BoaValue::null(),
            })
        },
    );
    define_accessor(proto, "parentStyleSheet", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let t = rule.borrow().kind.type_number(); Ok(BoaValue::from(t))
    });
    define_accessor(proto, "type", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    Ok(())
}

fn install_grouping_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    let get = native_fn(ctx, "get cssRules", 0, state, |this, _args, state, ctx| {
        let rule = this_rule(this)?;
        group_rules_list(state, &rule, ctx)
    });
    define_accessor(proto, "cssRules", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    set_method(proto, ctx, state, "insertRule", 2, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        if args.is_empty() {
            return Err(type_error("insertRule: rule argument required"));
        }
        let text = arg_string(args, 0, ctx)?;
        let index = if args.len() > 1 {
            arg_index(args, 1, ctx)
        } else {
            0
        };
        let inserted =
            grouping_insert_rule(&rule, &text, index).map_err(|e| cssom_err(ctx, e))?;
        mark_mutated(state);
        Ok(BoaValue::from(inserted as f64))
    });
    set_method(proto, ctx, state, "deleteRule", 1, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        if args.is_empty() {
            return Err(type_error("deleteRule: index argument required"));
        }
        let index = arg_index(args, 0, ctx);
        grouping_delete_rule(&rule, index).map_err(|e| cssom_err(ctx, e))?;
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    Ok(())
}

fn condition_text_of(rule: &RuleRef) -> String {
    match &rule.borrow().kind {
        RuleKind::Media { condition, .. }
        | RuleKind::Supports { condition, .. }
        | RuleKind::Container { condition, .. } => condition.clone(),
        _ => String::new(),
    }
}

fn install_condition_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    // conditionText mutation is Tier 2: getter only, honest.
    let get = native_fn(
        ctx,
        "get conditionText",
        0,
        state,
        |this, _args, _state, _ctx| {
            let rule = this_rule(this)?;
            let text = condition_text_of(&rule); Ok(js_str(&text))
        },
    );
    define_accessor(proto, "conditionText", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    Ok(())
}

fn install_rule_subtype_members(
    protos: &std::collections::HashMap<&'static str, JsObject>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    // CSSStyleRule: selectorText + style. No grouping members
    // (no style-rule nesting in the AST — absent, not fake).
    let proto = &protos["CSSStyleRule"];
    let get = native_fn(ctx, "get selectorText", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Style { selectors, .. } => js_str(&selectors.to_css()),
            _ => js_str(""),
        })
    });
    let set = native_fn(ctx, "set selectorText", 1, state, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let text = arg_string(args, 0, ctx)?;
        // Invalid selector: silent no-op (ED).
        if let Ok(selectors) = SelectorList::parse(&text) {
            if let RuleKind::Style { selectors: slot, .. } = &mut rule.borrow_mut().kind {
                *slot = selectors;
            }
            note_rule_change(&rule, ChangeKind::SelectorOrCondition);
            mark_mutated(state);
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "selectorText", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    for name in ["CSSStyleRule", "CSSFontFaceRule", "CSSKeyframeRule"] {
        let proto = &protos[name];
        let get = native_fn(ctx, "get style", 0, state, |this, _args, state, ctx| {
            let rule = this_rule(this)?;
            declaration_value(state, &rule, ctx)
        });
        define_accessor(proto, "style", Some(get), None, ctx)
            .map_err(|e| type_error(e.to_string()))?;
    }
    // CSSMediaRule: media (PutForwards) — conditionText is on
    // the condition proto.
    let proto = &protos["CSSMediaRule"];
    let get = native_fn(ctx, "get media", 0, state, |this, _args, state, ctx| {
        let rule = this_rule(this)?;
        let key = format!("__cssom_media_rule_{}", rule.borrow().id);
        media_list_value(state, ListSource::MediaRule(rule), key, ctx)
    });
    let set = native_fn(ctx, "set media", 1, state, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let text = media_text_of_value(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
        set_media_vec(&ListSource::MediaRule(rule), parse_media_list(&text));
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "media", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    // CSSContainerRule: containerName.
    let proto = &protos["CSSContainerRule"];
    let get = native_fn(ctx, "get containerName", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Container { name, .. } => js_str(name.as_deref().unwrap_or("")),
            _ => js_str(""),
        })
    });
    define_accessor(proto, "containerName", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    // CSSLayerBlockRule: name.
    let proto = &protos["CSSLayerBlockRule"];
    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Layer { name, .. } => js_str(name.as_deref().unwrap_or("")),
            _ => js_str(""),
        })
    });
    define_accessor(proto, "name", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    // CSSLayerStatementRule: nameList (snapshot array).
    let proto = &protos["CSSLayerStatementRule"];
    let get = native_fn(ctx, "get nameList", 0, state, |this, _args, _state, ctx| {
        let rule = this_rule(this)?;
        let names: Vec<BoaValue> = match &rule.borrow().kind {
            RuleKind::LayerStatement { names } => {
                names.iter().map(|n| js_str(n)).collect()
            }
            _ => Vec::new(),
        };
        Ok(BoaValue::from(JsArray::from_iter(names, ctx)))
    });
    define_accessor(proto, "nameList", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    // CSSImportRule: href / media / styleSheet / layerName /
    // supportsText.
    let proto = &protos["CSSImportRule"];
    let get = native_fn(ctx, "get href", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Import { url, .. } => js_str(url),
            _ => js_str(""),
        })
    });
    define_accessor(proto, "href", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get media", 0, state, |this, _args, state, ctx| {
        let rule = this_rule(this)?;
        let key = format!("__cssom_media_import_{}", rule.borrow().id);
        media_list_value(state, ListSource::MediaImport(rule), key, ctx)
    });
    let set = native_fn(ctx, "set media", 1, state, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let text = media_text_of_value(args.first().unwrap_or(&BoaValue::undefined()), ctx)?;
        set_media_vec(&ListSource::MediaImport(rule), parse_media_list(&text));
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "media", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get styleSheet", 0, state, |this, _args, state, ctx| {
        let rule = this_rule(this)?;
        let child = match &rule.borrow().kind {
            RuleKind::Import { sheet, .. } => sheet.clone(),
            _ => None,
        };
        Ok(match child {
            Some(sheet) => BoaValue::from(wrap_sheet(state, &sheet, None, ctx)),
            None => BoaValue::null(),
        })
    });
    define_accessor(proto, "styleSheet", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get layerName", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Import { layer, .. } => match layer {
                None => BoaValue::null(),
                Some(None) => js_str(""),
                Some(Some(name)) => js_str(name),
            },
            _ => BoaValue::null(),
        })
    });
    define_accessor(proto, "layerName", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get supportsText", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Import { supports, .. } => match supports {
                Some(text) => js_str(text),
                None => BoaValue::null(),
            },
            _ => BoaValue::null(),
        })
    });
    define_accessor(proto, "supportsText", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    // CSSNamespaceRule: prefix / namespaceURI.
    let proto = &protos["CSSNamespaceRule"];
    let get = native_fn(ctx, "get prefix", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Namespace { prefix, .. } => {
                js_str(prefix.as_deref().unwrap_or(""))
            }
            _ => js_str(""),
        })
    });
    define_accessor(proto, "prefix", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get namespaceURI", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Namespace { url, .. } => js_str(url),
            _ => js_str(""),
        })
    });
    define_accessor(proto, "namespaceURI", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    // M265 CSSKeyframesRule: name / cssRules / appendRule /
    // deleteRule / findRule.
    let proto = &protos["CSSKeyframesRule"];
    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Keyframes { name, .. } => js_str(name),
            _ => js_str(""),
        })
    });
    let set = native_fn(ctx, "set name", 1, state, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let text = arg_string(args, 0, ctx)?;
        if let RuleKind::Keyframes { name, .. } = &mut rule.borrow_mut().kind {
            *name = text;
        }
        note_rule_change(&rule, ChangeKind::SelectorOrCondition);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "name", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get cssRules", 0, state, |this, _args, state, ctx| {
        let rule = this_rule(this)?;
        group_rules_list(state, &rule, ctx)
    });
    define_accessor(proto, "cssRules", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    set_method(proto, ctx, state, "appendRule", 1, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let text = arg_string(args, 0, ctx)?;
        let node = parse_keyframe_rule_node(&text).map_err(|e| cssom_err(ctx, e))?;
        // Same keyText replaces the existing frame (spec).
        let key_text = match &node.borrow().kind {
            RuleKind::Keyframe { key_text, .. } => key_text.clone(),
            _ => String::new(),
        };
        if let RuleKind::Keyframes { rules, .. } = &mut rule.borrow_mut().kind {
            rules.retain(|r| {
                !matches!(&r.borrow().kind, RuleKind::Keyframe { key_text: k, .. } if *k == key_text)
            });
            rules.push(node);
        }
        note_rule_change(&rule, ChangeKind::Insertion);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "deleteRule", 1, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let key = arg_string(args, 0, ctx)?;
        if let RuleKind::Keyframes { rules, .. } = &mut rule.borrow_mut().kind {
            rules.retain(|r| {
                !matches!(&r.borrow().kind, RuleKind::Keyframe { key_text: k, .. } if *k == key)
            });
        }
        note_rule_change(&rule, ChangeKind::Removal);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "findRule", 1, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let key = arg_string(args, 0, ctx)?;
        let found = match &rule.borrow().kind {
            RuleKind::Keyframes { rules, .. } => rules
                .iter()
                .find(|r| {
                    matches!(&r.borrow().kind, RuleKind::Keyframe { key_text: k, .. } if *k == key)
                })
                .cloned(),
            _ => None,
        };
        Ok(match found {
            Some(frame) => BoaValue::from(wrap_rule(state, &frame, ctx)),
            None => BoaValue::null(),
        })
    });
    // M265 CSSKeyframeRule: keyText.
    let proto = &protos["CSSKeyframeRule"];
    let get = native_fn(ctx, "get keyText", 0, state, |this, _args, _state, _ctx| {
        let rule = this_rule(this)?;
        let node = rule.borrow(); Ok(match &node.kind {
            RuleKind::Keyframe { key_text, .. } => js_str(key_text),
            _ => js_str(""),
        })
    });
    let set = native_fn(ctx, "set keyText", 1, state, |this, args, state, ctx| {
        let rule = this_rule(this)?;
        let text = arg_string(args, 0, ctx)?;
        // Invalid keyText: silent no-op (spec). Validate by
        // parsing a synthetic block.
        if parse_keyframe_rule_node(&format!("{text} {{}}")).is_ok() {
            if let RuleKind::Keyframe { key_text, offsets, .. } =
                &mut rule.borrow_mut().kind
            {
                *key_text = text.clone();
                *offsets = text
                    .split(',')
                    .filter_map(|p| {
                        let p = p.trim().to_ascii_lowercase();
                        match p.as_str() {
                            "from" => Some(0.0),
                            "to" => Some(1.0),
                            _ => p
                                .strip_suffix('%')
                                .and_then(|n| n.trim().parse::<f64>().ok())
                                .map(|n| n / 100.0),
                        }
                    })
                    .collect();
            }
            note_rule_change(&rule, ChangeKind::SelectorOrCondition);
            mark_mutated(state);
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "keyText", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    Ok(())
}

/// `styleSheets` + `adoptedStyleSheets` on Document and
/// ShadowRoot prototypes.
fn install_root_accessors(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    let get = native_fn(ctx, "get styleSheets", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        style_sheets_list(state, &root, ctx)
    });
    define_accessor(proto, "styleSheets", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(
        ctx,
        "get adoptedStyleSheets",
        0,
        state,
        |this, _args, state, ctx| {
            let root = this_node(this)?;
            adopted_list(state, &root, ctx)
        },
    );
    let set = native_fn(
        ctx,
        "set adoptedStyleSheets",
        1,
        state,
        |this, args, state, ctx| {
            let root = this_node(this)?;
            let value = args.first().cloned().unwrap_or_default();
            adopted_assign(state, &root, &value, ctx)?;
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(proto, "adoptedStyleSheets", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    Ok(())
}

/// LinkStyle `.sheet` + disabled/media/title reflection on
/// HTMLStyleElement / HTMLLinkElement prototypes.
fn install_link_style_members(
    proto: &JsObject,
    is_style: bool,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), BoaError> {
    let get = native_fn(ctx, "get sheet", 0, state, move |this, _args, state, ctx| {
        let node = this_node(this)?;
        if is_style {
            let ty = node
                .borrow()
                .get_attribute("type")
                .unwrap_or("")
                .to_string();
            if !ty.is_empty() && !ty.eq_ignore_ascii_case("text/css") {
                return Ok(BoaValue::null());
            }
            let sheet = veyra_style::style_element_sheet(&node);
            Ok(BoaValue::from(wrap_sheet(state, &sheet, Some(node), ctx)))
        } else {
            let rel = node
                .borrow()
                .get_attribute("rel")
                .unwrap_or("")
                .to_string();
            if !rel
                .split_whitespace()
                .any(|t| t.eq_ignore_ascii_case("stylesheet"))
            {
                return Ok(BoaValue::null());
            }
            let sheet = link_sheet_state(state, &node);
            Ok(BoaValue::from(wrap_sheet(state, &sheet, Some(node), ctx)))
        }
    });
    define_accessor(proto, "sheet", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;
    let get = native_fn(ctx, "get disabled", 0, state, move |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let sheet = if is_style {
            veyra_style::style_element_sheet(&node)
        } else {
            link_sheet_state(state, &node)
        };
        veyra_style::sync_owner_attrs(&node, &sheet);
        let disabled = sheet.borrow().disabled; Ok(js_bool(disabled))
    });
    let set = native_fn(ctx, "set disabled", 1, state, move |this, args, state, _ctx| {
        let node = this_node(this)?;
        let sheet = if is_style {
            veyra_style::style_element_sheet(&node)
        } else {
            link_sheet_state(state, &node)
        };
        let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        set_sheet_disabled(state, &sheet, &Some(node), value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "disabled", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;
    for attr in ["media", "title"] {
        let get = native_fn(ctx, "get", 0, state, move |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let value = node
                .borrow()
                .get_attribute(attr)
                .unwrap_or("")
                .to_string();
            Ok(js_str(&value))
        });
        let set = native_fn(ctx, "set", 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let value = arg_string(args, 0, ctx)?;
            node.borrow_mut().set_attribute(attr, &value);
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, attr, Some(get), Some(set), ctx)
            .map_err(|e| type_error(e.to_string()))?;
    }
    Ok(())
}

fn build_css_style_sheet_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = crate::bindings::make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "CSSStyleSheet constructor requires 'new'",
            ));
        }
        let (doc_root, doc_base) = realm_document(state);
        let mut media: Vec<String> = Vec::new();
        let mut disabled = false;
        let mut stylesheet_base_url: Option<String> = None;
        if let Some(init) = args.first().filter(|v| !v.is_undefined() && !v.is_null()) {
            let Some(init) = init.as_object() else {
                return Err(type_error(
                    "CSSStyleSheet: parameter 1 is not of type 'CSSStyleSheetInit'",
                ));
            };
            let base_url = init.get(js_string!("baseURL"), ctx)?;
            if !base_url.is_undefined() && !base_url.is_null() {
                let raw = base_url.to_string(ctx)?.to_std_string_lossy();
                // WPT constructable-baseURL: a relative baseURL
                // resolves against the constructor document's
                // base URL; an unresolvable one throws
                // NotAllowedError (ED is silent; WPT wins).
                stylesheet_base_url = Some(resolve_against(&doc_base, &raw).ok_or_else(|| {
                    throw_dom_exception(
                        ctx,
                        "NotAllowedError",
                        "CSSStyleSheet: baseURL cannot be resolved",
                    )
                })?);
            }
            let media_value = init.get(js_string!("media"), ctx)?;
            if !media_value.is_undefined() {
                media = parse_media_list(&media_text_of_value(&media_value, ctx)?);
            }
            let disabled_value = init.get(js_string!("disabled"), ctx)?;
            if !disabled_value.is_undefined() {
                disabled = disabled_value.to_boolean();
            }
        }
        let sheet = SheetState::new();
        {
            let mut s = sheet.borrow_mut();
            s.constructed = true;
            s.origin_clean = true;
            s.constructor_document = Rc::as_ptr(&doc_root) as usize;
            // ED: location is the base URL of the associated
            // Document; href returns it.
            s.href = Some(doc_base);
            s.stylesheet_base_url = stylesheet_base_url;
            s.media = media;
            s.disabled = disabled;
        }
        Ok(BoaValue::from(wrap_sheet(state, &sheet, None, ctx)))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("CSSStyleSheet")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// Install the CSSOM globals, prototypes, and the
/// Document/ShadowRoot/LinkStyle accessors. Called from
/// `install_globals` after the DOM prototypes exist.
pub(crate) fn install_cssom(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // Prototype chain (parent first).
    let chain: &[(&str, Option<&str>)] = &[
        ("StyleSheet", None),
        ("CSSStyleSheet", Some("StyleSheet")),
        ("CSSRule", None),
        ("CSSStyleRule", Some("CSSRule")),
        ("CSSGroupingRule", Some("CSSRule")),
        ("CSSConditionRule", Some("CSSGroupingRule")),
        ("CSSMediaRule", Some("CSSConditionRule")),
        ("CSSSupportsRule", Some("CSSConditionRule")),
        ("CSSContainerRule", Some("CSSConditionRule")),
        ("CSSLayerBlockRule", Some("CSSGroupingRule")),
        ("CSSLayerStatementRule", Some("CSSRule")),
        ("CSSImportRule", Some("CSSRule")),
        ("CSSFontFaceRule", Some("CSSRule")),
        ("CSSNamespaceRule", Some("CSSRule")),
        ("CSSKeyframesRule", Some("CSSRule")),
        ("CSSKeyframeRule", Some("CSSRule")),
        ("StyleSheetList", None),
        ("CSSRuleList", None),
        ("MediaList", None),
        ("CSSStyleSheetListAdopted", None),
    ];
    let mut protos: std::collections::HashMap<&'static str, JsObject> =
        std::collections::HashMap::new();
    for (name, parent) in chain {
        // M241: chain roots parent to Object.prototype, not
        // null — String(sheet) threw TypeError (no toString
        // in the chain; audit M240).
        let parent_obj = parent
            .map(|p| protos[p].clone())
            .or_else(|| Some(JsObject::with_object_proto(ctx.intrinsics())));
        let proto = JsObject::from_proto_and_data(parent_obj, ());
        set_to_string_tag(
            &proto,
            if *name == "CSSStyleSheetListAdopted" {
                "Array"
            } else {
                name
            },
            ctx,
        );
        store_in_refs(
            state,
            &format!("__cssom_proto_{name}"),
            BoaValue::from(proto.clone()),
            ctx,
        );
        protos.insert(name, proto);
    }
    // CSSStyleDeclaration shares the element.style prototype
    // object, so `el.style instanceof CSSStyleDeclaration`.
    let decl_proto = match get_from_refs(state, "__element_style_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(existing) => existing,
        None => {
            // M242: parent Object.prototype (was null — no
            // toString in the chain).
            let proto = JsObject::with_object_proto(ctx.intrinsics());
            set_to_string_tag(&proto, "CSSStyleDeclaration", ctx);
            store_in_refs(
                state,
                "__element_style_proto",
                BoaValue::from(proto.clone()),
                ctx,
            );
            proto
        }
    };
    store_in_refs(
        state,
        "__cssom_proto_CSSStyleDeclaration",
        BoaValue::from(decl_proto.clone()),
        ctx,
    );
    protos.insert("CSSStyleDeclaration", decl_proto.clone());
    // M242: CSSStyleProperties : CSSStyleDeclaration —
    // getComputedStyle's live readonly declaration chains
    // here, so `instanceof CSSStyleDeclaration` holds.
    let props_proto =
        JsObject::from_proto_and_data(Some(decl_proto), ());
    set_to_string_tag(&props_proto, "CSSStyleProperties", ctx);
    store_in_refs(
        state,
        "__css_style_properties_proto",
        BoaValue::from(props_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__cssom_proto_CSSStyleProperties",
        BoaValue::from(props_proto.clone()),
        ctx,
    );
    protos.insert("CSSStyleProperties", props_proto);

    install_style_sheet_members(&protos["StyleSheet"], ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
    install_css_style_sheet_members(&protos["CSSStyleSheet"], ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
    install_css_rule_members(&protos["CSSRule"], ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
    install_grouping_members(&protos["CSSGroupingRule"], ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
    install_condition_members(&protos["CSSConditionRule"], ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
    install_rule_subtype_members(&protos, ctx, state).map_err(|e| boa_error_to_js(&e, None))?;

    // Globals: abstract constructors, except CSSStyleSheet.
    let global = ctx.global_object();
    for name in [
        "StyleSheet",
        "CSSRule",
        "CSSStyleRule",
        "CSSGroupingRule",
        "CSSConditionRule",
        "CSSMediaRule",
        "CSSSupportsRule",
        "CSSContainerRule",
        "CSSLayerBlockRule",
        "CSSLayerStatementRule",
        "CSSImportRule",
        "CSSFontFaceRule",
        "CSSNamespaceRule",
        "CSSKeyframesRule",
        "CSSKeyframeRule",
        "StyleSheetList",
        "CSSRuleList",
        "MediaList",
        "CSSStyleDeclaration",
        "CSSStyleProperties",
    ] {
        let ctor = build_abstract_constructor(ctx, state, name, &protos[name])?;
        let _ = global.set(JsString::from(name), ctor, false, ctx);
    }
    let ctor = build_css_style_sheet_constructor(ctx, state, &protos["CSSStyleSheet"])?;
    let _ = global.set(js_string!("CSSStyleSheet"), ctor, false, ctx);
    // CSSRule type constants on constructor + prototype.
    if let Some(rule_ctor) = global
        .get(js_string!("CSSRule"), ctx)
        .ok()
        .and_then(|v| v.as_object())
    {
        for (name, value) in [
            ("STYLE_RULE", 1),
            ("CHARSET_RULE", 2),
            ("IMPORT_RULE", 3),
            ("MEDIA_RULE", 4),
            ("FONT_FACE_RULE", 5),
            ("PAGE_RULE", 6),
            ("KEYFRAMES_RULE", 7),
            ("KEYFRAME_RULE", 8),
            ("NAMESPACE_RULE", 10),
            ("COUNTER_STYLE_RULE", 11),
            ("SUPPORTS_RULE", 12),
            ("DOCUMENT_RULE", 13),
            ("FONT_FEATURE_VALUES_RULE", 14),
            ("VIEWPORT_RULE", 15),
            ("REGION_STYLE_RULE", 16),
        ] {
            let _ = rule_ctor.set(js_string!(name), BoaValue::from(value), false, ctx);
            let _ = protos["CSSRule"].set(js_string!(name), BoaValue::from(value), false, ctx);
        }
    }

    // Document + ShadowRoot accessors.
    for key in ["__document_proto", "__shadow_root_proto"] {
        if let Some(proto) = get_from_refs(state, key, ctx).and_then(|v| v.as_object()) {
            install_root_accessors(&proto, ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
        }
    }
    // LinkStyle members.
    if let Some(proto) =
        get_from_refs(state, "__HTMLStyleElement_proto", ctx).and_then(|v| v.as_object())
    {
        install_link_style_members(&proto, true, ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
    }
    if let Some(proto) =
        get_from_refs(state, "__HTMLLinkElement_proto", ctx).and_then(|v| v.as_object())
    {
        install_link_style_members(&proto, false, ctx, state).map_err(|e| boa_error_to_js(&e, None))?;
    }
    Ok(())
}

/// M246: `@font-face` families declared in a document's
/// sheets (own + adopted), tree order — the registered
/// faces `document.fonts` iterates. The engine does not
/// load @font-face sources (no webfont fetch), so these
/// faces are honestly `unloaded`; `check()` answers from
/// the system font stack, never from this list alone.
pub(crate) fn font_face_families(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut sheets: Vec<SheetRef> = root_sheet_states(state, root)
        .into_iter()
        .map(|(sheet, _)| sheet)
        .collect();
    sheets.extend(veyra_style::adopted_sheets_of(root));
    for sheet in sheets {
        for rule in &sheet.borrow().rules {
            if let RuleKind::FontFace { declarations } = &rule.borrow().kind {
                if let Some(decl) = declarations.get("font-family") {
                    let family = decl
                        .raw_value
                        .trim()
                        .trim_matches(['"', '\''])
                        .to_string();
                    if !family.is_empty() {
                        out.push(family);
                    }
                }
            }
        }
    }
    out
}
