//! Form submission (M66): checkedness / selection state, the
//! successful-controls collection, urlencoded encoding, the
//! `submit`-event chain, and the click / Enter default actions.
//!
//! The runtime owns the state (it owns `InputState` + the DOM);
//! it queues a `SubmitAction` and the engine drains it in
//! `Engine::after_js_for` (the M57 deferred-action pattern) —
//! never navigate inline from a binding: the engine is
//! mid-evaluation when JS runs.
//!
//! M195: `multipart/form-data` POST submits for real (the
//! M83 encoder + `SubmitAction.content_type`); `text/plain`
//! still submits as urlencoded (the navigation and the
//! fields still arrive, only the encoding differs — the
//! M55-divergence class, pinned). `target`, `method=dialog`,
//! constraint validation, the `formdata` event, `form.elements`
//! / `FormData`, disabled `<fieldset>`, the `form` attribute,
//! and `defaultChecked` are Tier 2.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, JsError as BoaError, JsString, JsValue as BoaValue};
use veyra_core::parse_url;
use veyra_dom::{descendants_inclusive, parent_node, text_content, NodeKind, NodeRef};

use crate::bindings::{
    ensure_input_state, input_type_of, set_input_state, this_node, type_error, wrap_event,
    wrap_node, EventState,
};
use crate::blob_bindings::BlobData;
use crate::events::{dispatch_event_at_node, dispatch_js_event, dispatch_js_event_untrusted};
use crate::form_data::{encode_multipart, FormDataEntry};
use crate::runtime::{HostState, NavigateAction, SubmitAction};

// ---------------------------------------------------------------------------
// Small DOM helpers (form-local; the `input_type_of` twin in
// `bindings.rs` is shared, not duplicated)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Small DOM helpers (form-local; the `input_type_of` twin in
// `bindings.rs` is shared, not duplicated)
// ---------------------------------------------------------------------------

pub(crate) fn tag_of(node: &NodeRef) -> Option<String> {
    node.borrow().tag_name_lower()
}

pub(crate) fn attr(node: &NodeRef, name: &str) -> Option<String> {
    node.borrow().get_attribute(name).map(|s| s.to_string())
}

pub(crate) fn has_attr(node: &NodeRef, name: &str) -> bool {
    node.borrow().get_attribute(name).is_some()
}

pub(crate) fn is_checkbox(node: &NodeRef) -> bool {
    tag_of(node).as_deref() == Some("input") && input_type_of(node) == "checkbox"
}

pub(crate) fn is_radio(node: &NodeRef) -> bool {
    tag_of(node).as_deref() == Some("input") && input_type_of(node) == "radio"
}

/// A submit control: `<input type=submit|image>`, or a
/// `<button>` with no `type` or `type=submit` (the missing-type
/// default is `submit`, per spec).
pub(crate) fn is_submit_control(node: &NodeRef) -> bool {
    match tag_of(node).as_deref() {
        Some("input") => matches!(input_type_of(node).as_str(), "submit" | "image"),
        Some("button") => match attr(node, "type").as_deref() {
            None | Some("submit") => true,
            _ => false,
        },
        _ => false,
    }
}

pub(crate) fn is_reset_control(node: &NodeRef) -> bool {
    match tag_of(node).as_deref() {
        Some("input") => input_type_of(node) == "reset",
        Some("button") => attr(node, "type").as_deref() == Some("reset"),
        _ => false,
    }
}

/// A single-line text input (M66 §3.3, the Enter rule): the
/// input types whose value is one line of text. `date` /
/// `time` / `range` / `color` are single-line widgets too, but
/// Chrome's implicit-submission rule counts only the text
/// family — the set here is the text family + `number`.
pub(crate) fn is_single_line_text_input(node: &NodeRef) -> bool {
    tag_of(node).as_deref() == Some("input")
        && matches!(
            input_type_of(node).as_str(),
            "text" | "search" | "url" | "tel" | "password" | "email" | "number"
        )
}

/// A listed element (WHATWG HTML §4.10, the form-associated
/// set): `button`, `fieldset`, `input`, `object`, `output`,
/// `select`, `textarea`. Only these can HAVE a form owner.
pub(crate) fn is_listed_element(node: &NodeRef) -> bool {
    matches!(
        tag_of(node).as_deref(),
        Some("button")
            | Some("fieldset")
            | Some("input")
            | Some("object")
            | Some("output")
            | Some("select")
            | Some("textarea")
    )
}

/// A submittable element (WHATWG HTML §4.10): the listed
/// subset that can contribute a submission pair — `input`,
/// `select`, `textarea`, `button`. `fieldset` / `object` /
/// `output` are listed but NEVER submittable.
pub(crate) fn is_submittable_element(node: &NodeRef) -> bool {
    matches!(
        tag_of(node).as_deref(),
        Some("input") | Some("select") | Some("textarea") | Some("button")
    )
}

/// The root of the tree `node` belongs to (the document, or
/// the topmost ancestor of a detached subtree). Local twin
/// of `bindings::tree_root` (same walk, form-local so this
/// module does not depend on the bindings internals).
pub(crate) fn tree_root(node: &NodeRef) -> NodeRef {
    let mut cur = node.clone();
    while let Some(p) = parent_node(&cur) {
        cur = p;
    }
    cur
}

/// The spec's form owner (M162, WHATWG HTML §4.10.18.3 —
/// the reset-form-owner algorithm; the single source of
/// truth, replacing the two ancestor-only versions this
/// unifies: the old `owner_form` here and `form_owner` in
/// `events.rs`, which now delegates here). Listed elements
/// only — a non-listed element (e.g. a `<div>` inside a
/// form) has NO form owner. Resolution order:
/// 1. `form` attribute (listed + connected only): the first
///    element in the tree, in tree order, whose `id` is the
///    attribute's value, IF that element is a `<form>`.
///    A non-form element with that id does NOT block the
///    ancestor fallback below (spec: the step only applies
///    when the first such element IS a form).
/// 2. The nearest ancestor `<form>`.
/// 3. `None`.
/// "Connected" is the tree root being a `Document` node: a
/// detached element's `form` attribute is ignored (its
/// subtree root is not the document), while the ancestor
/// step still applies inside a detached subtree.
pub(crate) fn owner_form(node: &NodeRef) -> Option<NodeRef> {
    if !is_listed_element(node) {
        return None;
    }
    if let Some(form_id) = attr(node, "form") {
        let root = tree_root(node);
        if matches!(root.borrow().kind, NodeKind::Document) {
            let candidate = descendants_inclusive(&root)
                .into_iter()
                .find(|n| attr(n, "id").as_deref() == Some(form_id.as_str()));
            if let Some(candidate) = candidate {
                if tag_of(&candidate).as_deref() == Some("form") {
                    return Some(candidate);
                }
            }
        }
    }
    let mut cur = parent_node(node);
    while let Some(p) = cur {
        if tag_of(&p).as_deref() == Some("form") {
            return Some(p);
        }
        cur = parent_node(&p);
    }
    None
}

/// The form's controls in document order (M162: the
/// descendants walk is GONE — membership is "form owner is
/// this form", so a control outside the `<form>` element
/// associated via `form="id"` is included, and a control
/// inside a NESTED form is excluded). The successful-
/// controls walk, the default-button search, and reset all
/// share this one list.
pub(crate) fn form_controls(form: &NodeRef) -> Vec<NodeRef> {
    let root = tree_root(form);
    descendants_inclusive(&root)
        .into_iter()
        .filter(|n| {
            is_submittable_element(n)
                && owner_form(n).as_ref().map(|o| Rc::ptr_eq(o, form)).unwrap_or(false)
        })
        .collect()
}

/// The nearest ancestor `<form>` of ANY node, listed or
/// not. The named getter's `img` step needs this: an `img`
/// is not a listed element, so it has no form owner, but an
/// `img` descendant of a form still counts for the named
/// getter (nearest ancestor is the form — an `img` inside
/// a NESTED form belongs to the inner one).
pub(crate) fn ancestor_form(node: &NodeRef) -> Option<NodeRef> {
    let mut cur = parent_node(node);
    while let Some(p) = cur {
        if tag_of(&p).as_deref() == Some("form") {
            return Some(p);
        }
        cur = parent_node(&p);
    }
    None
}

/// The form's listed elements in document order (M162,
/// WHATWG HTML §4.10.3 `form.elements`): listed elements
/// whose form owner is this form, EXCEPT `input`
/// `type=image` (the historical exclusion). `fieldset` /
/// `object` / `output` are IN here but NOT in
/// `form_controls` (listed, not submittable) — the two
/// lists must never be confused.
pub(crate) fn listed_elements(form: &NodeRef) -> Vec<NodeRef> {
    let root = tree_root(form);
    descendants_inclusive(&root)
        .into_iter()
        .filter(|n| {
            is_listed_element(n)
                && !(tag_of(n).as_deref() == Some("input") && input_type_of(n) == "image")
                && owner_form(n).as_ref().map(|o| Rc::ptr_eq(o, form)).unwrap_or(false)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The form named getter + past names map (M162, WHATWG HTML
// §4.10.3 — the `HTMLFormElement` named getter, §2.4 of the
// research note). Pure-Rust resolution; the JS wrappers
// (`RadioNodeList` construction, `wrap_node`) live in the
// bindings / collection modules.
// ---------------------------------------------------------------------------

/// What the form's named getter resolved `name` to: one
/// element, or several (the caller wraps those in a
/// `RadioNodeList` — the source tells it which live filter
/// to build: the listed-elements view, or the `img` view).
#[derive(Debug, Clone)]
pub(crate) enum FormNamedResolution {
    Single(NodeRef),
    Multiple(Vec<NodeRef>, FormNamedSource),
}

/// Which candidate step produced a multi-match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormNamedSource {
    Listed,
    Images,
}

/// Does `node` match `name` for the named getter: its `id`
/// or its `name` attribute equals `name`. The empty name
/// never matches (it is not a supported property name).
pub(crate) fn matches_form_name(node: &NodeRef, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    attr(node, "id").as_deref() == Some(name) || attr(node, "name").as_deref() == Some(name)
}

/// Record a single-element resolution in the past names map
/// (`SharedDocState.past_form_names`, key `(form pointer,
/// name)`), overwriting any older entry for that name.
pub(crate) fn record_past_form_name(
    state: &Rc<RefCell<HostState>>,
    form: &NodeRef,
    name: &str,
    node: &NodeRef,
) {
    let key = (Rc::as_ptr(form) as usize, name.to_string());
    state
        .borrow_mut()
        .shared
        .borrow_mut()
        .past_form_names
        .insert(key, node.clone());
}

/// Look a name up in the past names map, validating LAZILY:
/// the entry survives only while the node is still in the
/// form's tree AND still owned by the form (a rename keeps
/// it, a move to another form or a removal from the tree
/// drops it — no mutation hook is needed). An invalid entry
/// is removed and `None` is returned.
pub(crate) fn lookup_past_form_name(
    state: &Rc<RefCell<HostState>>,
    form: &NodeRef,
    name: &str,
) -> Option<NodeRef> {
    let key = (Rc::as_ptr(form) as usize, name.to_string());
    let node = state
        .borrow()
        .shared
        .borrow()
        .past_form_names
        .get(&key)
        .cloned()?;
    let same_tree = Rc::ptr_eq(&tree_root(&node), &tree_root(form));
    let same_owner = owner_form(&node)
        .as_ref()
        .map(|o| Rc::ptr_eq(o, form))
        .unwrap_or(false);
    if same_tree && same_owner {
        Some(node)
    } else {
        state
            .borrow_mut()
            .shared
            .borrow_mut()
            .past_form_names
            .remove(&key);
        None
    }
}

/// The `HTMLFormElement` named getter (WHATWG HTML §4.10.3,
/// research note §2.4), candidate order:
/// 1. listed elements owned by the form whose `id`/`name`
///    is `name` (image inputs already excluded by
///    `listed_elements`);
/// 2. `img` elements DESCENDANT of the form (nearest
///    ancestor form is this form) whose `id`/`name` is
///    `name` — `img` is not listed, so it has no form
///    owner; descent is the association here;
/// 3. the past names map entry for `name`.
/// More than one candidate in step 1 or 2 → `Multiple`
/// (the caller wraps a `RadioNodeList`); exactly one →
/// `Single` (and the name is recorded in the past names
/// map, overwriting any older entry). Nothing → `None`
/// (the caller returns `undefined`).
pub(crate) fn resolve_form_named(
    form: &NodeRef,
    name: &str,
    state: &Rc<RefCell<HostState>>,
) -> Option<FormNamedResolution> {
    if name.is_empty() {
        return None;
    }
    let listed: Vec<NodeRef> = listed_elements(form)
        .into_iter()
        .filter(|n| matches_form_name(n, name))
        .collect();
    if !listed.is_empty() {
        return Some(match listed.len() {
            1 => {
                record_past_form_name(state, form, name, &listed[0]);
                FormNamedResolution::Single(listed[0].clone())
            }
            _ => FormNamedResolution::Multiple(listed, FormNamedSource::Listed),
        });
    }
    let root = tree_root(form);
    let imgs: Vec<NodeRef> = descendants_inclusive(&root)
        .into_iter()
        .filter(|n| {
            tag_of(n).as_deref() == Some("img")
                && matches_form_name(n, name)
                && ancestor_form(n).as_ref().map(|o| Rc::ptr_eq(o, form)).unwrap_or(false)
        })
        .collect();
    if !imgs.is_empty() {
        return Some(match imgs.len() {
            1 => {
                record_past_form_name(state, form, name, &imgs[0]);
                FormNamedResolution::Single(imgs[0].clone())
            }
            _ => FormNamedResolution::Multiple(imgs, FormNamedSource::Images),
        });
    }
    lookup_past_form_name(state, form, name).map(FormNamedResolution::Single)
}

/// `RadioNodeList.value` getter (WHATWG
/// `common-dom-interfaces` §2.5.2.2): the first checked
/// radio in `nodes` (tree order) → its `value` attribute,
/// or `"on"` when it has none; `""` when nothing is
/// checked. Non-radio nodes never contribute. Pure (the
/// collection proxy's `.value` accessor calls this).
pub(crate) fn radio_list_value(nodes: &[NodeRef], state: &Rc<RefCell<HostState>>) -> String {
    for node in nodes {
        if is_radio(node) && is_checked(node, state) {
            return checkable_value(node, state);
        }
    }
    String::new()
}

/// `RadioNodeList.value` setter (same section): check the
/// first radio in `nodes` whose value (attribute, or `"on"`)
/// equals `value`, exclusively within its group; no match
/// checks nothing. Pure (the accessor calls this).
pub(crate) fn set_radio_list_value(
    nodes: &[NodeRef],
    value: &str,
    state: &Rc<RefCell<HostState>>,
) {
    for node in nodes {
        if is_radio(node) && checkable_value(node, state) == value {
            check_radio_exclusive(node, state);
            return;
        }
    }
}

/// The form's default button: the first submit control in
/// tree order that is not disabled (Chrome's implicit-
/// submission submitter).
pub(crate) fn default_button(form: &NodeRef) -> Option<NodeRef> {
    form_controls(form)
        .into_iter()
        .find(|c| is_submit_control(c) && !has_attr(c, "disabled"))
}

// ---------------------------------------------------------------------------
// Checkedness (beside `InputState`, same keying + lifetime)
// ---------------------------------------------------------------------------

/// `input.checked` for checkbox/radio only (spec: the
/// checkedness state exists only for those two types; other
/// types read `false` and ignore writes).
pub(crate) fn is_checked(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> bool {
    if !is_checkbox(node) && !is_radio(node) {
        return false;
    }
    ensure_input_state(node, state).checked
}

pub(crate) fn set_checked(node: &NodeRef, state: &Rc<RefCell<HostState>>, checked: bool) {
    if !is_checkbox(node) && !is_radio(node) {
        return;
    }
    let mut s = ensure_input_state(node, state);
    s.checked = checked;
    set_input_state(node, state, s);
}

/// Check `node` (a radio) and uncheck every other radio in
/// its group — same `name`, same form owner (both formless
/// counts as the same group), same document (M162: the
/// click-default-action loop, extracted so the
/// `RadioNodeList.value` setter shares it instead of
/// duplicating the group rule). No events are fired here;
/// the caller dispatches them.
pub(crate) fn check_radio_exclusive(node: &NodeRef, state: &Rc<RefCell<HostState>>) {
    if !is_radio(node) {
        return;
    }
    set_checked(node, state, true);
    let name = attr(node, "name");
    let owner = owner_form(node);
    let root = state.borrow().shared.borrow().document_root.clone();
    for candidate in descendants_inclusive(&root) {
        if Rc::ptr_eq(&candidate, node) || !is_radio(&candidate) {
            continue;
        }
        if attr(&candidate, "name") != name {
            continue;
        }
        let candidate_owner = owner_form(&candidate);
        let same_owner = match (&owner, &candidate_owner) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same_owner {
            set_checked(&candidate, state, false);
        }
    }
}

// ---------------------------------------------------------------------------
// Selection state (per-`<select>` selected-option indices)
// ---------------------------------------------------------------------------

/// The `<option>` descendants of a `<select>`, in tree order
/// (including options inside an `<optgroup>` — the group itself
/// contributes nothing).
pub(crate) fn options_of(select: &NodeRef) -> Vec<NodeRef> {
    descendants_inclusive(select)
        .into_iter()
        .filter(|n| tag_of(n).as_deref() == Some("option"))
        .collect()
}

/// The owner `<select>` of an `<option>`: the direct parent,
/// or the grandparent through an `<optgroup>`.
pub(crate) fn owner_select(option: &NodeRef) -> Option<NodeRef> {
    let parent = option.borrow().parent.as_ref().and_then(|w| w.upgrade())?;
    if tag_of(&parent).as_deref() == Some("select") {
        return Some(parent);
    }
    let grandparent = parent.borrow().parent.as_ref().and_then(|w| w.upgrade())?;
    if tag_of(&grandparent).as_deref() == Some("select") {
        return Some(grandparent);
    }
    None
}

/// The default selection (M66 §3.1): options with the
/// `selected` attribute; if none and the select is
/// single-select, the first non-disabled option (spec
/// default). `multiple` selects keep the attribute set
/// (possibly empty).
pub(crate) fn default_select_indices(select: &NodeRef) -> Vec<usize> {
    let options = options_of(select);
    let mut selected: Vec<usize> = options
        .iter()
        .enumerate()
        .filter(|(_, o)| has_attr(o, "selected"))
        .map(|(i, _)| i)
        .collect();
    if selected.is_empty() && !has_attr(select, "multiple") {
        if let Some((i, _)) = options
            .iter()
            .enumerate()
            .find(|(_, o)| !has_attr(o, "disabled"))
        {
            selected.push(i);
        }
    }
    selected
}

pub(crate) fn ensure_select_state(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> Vec<usize> {
    let key = Rc::as_ptr(node) as usize;
    if let Some(v) = state.borrow().shared.borrow().select_state.get(&key) {
        return v.clone();
    }
    let v = default_select_indices(node);
    state.borrow_mut().shared.borrow_mut().select_state.insert(key, v.clone());
    v
}

pub(crate) fn set_select_state(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    selected: Vec<usize>,
) {
    let key = Rc::as_ptr(node) as usize;
    state.borrow_mut().shared.borrow_mut().select_state.insert(key, selected);
    // M252: refresh the validity overlay + restyle.
    crate::validation::refresh_select_overlay(node, state);
    crate::bindings::bump_style_generation(state);
}

/// An option's text: its text content with whitespace
/// collapsed (the spec's rendered-text approximation — no
/// layout exists to render with).
pub(crate) fn option_text(option: &NodeRef) -> String {
    text_content(option)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// An option's value: the `value` attribute, else its text.
pub(crate) fn option_value(option: &NodeRef) -> String {
    attr(option, "value").unwrap_or_else(|| option_text(option))
}

/// An option's label: the `label` attribute, else its text.
pub(crate) fn option_label(option: &NodeRef) -> String {
    attr(option, "label").unwrap_or_else(|| option_text(option))
}

/// `select.value`: the value of the first selected option, or
/// `""` when nothing is selected.
pub(crate) fn select_value(select: &NodeRef, state: &Rc<RefCell<HostState>>) -> String {
    let options = options_of(select);
    ensure_select_state(select, state)
        .into_iter()
        .filter_map(|i| options.get(i).map(option_value))
        .next()
        .unwrap_or_default()
}

/// `select.value = v` (silent — Chrome fires no events for a
/// programmatic set; the driver dispatches them itself): the
/// first option with that value is selected and all others
/// deselected; no match selects nothing.
pub(crate) fn set_select_value(select: &NodeRef, state: &Rc<RefCell<HostState>>, value: &str) {
    let options = options_of(select);
    let found = options.iter().position(|o| option_value(o) == value);
    set_select_state(select, state, found.into_iter().collect());
}

// ---------------------------------------------------------------------------
// urlencoded encoding (M66 §3.2)
// ---------------------------------------------------------------------------

/// `application/x-www-form-urlencoded` percent-encoding:
/// alphanumerics + `*` `-` `.` `_` pass through, space becomes
/// `+`, every other byte of the UTF-8 encoding becomes `%XX`
/// (uppercase hex).
pub fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn encode_form_data(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(n, v)| format!("{}={}", urlencode(n), urlencode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

// ---------------------------------------------------------------------------
// The submission algorithm (M66 §3.2)
// ---------------------------------------------------------------------------

/// The value a checkbox/radio submits: its `value` (the `value`
/// attribute), or `"on"` when the attribute is absent (spec
/// default — `ensure_input_state` alone cannot tell
/// absent-from-empty). `pub(crate)` (M162): the
/// `RadioNodeList.value` getter needs the same rule.
pub(crate) fn checkable_value(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> String {
    if has_attr(node, "value") {
        ensure_input_state(node, state).value
    } else {
        "on".to_string()
    }
}

/// The value a submit `<input>` contributes: its `value`, or
/// `"Submit"` when the attribute is absent (spec default; the
/// `value` IDL itself still returns `""` there — a pre-existing
/// M38 inconsistency, recorded in the eval, not fixed here).
fn submit_input_value(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> String {
    if has_attr(node, "value") {
        ensure_input_state(node, state).value
    } else {
        "Submit".to_string()
    }
}

/// The entry list a submission / `FormData(form)` carries
/// (M66 §3.2, entries since M195): named, not disabled, in
/// document order. Checkbox/radio only when checked; a
/// select contributes one entry per selected option;
/// `type=file` contributes one File entry per selected file
/// — or, with no selection, ONE empty File entry (name `""`,
/// type `application/octet-stream`, spec); `type=button` /
/// `type=reset` and non-submitter submit buttons contribute
/// nothing. A lone `disabled` attribute on a control IS
/// honoured; disabled `<fieldset>` is Tier 2.
pub(crate) fn collect_form_entries(
    form: &NodeRef,
    submitter: Option<&NodeRef>,
    state: &Rc<RefCell<HostState>>,
) -> Vec<(String, FormDataEntry)> {
    let mut out: Vec<(String, FormDataEntry)> = Vec::new();
    let text = |out: &mut Vec<(String, FormDataEntry)>, name: String, value: String| {
        out.push((name, FormDataEntry::Text(value)));
    };
    for control in form_controls(form) {
        let Some(name) = attr(&control, "name") else {
            continue;
        };
        if name.is_empty() || has_attr(&control, "disabled") {
            continue;
        }
        match tag_of(&control).as_deref() {
            Some("input") => {
                let ty = input_type_of(&control);
                match ty.as_str() {
                    "checkbox" | "radio" => {
                        if is_checked(&control, state) {
                            text(&mut out, name, checkable_value(&control, state));
                        }
                    }
                    "file" => {
                        let files = ensure_input_state(&control, state).files;
                        if files.is_empty() {
                            out.push((
                                name,
                                FormDataEntry::Blob(
                                    Rc::new(BlobData {
                                        bytes: Rc::new(Vec::new()),
                                        type_: "application/octet-stream".to_string(),
                                        file: Some((String::new(), 0.0)),
                                        path: None,
                                    }),
                                    Some(String::new()),
                                ),
                            ));
                        } else {
                            for file in files {
                                out.push((
                                    name.clone(),
                                    FormDataEntry::Blob(
                                        Rc::new(BlobData {
                                            bytes: Rc::new(file.bytes.as_ref().clone()),
                                            type_: file.type_.clone(),
                                            file: Some((file.name.clone(), file.last_modified)),
                                            path: file.path.clone(),
                                        }),
                                        Some(file.name.clone()),
                                    ),
                                ));
                            }
                        }
                    }
                    "submit" | "image" | "button" | "reset" => {
                        if let Some(s) = submitter {
                            if Rc::ptr_eq(s, &control) {
                                let value = if ty == "submit" {
                                    submit_input_value(&control, state)
                                } else {
                                    ensure_input_state(&control, state).value
                                };
                                text(&mut out, name, value);
                            }
                        }
                    }
                    _ => text(&mut out, name, ensure_input_state(&control, state).value),
                }
            }
            Some("select") => {
                let options = options_of(&control);
                for i in ensure_select_state(&control, state) {
                    if let Some(o) = options.get(i) {
                        text(&mut out, name.clone(), option_value(o));
                    }
                }
            }
            Some("textarea") => {
                text(&mut out, name, ensure_input_state(&control, state).value)
            }
            Some("button") => {
                if let Some(s) = submitter {
                    if Rc::ptr_eq(s, &control) {
                        text(&mut out, name, attr(&control, "value").unwrap_or_default());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The (name, value) pairs for urlencoded submission / GET
/// query: the entry list with File entries reduced to their
/// filename (spec urlencoded serializer).
pub(crate) fn collect_form_data(
    form: &NodeRef,
    submitter: Option<&NodeRef>,
    state: &Rc<RefCell<HostState>>,
) -> Vec<(String, String)> {
    collect_form_entries(form, submitter, state)
        .into_iter()
        .map(|(name, entry)| {
            let value = match entry {
                FormDataEntry::Text(v) => v,
                FormDataEntry::Blob(_, filename) => filename.unwrap_or_default(),
            };
            (name, value)
        })
        .collect()
}

/// The submission method: the submitter's `formmethod` wins
/// over the form's `method`; only `post` (case-insensitive)
/// is POST — anything else, including `put` and `dialog`,
/// submits as GET (spec).
fn submission_method(form: &NodeRef, submitter: Option<&NodeRef>) -> &'static str {
    let raw = submitter
        .and_then(|s| attr(s, "formmethod"))
        .or_else(|| attr(form, "method"))
        .unwrap_or_default();
    if raw.eq_ignore_ascii_case("post") {
        "post"
    } else {
        "get"
    }
}

/// The form's `enctype`, normalised: a valid value passes
/// through, anything else (or absent) is
/// `application/x-www-form-urlencoded`. M195: the submission
/// honours multipart (see `build_submission`); this is also
/// the reflected value.
pub(crate) fn form_enctype(form: &NodeRef) -> String {
    match attr(form, "enctype").map(|e| e.to_ascii_lowercase()) {
        Some(e)
            if e == "multipart/form-data"
                || e == "text/plain"
                || e == "application/x-www-form-urlencoded" =>
        {
            e
        }
        _ => "application/x-www-form-urlencoded".to_string(),
    }
}

/// The form's `method`, normalised: lowercased, invalid →
/// `"get"` (spec).
pub(crate) fn form_method(form: &NodeRef) -> String {
    match attr(form, "method").map(|m| m.to_ascii_lowercase()) {
        Some(m) if m == "post" || m == "get" || m == "dialog" => m,
        _ => "get".to_string(),
    }
}

/// The form's submission URL: the `action` attribute resolved
/// against the document URL (no `<base>` support — standing
/// limitation); absent action = the document URL. `None` when
/// there is no document URL to resolve against (honest error,
/// never a guessed URL).
pub(crate) fn form_action_url(
    form: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> Option<String> {
    let doc_url = state.borrow().shared.borrow().document_url.clone();
    let action = attr(form, "action").unwrap_or_default();
    if action.is_empty() {
        return doc_url;
    }
    let base = doc_url.as_deref().and_then(|d| parse_url(d).ok());
    match base {
        Some(b) => b.resolve(&action).ok().map(|u| u.to_display()),
        None => parse_url(&action).ok().map(|u| u.to_display()),
    }
}

/// Build the submission for `form` with `submitter` (M66
/// §3.2). GET: the pairs replace the URL's query (the fragment
/// is dropped by `VeyraUrl` — M8 standing limitation, see eval
/// §5). POST: urlencoded by default; `enctype=
/// multipart/form-data` (or the submitter's `formenctype`)
/// encodes the entry list as multipart with its boundary in
/// `content_type` (M195). `text/plain` still submits
/// urlencoded (pinned deviation). `None` when the action URL
/// cannot be resolved.
pub(crate) fn build_submission(
    form: &NodeRef,
    submitter: Option<&NodeRef>,
    state: &Rc<RefCell<HostState>>,
) -> Option<SubmitAction> {
    let mut url = form_action_url(form, state)?;
    let method = submission_method(form, submitter);
    // M202: target (submitter formtarget wins) +
    // referrerpolicy for the drain / sandbox gates.
    let target = submitter
        .and_then(|s| attr(s, "formtarget"))
        .or_else(|| attr(form, "target"));
    let noopener = attr(form, "rel").is_some_and(|rel| {
        rel.split_ascii_whitespace().any(|t| {
            t.eq_ignore_ascii_case("noopener") || t.eq_ignore_ascii_case("noreferrer")
        })
    });
    let referrer_policy = attr(form, "referrerpolicy")
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| veyra_core::policy::is_referrer_policy(v));
    if method == "post" {
        let enctype = submitter
            .and_then(|s| attr(s, "formenctype"))
            .map(|e| e.to_ascii_lowercase())
            .filter(|e| {
                e == "multipart/form-data"
                    || e == "text/plain"
                    || e == "application/x-www-form-urlencoded"
            })
            .unwrap_or_else(|| form_enctype(form));
        if enctype == "multipart/form-data" {
            let entries = collect_form_entries(form, submitter, state);
            let (body, boundary) = encode_multipart(&entries);
            return Some(SubmitAction {
                url,
                method: "POST".to_string(),
                body: Some(body),
                content_type: Some(format!("multipart/form-data; boundary={boundary}")),
                target,
                referrer_policy,
                noopener,
            });
        }
        let pairs = collect_form_data(form, submitter, state);
        let encoded = encode_form_data(&pairs);
        return Some(SubmitAction {
            url,
            method: "POST".to_string(),
            body: Some(encoded.into_bytes()),
            content_type: None,
            target,
            referrer_policy,
            noopener,
        });
    }
    let pairs = collect_form_data(form, submitter, state);
    let encoded = encode_form_data(&pairs);
    {
        let base = url.split('?').next().unwrap_or(&url).to_string();
        if !encoded.is_empty() {
            url = format!("{base}?{encoded}");
        } else {
            url = base;
        }
        Some(SubmitAction {
            url,
            method: "GET".to_string(),
            body: None,
            content_type: None,
            target,
            referrer_policy,
            noopener,
        })
    }
}

/// M203 (A200-H7): push onto a deferred-navigation queue
/// with coalescing + cap. A consecutive duplicate drops;
/// once the queue holds `MAX_PENDING_NAVIGATIONS`, the last
/// slot is replaced so the final destination is the last
/// one assigned. 10k queued navigations in one task can no
/// longer become 10k engine navigations.
fn push_capped<T>(queue: &mut Vec<T>, action: T, same: impl Fn(&T, &T) -> bool) {
    if let Some(last) = queue.last() {
        if same(last, &action) {
            return;
        }
    }
    if queue.len() < crate::runtime::MAX_PENDING_NAVIGATIONS {
        queue.push(action);
    } else if let Some(last) = queue.last_mut() {
        *last = action;
    }
}

fn queue_submit(state: &Rc<RefCell<HostState>>, mut action: SubmitAction) {
    let (sandbox, policy, doc_url) = {
        let shared = state.borrow().shared.clone();
        let shared = shared.borrow();
        (
            shared.sandbox,
            shared.policy.clone(),
            shared.document_url.clone().unwrap_or_default(),
        )
    };
    // M201 H2: sandboxed without allow-forms cannot submit.
    if sandbox.is_some_and(|flags| !flags.allow_forms) {
        return;
    }
    // M202: CSP form-action (no default-src fallback).
    if !policy.allows_url("form-action", &doc_url, &action.url) {
        state
            .borrow()
            .shared
            .borrow_mut()
            .csp_reports
            .push(("form-action".to_string(), action.url.clone()));
        return;
    }
    // M202: upgrade-insecure-requests upgrades the form
    // submission; block-all-mixed-content blocks an
    // https -> http submission outright (incl. GET).
    if policy.upgrade_insecure_requests() {
        if let Some(upgraded) = veyra_core::upgraded_url(&action.url) {
            action.url = upgraded;
        }
    } else if policy.block_all_mixed_content()
        && doc_url.starts_with("https://")
        && action.url.starts_with("http://")
    {
        return;
    }
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    let mut queue = shared.submit_actions.borrow_mut();
    push_capped(&mut queue, action, |a, b| {
        a.url == b.url && a.method == b.method && a.body == b.body && a.target == b.target
    });
}

// ---------------------------------------------------------------------------
// Triggers (M66 §3.3)
// ---------------------------------------------------------------------------

/// `form.submit()` (M66 §3.3): NO `submit` event (spec) — the
/// submission queues directly.
/// M222: form method=dialog closes the ancestor dialog with the
/// submitter's value as returnValue; no navigation. Returns
/// true when the dialog path handled the submission.
fn dialog_submit(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    form: &NodeRef,
    submitter: Option<&NodeRef>,
) -> bool {
    let method = submitter
        .and_then(|s| attr(s, "formmethod"))
        .or_else(|| attr(form, "method"))
        .unwrap_or_default();
    if !method.eq_ignore_ascii_case("dialog") {
        return false;
    }
    let mut cur = parent_node(form);
    while let Some(n) = cur {
        if tag_of(&n).as_deref() == Some("dialog") {
            let value = submitter.map(|s| attr(s, "value").unwrap_or_default());
            crate::dialog_bindings::close_dialog(ctx, state, &n, value);
            return true;
        }
        cur = parent_node(&n);
    }
    true
}

pub(crate) fn submit_form(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    form: &NodeRef,
) -> Result<(), BoaError> {
    if dialog_submit(ctx, state, form, None) {
        return Ok(());
    }
    let Some(action) = build_submission(form, None, state) else {
        return Err(type_error("form has no document URL to submit to"));
    };
    queue_submit(state, action);
    Ok(())
}

/// `form.requestSubmit(submitter?)` (M66 §3.3): the submitter
/// must be a submit button owned by this form (else a
/// `TypeError`); the cancelable `submit` event fires at the
/// form, carrying the `submitter` property (`null` when there
/// is no submitter); prevented → no navigation; otherwise the
/// submission queues.
pub(crate) fn request_submit(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    form: &NodeRef,
    submitter: Option<NodeRef>,
) -> Result<(), BoaError> {
    if let Some(ref s) = submitter {
        let owned = owner_form(s).as_ref().map_or(false, |f| Rc::ptr_eq(f, form));
        if !is_submit_control(s) || !owned {
            return Err(type_error(
                "requestSubmit() requires a submit button owned by the form",
            ));
        }
    }
    // M237: interactive constraint validation, before the
    // `submit` event. Skipped when the form has `novalidate`,
    // the submitter has `formnovalidate`, or the method is
    // `dialog` (Chrome closes the dialog unvalidated).
    // `form.submit()` never reaches here — it bypasses both
    // validation and the event, per spec.
    let dialog_method = submitter
        .as_ref()
        .and_then(|s| attr(s, "formmethod"))
        .or_else(|| attr(form, "method"))
        .is_some_and(|m| m.eq_ignore_ascii_case("dialog"));
    let skip_validation = dialog_method
        || has_attr(form, "novalidate")
        || submitter
            .as_ref()
            .is_some_and(|s| has_attr(s, "formnovalidate"));
    if !skip_validation
        && !crate::validation::interactively_validate_form(ctx, form, state)
    {
        return Ok(());
    }
    let Some(action) = build_submission(form, submitter.as_ref(), state) else {
        return Err(type_error("form has no document URL to submit to"));
    };
    // The `submit` event, with the `submitter` own-property
    // (Tier 1 — `dispatch_event_at_node` takes a pre-built
    // event object, so the property is cheap).
    let event_state = Rc::new(RefCell::new(EventState::new(
        "submit".to_string(),
        true,
        true,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let event_obj = wrap_event(event_state.clone(), ctx, state);
    let submitter_value = match &submitter {
        Some(s) => BoaValue::from(wrap_node(s, ctx, state)),
        None => BoaValue::null(),
    };
    let _ = event_obj.set(
        JsString::from("submitter"),
        submitter_value,
        false,
        ctx,
    );
    let not_prevented = dispatch_event_at_node(ctx, state, form, &event_state, &event_obj);
    if not_prevented && !dialog_submit(ctx, state, form, submitter.as_ref()) {
        queue_submit(state, action);
    }
    Ok(())
}

/// The Enter implicit-submission rule (M66 §3.3, the M38
/// "(plan §8)" follow-up): Enter in a single-line input
/// submits when the owner form HAS a submit button (that
/// button is the submitter), else when the form has exactly
/// ONE single-line text input (no submitter).
pub(crate) fn implicit_submit(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    input: &NodeRef,
) {
    let Some(form) = owner_form(input) else {
        return;
    };
    if let Some(button) = default_button(&form) {
        let _ = request_submit(ctx, state, &form, Some(button));
        return;
    }
    let text_inputs = form_controls(&form)
        .into_iter()
        .filter(|c| is_single_line_text_input(c))
        .count();
    if text_inputs == 1 {
        let _ = request_submit(ctx, state, &form, None);
    }
}

// ---------------------------------------------------------------------------
// Reset (M66 §3.1)
// ---------------------------------------------------------------------------

/// Restore every control of `form` from its defaults: value ←
/// `value` attribute, checked ← `checked` attribute, select ←
/// default selection.
pub(crate) fn reset_form(state: &Rc<RefCell<HostState>>, form: &NodeRef) {
    for control in form_controls(form) {
        reset_control(state, &control);
    }
}

fn reset_control(state: &Rc<RefCell<HostState>>, control: &NodeRef) {
    match tag_of(control).as_deref() {
        Some("input") | Some("textarea") => {
            let mut s = ensure_input_state(control, state);
            s.value = s.default_value.clone();
            let len = s.value.chars().count();
            s.selection_start = len;
            s.selection_end = len;
            s.anchor = len;
            s.checked = has_attr(control, "checked");
            set_input_state(control, state, s);
        }
        Some("select") => {
            // Drop the cached selection: `ensure_select_state`
            // recomputes the defaults from the attributes.
            let key = Rc::as_ptr(control) as usize;
            state.borrow_mut().shared.borrow_mut().select_state.remove(&key);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// The click default action (M66 §3.1 / §3.3)
// ---------------------------------------------------------------------------

pub(crate) fn is_file_input(node: &NodeRef) -> bool {
    tag_of(node).as_deref() == Some("input") && input_type_of(node) == "file"
}

/// M214: queue a file-chooser request (capped; consecutive
/// duplicates of the same input coalesce — a double click is
/// one chooser).
pub(crate) fn queue_file_chooser(state: &Rc<RefCell<HostState>>, node: NodeRef) {
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    let mut queue = shared.file_chooser_requests.borrow_mut();
    if queue.iter().any(|n| Rc::ptr_eq(n, &node)) {
        return;
    }
    if queue.len() < 16 {
        queue.push(node);
    }
}

/// M214: the file input a click inside a `<label>` activates:
/// the nearest enclosing label's labelled control (`for` id
/// in the same tree, else first labelable descendant) when
/// it is an enabled file input. A click on an interactive
/// descendant (another control / anchor / button) is not
/// label activation.
fn label_control(target: &NodeRef) -> Option<NodeRef> {
    // Interactive descendants handle themselves.
    let mut cur = Some(target.clone());
    while let Some(n) = cur {
        match tag_of(&n).as_deref() {
            Some("label") => {
                let control = labelled_control(&n)?;
                if !has_attr(&control, "disabled") {
                    return Some(control);
                }
                return None;
            }
            Some("input") | Some("button") | Some("select") | Some("textarea")
            | Some("a") => return None,
            _ => {}
        }
        cur = parent_node(&n);
    }
    None
}

fn labelled_control(label: &NodeRef) -> Option<NodeRef> {
    if let Some(for_id) = attr(label, "for") {
        // Search the label's tree (root ancestor) for the id.
        let mut root = label.clone();
        while let Some(par) = parent_node(&root) {
            root = par;
        }
        for n in descendants_inclusive(&root) {
            if attr(&n, "id").as_deref() == Some(for_id.as_str())
                && matches!(
                    tag_of(&n).as_deref(),
                    Some("input") | Some("button") | Some("select") | Some("textarea")
                )
            {
                return Some(n);
            }
        }
        return None;
    }
    descendants_inclusive(label).into_iter().find(|n| {
        !Rc::ptr_eq(n, label)
            && matches!(
                tag_of(n).as_deref(),
                Some("input") | Some("button") | Some("select") | Some("textarea")
            )
    })
}

/// M267: legacy pre-activation state. Spec (HTML activation
/// behaviour for checkbox/radio): checkedness flips BEFORE the
/// `click` event is dispatched, so click handlers (and React's
/// click-synthesized onChange for checkbox) read the NEW value;
/// a canceled click reverts it and no input/change fire.
pub(crate) struct ClickActivation {
    changed: bool,
    restore: Vec<(NodeRef, bool)>,
}

pub(crate) fn begin_click_activation(
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
) -> Option<ClickActivation> {
    if has_attr(target, "disabled") {
        return None;
    }
    if is_checkbox(target) {
        let was = is_checked(target, state);
        set_checked(target, state, !was);
        return Some(ClickActivation { changed: true, restore: vec![(target.clone(), was)] });
    }
    if is_radio(target) {
        if is_checked(target, state) {
            return Some(ClickActivation { changed: false, restore: Vec::new() });
        }
        // Snapshot the whole group for cancel-revert.
        let name = attr(target, "name");
        let owner = owner_form(target);
        let root = state.borrow().shared.borrow().document_root.clone();
        let mut restore = Vec::new();
        for cand in descendants_inclusive(&root) {
            if !is_radio(&cand) || attr(&cand, "name") != name {
                continue;
            }
            let cand_owner = owner_form(&cand);
            let same = match (&owner, &cand_owner) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if same {
                restore.push((cand.clone(), is_checked(&cand, state)));
            }
        }
        check_radio_exclusive(target, state);
        return Some(ClickActivation { changed: true, restore });
    }
    None
}

/// Finish a click dispatch: canceled -> revert pre-activation;
/// otherwise fire input then change (Chrome order) when the
/// checkedness changed, then the remaining default action.
pub(crate) fn finish_click_activation(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    not_prevented: bool,
    pre: Option<ClickActivation>,
    trusted: bool,
) {
    if !not_prevented {
        if let Some(pre) = pre {
            for (node, was) in pre.restore {
                set_checked(&node, state, was);
            }
        }
        return;
    }
    if let Some(pre) = pre {
        if pre.changed {
            veyra_dom::validity::mark_user_interacted(target);
            if trusted {
                dispatch_js_event(ctx, state, target, "input", true, false);
                dispatch_js_event(ctx, state, target, "change", true, false);
            } else {
                dispatch_js_event_untrusted(ctx, state, target, "input", true, false);
                dispatch_js_event_untrusted(ctx, state, target, "change", true, false);
            }
        }
        return;
    }
    click_default_action(ctx, state, target, trusted);
}

/// The click default action: runs after a `click` event whose
/// default was NOT prevented. Checkbox flips (fires `input`
/// then `change`, Chrome order); radio sets checked and
/// unchecks its group — same `name`, same form owner (both
/// formless counts as the same group), same document — firing
/// `input` then `change` on the clicked radio only; reset fires
/// a cancelable `reset` event at the owner form and restores
/// defaults unless prevented; a submit control runs
/// `requestSubmit` with itself as the submitter.
pub(crate) fn click_default_action(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    target: &NodeRef,
    trusted: bool,
) {
    if has_attr(target, "disabled") {
        return;
    }
    // M262: popover invoker activation wins over submit/reset.
    if crate::document_batch::popover_invoker_activate(ctx, state, target) {
        return;
    }
    // M214: an `<input type=file>` click opens the file
    // chooser — queued for the engine drain, which broadcasts
    // CDP `Page.fileChooserOpened` / BiDi
    // `input.fileDialogOpened`; accept rides the existing
    // set-files paths (M195). A click inside a `<label>`
    // whose labelled control is a file input activates it
    // the same way (the label activation behaviour), unless
    // the click already landed on an interactive descendant.
    if is_file_input(target) {
        queue_file_chooser(state, target.clone());
        return;
    }
    // M267: label activation behaviour (general, was file-only):
    // a click on a label (or non-interactive descendant) fires a
    // synthetic click at the labelled control, with the full
    // activation sequence; file controls queue the chooser.
    if let Some(control) = label_control(target) {
        if is_file_input(&control) {
            queue_file_chooser(state, control);
            return;
        }
        let pre = begin_click_activation(state, &control);
        let result = if trusted {
            dispatch_js_event(ctx, state, &control, "click", true, true)
        } else {
            dispatch_js_event_untrusted(ctx, state, &control, "click", true, true)
        };
        finish_click_activation(ctx, state, &control, result, pre, trusted);
        return;
    }
    if is_reset_control(target) {
        if let Some(form) = owner_form(target) {
            let not_prevented = dispatch_js_event(ctx, state, &form, "reset", true, true);
            if not_prevented {
                reset_form(state, &form);
            }
        }
        return;
    }
    if is_submit_control(target) {
        if let Some(form) = owner_form(target) {
            let _ = request_submit(ctx, state, &form, Some(target.clone()));
        }
        return;
    }
    // M67: an `<a href>` click navigates (the activation
    // behaviour). The click target may be a descendant of
    // the anchor (`<a><span>text</span></a>` hit-tests the
    // span), so the nearest enclosing anchor wins — same
    // walk as `owner_form`. Only a plain same-tab GET is
    // queued: M214 `_blank` / named targets queue as popup
    // navigations (the drain opens/reuses a tab);
    // non-http(s) schemes are a no-op (`mailto:`,
    // `javascript:` — never fetched, never faked). The
    // navigation is queued, never inline: the engine
    // drains it in `after_js_for` (the M57/M66 pattern).
    // M100: the drain decides fragment-only vs full
    // navigation (same display form → update `document_url`
    // + the history entry in place, no refetch), so the
    // click queues unconditionally — the old same-document
    // gate lived here and compared a fragment-free resolved
    // URL against a fragment-carrying `document_url`, which
    // broke once fragments arrived.
    if let Some(anchor) = enclosing_anchor(target) {
        if let Some(href) = attr(&anchor, "href") {
            if !href.is_empty() {
                let target_attr = attr(&anchor, "target");
                // M202: _top/_parent queue with their target
                // (the drain applies sandbox top-navigation).
                // M214: _blank/named queue too — the drain
                // opens a popup tab (sandbox allow-popups
                // enforced there for frame documents).
                {
                    if let Some(url) = resolve_href(&href, state) {
                        let referrer_policy = attr(&anchor, "referrerpolicy")
                            .map(|v| v.trim().to_ascii_lowercase())
                            .filter(|v| {
                                veyra_core::policy::is_referrer_policy(v)
                            });
                        queue_navigate(
                            state,
                            NavigateAction {
                                url,
                                replace: false,
                                target: target_attr,
                                referrer_policy,
                                window_id: None,
                                // M217: rel=noopener/noreferrer
                                // severs the opener (spec:
                                // noreferrer implies noopener).
                                noopener: attr(&anchor, "rel")
                                    .is_some_and(|rel| {
                                        rel.split_ascii_whitespace().any(|t| {
                                            t.eq_ignore_ascii_case("noopener")
                                                || t.eq_ignore_ascii_case("noreferrer")
                                        })
                                    }),
                            },
                        );
                    }
                }
            }
        }
    }
}

/// The nearest enclosing `<a>` (the target itself, or an
/// ancestor) — the activation behaviour runs on the anchor
/// even when the click hit a descendant element.
fn enclosing_anchor(node: &NodeRef) -> Option<NodeRef> {
    let mut cur = Some(node.clone());
    while let Some(n) = cur {
        if tag_of(&n).as_deref() == Some("a") {
            return Some(n);
        }
        cur = parent_node(&n);
    }
    None
}

/// Resolve `href` against the document URL (no `<base>`
/// support — standing limitation, same as
/// `form_action_url`). Returns the HREF form (fragment
/// included — M100: the drain needs it to tell a
/// fragment-only click from a full navigation). `None` when
/// there is no document URL and the href is not absolute,
/// or when the resolved URL is not http(s) (the engine
/// never fetches other schemes for a navigation).
pub(crate) fn resolve_href(href: &str, state: &Rc<RefCell<HostState>>) -> Option<String> {
    let doc_url = state.borrow().shared.borrow().document_url.clone();
    let base = doc_url.as_deref().and_then(|d| parse_url(d).ok());
    let resolved = match base {
        Some(b) => b.resolve(href).ok().map(|u| u.to_href()),
        None => parse_url(href).ok().map(|u| u.to_href()),
    }?;
    if resolved.starts_with("http://") || resolved.starts_with("https://") {
        Some(resolved)
    } else {
        None
    }
}

pub(crate) fn queue_navigate(
    state: &Rc<RefCell<HostState>>,
    mut action: NavigateAction,
) {
    // M202: upgrade-insecure-requests also upgrades
    // navigations initiated by this document.
    let upgrade = state
        .borrow()
        .shared
        .borrow()
        .policy
        .upgrade_insecure_requests();
    if upgrade {
        if let Some(upgraded) = veyra_core::upgraded_url(&action.url) {
            action.url = upgraded;
        }
    }
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    let mut queue = shared.navigate_actions.borrow_mut();
    push_capped(&mut queue, action, |a, b| {
        a.url == b.url
            && a.replace == b.replace
            && a.target == b.target
            // M217: two window.open calls are two popups,
            // even to the same URL/target — each minted its
            // own registry entry and returned its own proxy.
            && a.window_id == b.window_id
    });
}

/// Queue a deferred page reload (M174): `location.reload()`
/// appends here; the engine drain calls `reload_with_loader`.
/// Never reload inline from a binding.
pub(crate) fn queue_reload(state: &Rc<RefCell<HostState>>) {
    // M203 A200-H7: coalesce — at most one pending reload
    // per drain, however many times `location.reload()` ran
    // in the task.
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    let mut queue = shared.reload_actions.borrow_mut();
    if queue.is_empty() {
        queue.push(crate::runtime::ReloadAction);
    }
}

/// Extract a `NodeRef` from a JS value that must be a DOM
/// node (for `requestSubmit(submitter?)`): `None` when the
/// value is `undefined` / `null` (no submitter), an error
/// when it is present but not a node.
pub(crate) fn submitter_arg(
    value: Option<&BoaValue>,
) -> Result<Option<NodeRef>, BoaError> {
    match value {
        None => Ok(None),
        Some(v) if v.is_undefined() || v.is_null() => Ok(None),
        Some(v) => Ok(Some(this_node(v)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::get_element_by_id;
    use veyra_html::parse_document;

    fn doc_for(html: &str) -> veyra_dom::Document {
        parse_document(html).document
    }

    fn state_for(html: &str) -> (Rc<RefCell<HostState>>, veyra_dom::Document) {
        let doc = doc_for(html);
        let state = HostState::default();
        state.shared.borrow_mut().document_root = doc.root.clone();
        state.shared.borrow_mut().document_url =
            Some("http://127.0.0.1/page-form.html".to_string());
        (Rc::new(RefCell::new(state)), doc)
    }

    const FORM_HTML: &str = r#"<html><body>
      <form id="f" action="/form-echo" method="post">
        <input type="text" name="q" value="hi">
        <input type="hidden" name="tok" value="abc">
        <input type="checkbox" name="agree" value="yes" checked>
        <input type="checkbox" name="nope" value="yes">
        <input type="radio" name="color" value="red" checked>
        <input type="radio" name="color" value="blue">
        <input type="radio" name="other" value="x">
        <select name="pick">
          <option value="a">A</option>
          <option value="b" selected>B</option>
          <option>C</option>
        </select>
        <select name="multi" multiple>
          <option value="m1" selected>M1</option>
          <option value="m2">M2</option>
          <option value="m3" selected>M3</option>
        </select>
        <input type="text" name="off" value="skip" disabled>
        <input type="file" name="up">
        <textarea name="note">hello</textarea>
        <input type="submit" name="send" value="Go">
      </form>
    </body></html>"#;

    #[test]
    fn urlencode_rules() {
        assert_eq!(urlencode("hello world"), "hello+world");
        assert_eq!(urlencode("a&b=c?d"), "a%26b%3Dc%3Fd");
        assert_eq!(urlencode("*-._~"), "*-._%7E");
        assert_eq!(urlencode("café"), "caf%C3%A9");
        assert_eq!(urlencode(""), "");
    }

    #[test]
    fn encode_form_data_joins_pairs() {
        assert_eq!(
            encode_form_data(&[
                ("q".to_string(), "a b".to_string()),
                ("x".to_string(), "1&2".to_string()),
            ]),
            "q=a+b&x=1%262"
        );
    }

    #[test]
    fn successful_controls_collection() {
        let (state, doc) = state_for(FORM_HTML);
        let form = get_element_by_id(&doc.root, "f").unwrap();
        let pairs = collect_form_data(&form, None, &state);
        assert_eq!(
            pairs,
            vec![
                ("q".to_string(), "hi".to_string()),
                ("tok".to_string(), "abc".to_string()),
                ("agree".to_string(), "yes".to_string()),
                ("color".to_string(), "red".to_string()),
                ("pick".to_string(), "b".to_string()),
                ("multi".to_string(), "m1".to_string()),
                ("multi".to_string(), "m3".to_string()),
                // M195: an unselected file input contributes
                // its empty filename (spec urlencoded).
                ("up".to_string(), "".to_string()),
                ("note".to_string(), "hello".to_string()),
            ]
        );
    }

    #[test]
    fn submitter_contributes_its_pair() {
        let (state, doc) = state_for(FORM_HTML);
        let form = get_element_by_id(&doc.root, "f").unwrap();
        let submit = descendants_inclusive(&form)
            .into_iter()
            .find(|n| input_type_of(n) == "submit")
            .unwrap();
        let pairs = collect_form_data(&form, Some(&submit), &state);
        assert!(pairs.contains(&("send".to_string(), "Go".to_string())));
        // The unchecked box and the disabled input still
        // contribute nothing; the file input contributes its
        // empty filename (M195).
        assert!(!pairs.iter().any(|(n, _)| n == "nope" || n == "off"));
        assert!(pairs.contains(&("up".to_string(), "".to_string())));
    }

    #[test]
    fn checkbox_without_value_submits_on() {
        let (state, doc) = state_for(
            r#"<html><body><form id="f"><input type="checkbox" name="c" checked></form></body></html>"#,
        );
        let form = get_element_by_id(&doc.root, "f").unwrap();
        assert_eq!(
            collect_form_data(&form, None, &state),
            vec![("c".to_string(), "on".to_string())]
        );
    }

    #[test]
    fn select_defaults_attribute_first_option_multiple() {
        let (state, doc) = state_for(FORM_HTML);
        let selects: Vec<NodeRef> = descendants_inclusive(&doc.root)
            .into_iter()
            .filter(|n| tag_of(n).as_deref() == Some("select"))
            .collect();
        assert_eq!(selects.len(), 2);
        // `pick`: the `selected` attribute wins.
        assert_eq!(ensure_select_state(&selects[0], &state), vec![1]);
        assert_eq!(select_value(&selects[0], &state), "b");
        // `multi`: the attribute set, in order.
        assert_eq!(ensure_select_state(&selects[1], &state), vec![0, 2]);
        // No attribute, single-select → first non-disabled option.
        let (state2, doc2) = state_for(
            r#"<html><body><form id="f"><select name="s"><option value="x" disabled>X</option><option value="y">Y</option></select></form></body></html>"#,
        );
        let sel = descendants_inclusive(&doc2.root)
            .into_iter()
            .find(|n| tag_of(n).as_deref() == Some("select"))
            .unwrap();
        assert_eq!(ensure_select_state(&sel, &state2), vec![1]);
        assert_eq!(select_value(&sel, &state2), "y");
    }

    #[test]
    fn select_value_setter_selects_one_or_none() {
        let (state, doc) = state_for(FORM_HTML);
        let sel = descendants_inclusive(&doc.root)
            .into_iter()
            .find(|n| tag_of(n).as_deref() == Some("select"))
            .unwrap();
        set_select_value(&sel, &state, "a");
        assert_eq!(ensure_select_state(&sel, &state), vec![0]);
        set_select_value(&sel, &state, "zzz");
        assert_eq!(ensure_select_state(&sel, &state), Vec::<usize>::new());
        assert_eq!(select_value(&sel, &state), "");
    }

    #[test]
    fn option_value_falls_back_to_text() {
        let (state, doc) = state_for(FORM_HTML);
        let options: Vec<NodeRef> = descendants_inclusive(&doc.root)
            .into_iter()
            .filter(|n| tag_of(n).as_deref() == Some("option"))
            .collect();
        assert_eq!(option_value(&options[2]), "C");
        assert_eq!(option_label(&options[2]), "C");
    }

    #[test]
    fn post_submission_builds_url_body() {
        let (state, doc) = state_for(FORM_HTML);
        let form = get_element_by_id(&doc.root, "f").unwrap();
        let action = build_submission(&form, None, &state).unwrap();
        assert_eq!(action.method, "POST");
        assert_eq!(action.url, "http://127.0.0.1/form-echo");
        assert_eq!(
            String::from_utf8(action.body.unwrap()).unwrap(),
            "q=hi&tok=abc&agree=yes&color=red&pick=b&multi=m1&multi=m3&up=&note=hello"
        );
    }

    #[test]
    fn get_submission_replaces_query() {
        let (state, doc) = state_for(
            r#"<html><body><form id="f" action="/search?old=1" method="get"><input type="text" name="q" value="a b"></form></body></html>"#,
        );
        let form = get_element_by_id(&doc.root, "f").unwrap();
        let action = build_submission(&form, None, &state).unwrap();
        assert_eq!(action.method, "GET");
        assert_eq!(action.url, "http://127.0.0.1/search?q=a+b");
        assert!(action.body.is_none());
    }

    #[test]
    fn method_case_insensitive_invalid_is_get() {
        let (state, doc) = state_for(
            r#"<html><body>
              <form id="a" method="POST" action="/x"></form>
              <form id="b" method="put" action="/x"></form>
              <form id="c" action="/x"></form>
            </body></html>"#,
        );
        assert_eq!(
            form_method(&get_element_by_id(&doc.root, "a").unwrap()),
            "post"
        );
        assert_eq!(
            form_method(&get_element_by_id(&doc.root, "b").unwrap()),
            "get"
        );
        assert_eq!(
            form_method(&get_element_by_id(&doc.root, "c").unwrap()),
            "get"
        );
        let _ = state;
    }

    #[test]
    fn reset_restores_defaults() {
        let (state, doc) = state_for(FORM_HTML);
        let form = get_element_by_id(&doc.root, "f").unwrap();
        // Mutate: uncheck `agree`, check `nope`, flip the radio,
        // change the text value and the select.
        let agree = descendants_inclusive(&form)
            .into_iter()
            .find(|n| attr(n, "name").as_deref() == Some("agree"))
            .unwrap();
        let nope = descendants_inclusive(&form)
            .into_iter()
            .find(|n| attr(n, "name").as_deref() == Some("nope"))
            .unwrap();
        set_checked(&agree, &state, false);
        set_checked(&nope, &state, true);
        let text = descendants_inclusive(&form)
            .into_iter()
            .find(|n| attr(n, "name").as_deref() == Some("q"))
            .unwrap();
        let mut s = ensure_input_state(&text, &state);
        s.value = "changed".to_string();
        set_input_state(&text, &state, s);
        let sel = descendants_inclusive(&form)
            .into_iter()
            .find(|n| tag_of(n).as_deref() == Some("select"))
            .unwrap();
        set_select_value(&sel, &state, "a");
        reset_form(&state, &form);
        assert!(is_checked(&agree, &state));
        assert!(!is_checked(&nope, &state));
        assert_eq!(ensure_input_state(&text, &state).value, "hi");
        assert_eq!(select_value(&sel, &state), "b");
    }

    // -- M162: form owner, listed elements, named getter --

    const OWNER_HTML: &str = r#"<html><body>
      <form id="f1"><input id="in1" type="text" name="a" value="1"></form>
      <form id="f2"><input id="in2" type="text" name="b" value="2"></form>
      <div id="d"><input id="in3" type="text" name="c" value="3" form="f1"></div>
      <input id="in4" type="text" name="d" value="4" form="tidak-ada">
      <input id="in5" type="text" name="e" value="5" form="d">
      <input id="in6" type="text" name="f" value="6">
      <div id="plain">x</div>
    </body></html>"#;

    #[test]
    fn owner_form_attribute_cases() {
        let (_state, doc) = state_for(OWNER_HTML);
        let f1 = get_element_by_id(&doc.root, "f1").unwrap();
        let f2 = get_element_by_id(&doc.root, "f2").unwrap();
        let by_id = |id: &str| get_element_by_id(&doc.root, id).unwrap();
        // Ancestor wins when there is no `form` attribute.
        assert!(Rc::ptr_eq(&owner_form(&by_id("in1")).unwrap(), &f1));
        assert!(Rc::ptr_eq(&owner_form(&by_id("in2")).unwrap(), &f2));
        // `form="f1"` outside any form → f1.
        assert!(Rc::ptr_eq(&owner_form(&by_id("in3")).unwrap(), &f1));
        // `form` pointing nowhere → null (no ancestor form).
        assert!(owner_form(&by_id("in4")).is_none());
        // `form` pointing at a non-form element (the div #d)
        // falls back to the ancestor — none here → null.
        assert!(owner_form(&by_id("in5")).is_none());
        // Formless, no `form` attribute → null.
        assert!(owner_form(&by_id("in6")).is_none());
        // A non-listed element inside a form has NO owner.
        let plain = get_element_by_id(&doc.root, "plain").unwrap();
        assert!(owner_form(&plain).is_none());
    }

    #[test]
    fn form_controls_owner_matching() {
        let (state, doc) = state_for(OWNER_HTML);
        let f1 = get_element_by_id(&doc.root, "f1").unwrap();
        let f2 = get_element_by_id(&doc.root, "f2").unwrap();
        // f1's data now includes the outside control (form="f1")
        // and excludes f2's control — the old descendants walk
        // did the opposite for the outside one.
        let pairs = collect_form_data(&f1, None, &state);
        assert_eq!(
            pairs,
            vec![
                ("a".to_string(), "1".to_string()),
                ("c".to_string(), "3".to_string()),
            ]
        );
        assert_eq!(
            collect_form_data(&f2, None, &state),
            vec![("b".to_string(), "2".to_string())]
        );
    }

    #[test]
    fn listed_elements_filter() {
        let (_state, doc) = state_for(
            r#"<html><body><form id="f">
              <fieldset id="fs"></fieldset>
              <input type="text" name="t">
              <input type="image" name="pic">
              <output name="o">x</output>
              <object name="ob"></object>
              <select name="s"><option>a</option></select>
            </form></body></html>"#,
        );
        let form = get_element_by_id(&doc.root, "f").unwrap();
        let tags: Vec<String> = listed_elements(&form)
            .iter()
            .map(|n| n.borrow().tag_name_lower().unwrap())
            .collect();
        // fieldset + text input + output + object + select;
        // the image input is excluded (the §4.10.3 rule).
        assert_eq!(tags, vec!["fieldset", "input", "output", "object", "select"]);
    }

    #[test]
    fn radio_list_value_rules() {
        let (state, doc) = state_for(
            r#"<html><body><form id="f">
              <input type="radio" name="warna" value="merah" checked>
              <input type="radio" name="warna" value="biru">
              <input type="radio" name="tanpa" checked>
              <input type="radio" name="tanpa">
              <input type="radio" name="kosong">
              <input type="radio" name="kosong">
            </form></body></html>"#,
        );
        let form = get_element_by_id(&doc.root, "f").unwrap();
        let nodes_of = |name: &str| {
            listed_elements(&form)
                .into_iter()
                .filter(|n| attr(n, "name").as_deref() == Some(name))
                .collect::<Vec<_>>()
        };
        // Checked radio with a value → that value.
        assert_eq!(radio_list_value(&nodes_of("warna"), &state), "merah");
        // Checked radio without a `value` attribute → "on".
        assert_eq!(radio_list_value(&nodes_of("tanpa"), &state), "on");
        // Nothing checked → "".
        assert_eq!(radio_list_value(&nodes_of("kosong"), &state), "");
        // Setter checks the matching radio, exclusively.
        set_radio_list_value(&nodes_of("warna"), "biru", &state);
        assert_eq!(radio_list_value(&nodes_of("warna"), &state), "biru");
        let merah = &nodes_of("warna")[0];
        assert!(!is_checked(merah, &state));
        // No match checks nothing (the checked one stays).
        set_radio_list_value(&nodes_of("warna"), "hijau", &state);
        assert_eq!(radio_list_value(&nodes_of("warna"), &state), "biru");
    }

    #[test]
    fn past_names_map_rename_and_move() {
        let (state, doc) = state_for(OWNER_HTML);
        let f1 = get_element_by_id(&doc.root, "f1").unwrap();
        let f2 = get_element_by_id(&doc.root, "f2").unwrap();
        let in1 = get_element_by_id(&doc.root, "in1").unwrap();
        // First resolution records the name.
        assert!(matches!(
            resolve_form_named(&f1, "a", &state),
            Some(FormNamedResolution::Single(_))
        ));
        // Rename a → z ("b" is already taken by in2 in f2 —
        // reusing it would make the f2 check a multi-match):
        // the OLD name still resolves (past names), the new
        // one resolves live.
        in1.borrow_mut().set_attribute("name", "z");
        let again = resolve_form_named(&f1, "a", &state);
        assert!(matches!(again, Some(FormNamedResolution::Single(_))));
        assert!(Rc::ptr_eq(
            match &again {
                Some(FormNamedResolution::Single(n)) => n,
                _ => unreachable!(),
            },
            &in1
        ));
        assert!(matches!(
            resolve_form_named(&f1, "z", &state),
            Some(FormNamedResolution::Single(_))
        ));
        // Move the element to f2: f1's entries are dropped
        // (lazy validation — owner changed), f2 resolves it.
        veyra_dom::append_child(&f2, in1.clone()).unwrap();
        assert!(resolve_form_named(&f1, "a", &state).is_none());
        assert!(resolve_form_named(&f1, "z", &state).is_none());
        assert!(matches!(
            resolve_form_named(&f2, "z", &state),
            Some(FormNamedResolution::Single(_))
        ));
    }

    #[test]
    fn named_getter_img_fallback() {
        let (state, doc) = state_for(
            r#"<html><body><form id="f">
              <img id="pic" name="logo" src="x.png">
              <input type="text" name="t">
            </form></body></html>"#,
        );
        let form = get_element_by_id(&doc.root, "f").unwrap();
        // No listed element is named "logo" — the `img`
        // descendant resolves via step 2.
        let found = resolve_form_named(&form, "logo", &state);
        assert!(matches!(found, Some(FormNamedResolution::Single(_))));
        assert_eq!(
            match &found {
                Some(FormNamedResolution::Single(n)) => n.borrow().tag_name_lower().unwrap(),
                _ => unreachable!(),
            },
            "img"
        );
        // A listed element wins over the img when both match.
        let img = get_element_by_id(&doc.root, "pic").unwrap();
        img.borrow_mut().set_attribute("name", "t");
        let found = resolve_form_named(&form, "t", &state);
        assert_eq!(
            match &found {
                Some(FormNamedResolution::Single(n)) => n.borrow().tag_name_lower().unwrap(),
                _ => unreachable!(),
            },
            "input"
        );
    }
}


/// M214/M217: resolve a `window.open` URL argument: no URL
/// (or `about:blank`) opens a blank popup; anything else must
/// resolve to http(s) against the document (base-aware via
/// `resolve_href`). `None` = blocked popup (binding returns
/// `null`).
pub(crate) fn resolve_popup_url(
    state: &Rc<RefCell<HostState>>,
    url: Option<&str>,
) -> Option<String> {
    match url.map(str::trim).filter(|u| !u.is_empty()) {
        None => Some("about:blank".to_string()),
        Some("about:blank") => Some("about:blank".to_string()),
        Some(u) => resolve_href(u, state),
    }
}

/// M214/M217: queue the popup navigation for an already
/// resolved URL (default target `_blank`; `_self` / `_top` /
/// `_parent` queue as ordinary navigations; a named target
/// reuses its tab at the drain). `window_id` is the cross-tab
/// registry entry minted by the binding (M217) so the drain
/// binds the entry the returned WindowProxy points at.
pub(crate) fn queue_window_open(
    state: &Rc<RefCell<HostState>>,
    resolved: &str,
    target: Option<&str>,
    window_id: Option<u64>,
    noopener: bool,
) {
    let target = target
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("_blank")
        .to_string();
    queue_navigate(
        state,
        NavigateAction {
            url: resolved.to_string(),
            replace: false,
            target: Some(target),
            referrer_policy: None,
            window_id,
            noopener,
        },
    );
}
