//! Live `NodeList` / `HTMLCollection` (M158): the DOM Standard
//! §4.2.10 collections, chain item 2 of 25.
//!
//! Mechanism (the M132 `classList` precedent, which is the M95
//! `Element.style` cached-proxy precedent): a `JsProxy` with the
//! same six traps, trap data = the shared `HostState` + the root
//! `NodeRef` + a `CollectionFilter` + the kind, and every trap /
//! method re-runs the filter against the live tree at call time,
//! so a held reference follows mutations. The proxy is cached
//! per (node, accessor) in `__veyra_refs` for the `[SameObject]`
//! attribute getters (`children`, `childNodes`, `table.rows`,
//! `tBodies`, `section.rows`, `row.cells`, `.labels`,
//! `select.options`); method calls (`getElementsByTagName` /
//! `getElementsByClassName`) and `querySelectorAll` return a
//! fresh proxy per call (identity there is MAY, not MUST —
//! liveness is what the spec demands).
//!
//! The filters already existed as Rust helpers (`table_rows`,
//! `section_rows`, `row_cells`, `labels_of`, `options_of`,
//! `elements_by_classes`, `get_elements_by_tag_name`, element
//! children); only the object was missing, not the data. The
//! target carries the trap data plus the methods and the
//! `length` accessor as its own properties (per collection,
//! closing over the root + filter — the shared proto cannot,
//! it serves every collection, and Boa 0.22.0 exposes no
//! public proxy-target accessor a shared-proto method could
//! use to recover the root from `this`). Consequence, recorded
//! honestly (the M132 precedent, plan §7): `a.rows.item ===
//! b.rows.item` is FALSE (per-collection closures), unlike
//! Chrome where the methods live on the prototypes.
//! Same-object identity (`el.children === el.children`,
//! `el.children.item === el.children.item`) holds.
//!
//! `querySelectorAll` returns a NodeList with a `Static`
//! filter — a snapshot, correct per spec ("unless otherwise
//! stated" the collection is live; `querySelectorAll`
//! states otherwise). `elementsFromPoint` and
//! MutationObserver records stay plain JS arrays (a
//! `sequence<Element>` / a record sequence — snapshot is
//! correct there too).
//!
//! `select.options` is a live `HTMLCollection` Tier 1 (its Chrome
//! type `HTMLOptionsCollection` is iterable, and Playwright's
//! injected `selectOptions` needs indexable + `length` + iterable,
//! the M66 comment). The Tier-1 cut is only the `length` setter /
//! `add` / `remove` / `selectedIndex` extras, which stay Tier 2.
//!
//! Spec: DOM Standard §4.2.10, live text read 2026-12-01
//! 02:15 UTC (full citations in the research note §2), plus
//! WebIDL §3.7.9 step 1, live text read 2026-12-01 (the M158
//! follow-up correction — M158 misread the IDL as "NO iterable"):
//! an interface with an indexed property getter gets
//! `@@iterator` (=== `%Array.prototype.values%`) on its prototype
//! with NO `iterable<>` declaration needed; the declaration only
//! adds `entries` / `keys` / `values` / `forEach` (step 1.2).
//! The proven rules:
//! - A collection is a live view over the subtree rooted at
//!   its root, filtered, in tree order; attributes and
//!   methods operate on the actual data, not a snapshot.
//! - `NodeList`: `length`, `item(index)` (null when absent),
//!   `iterable<Node>` (a value iterator, so `entries` / `keys` /
//!   `values` / `forEach` too), supported property indices.
//! - `HTMLCollection`: `length`, `item(index)`,
//!   `namedItem(name)` (first element with that ID, else
//!   first with that `name`, tree order),
//!   `LegacyUnenumerableNamedProperties` (named properties
//!   are NOT enumerable), supported property names = ID then
//!   `name` of each element. Iterable via `@@iterator`
//!   (WebIDL §3.7.9 step 1.1 — `item` IS an indexed property
//!   getter); `entries` / `keys` / `values` / `forEach` are
//!   NOT installed (no value-iterator declaration, step 1.2).
//! - `children` / `childNodes` (and the other attribute
//!   getters) are `[SameObject]`.
//!
//! Deliberate deviations / Tier 1 cuts, recorded here:
//! - Per-collection target methods (above): `a.rows.item ===
//!   b.rows.item` is FALSE.
//! - `item()` with a MISSING argument throws `TypeError`
//!   (the WebIDL required-argument rule + the classList
//!   `item()` precedent; the plan §4 check 7 guessed "→ 0" —
//!   that guess is wrong, see eval §4). `item(undefined)`
//!   DOES yield index 0 (ToNumber(undefined) is NaN → 0).
//! - `Object.getOwnPropertyDescriptor(coll, 'length')`
//!   reports absent (the classList precedent — the methods
//!   live on the target, not on the proxy's own-key
//!   enumeration); `Object.keys(coll)` returns only the
//!   numeric indices.
//! - `returnByValue` on a collection serializes to nothing
//!   (handle-only, no `value`, no error): the serializer
//!   walk (`runtime.rs`, `serialize_object_value`) only
//!   accepts arrays and plain objects, and a collection
//!   proxy's prototype is the collection proto. Pinned by
//!   gate check 20; Chrome-faithful indexed serialization
//!   is a follow-up, not faked here.
//! - `Symbol.toStringTag` since M194 (issue 109 sweep).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsFunction, JsProxy},
    ObjectInitializer,
};
use boa_engine::property::PropertyKey;
use boa_engine::symbol::JsSymbol;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::{get_elements_by_tag_name, NodeKind, NodeRef};

use crate::bindings::{
    arg_string, child_elements_with_tag, define_accessor, define_data,
    elements_by_classes, get_from_refs, js_bool, js_str, labels_of, native_fn, row_cells,
    section_rows, set_method, store_in_refs, table_rows, type_error, wrap_node,
};
use crate::form::options_of;
use crate::runtime::HostState;

/// Which interface a collection object is an instance of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionKind {
    NodeList,
    HtmlCollection,
    /// `HTMLFormControlsCollection` (M162): an
    /// `HTMLCollection` whose `namedItem` returns a
    /// `RadioNodeList` when several elements share the name
    /// (WHATWG `common-dom-interfaces` §2.5.2.2).
    HtmlFormControlsCollection,
    /// `RadioNodeList` (M162): a `NodeList` with a `.value`
    /// (the checked radio's value, or `""`). A live view
    /// over the nodes matching one name.
    RadioNodeList,
}

impl CollectionKind {
    fn is_html_collection(self) -> bool {
        matches!(
            self,
            CollectionKind::HtmlCollection | CollectionKind::HtmlFormControlsCollection
        )
    }

    /// `NodeList` and its `RadioNodeList` subtype: the
    /// value-iterator interfaces (WebIDL §3.7.9 step 1.2 —
    /// `values` / `keys` / `entries` / `forEach`).
    fn is_node_list(self) -> bool {
        matches!(self, CollectionKind::NodeList | CollectionKind::RadioNodeList)
    }
}

/// The filter a live collection re-runs against the tree on
/// every access. Pure Rust over `NodeRef` — no Boa — so the
/// evaluation itself is unit-testable without a `Context`.
#[derive(Clone, Debug)]
pub(crate) enum CollectionFilter {
    /// All child nodes (any kind).
    Children,
    /// Element children only.
    ElementChildren,
    /// `table_rows` (WHATWG nearest-table filter, M154).
    TableRows,
    /// Direct `tbody` children of a table.
    TableBodies,
    /// The `tr` children of a section.
    SectionRows,
    /// The cell children of a row.
    RowCells,
    /// `labels_of` (M154).
    Labels,
    /// `options_of` (M66).
    Options,
    /// `get_elements_by_tag_name`, root excluded (the Node
    /// method's rule; a Document root never matches a tag).
    ByTagName(String),
    /// `elements_by_classes` (self excluded by the helper).
    ByClassName(Vec<String>),
    /// A frozen snapshot (querySelectorAll — static by spec).
    Static(Vec<NodeRef>),
    /// `form::listed_elements` (M162): the listed elements
    /// owned by the root form, minus image inputs. The root
    /// IS the form.
    FormElements,
    /// The `RadioNodeList` view (M162): the root form's
    /// listed elements whose `id`/`name` is the name — the
    /// live set a `form.elements.namedItem` multi-match (or
    /// a `form[name]` multi-match) wraps.
    FormControlsNamed(String),
    /// The `RadioNodeList` view over `img` descendants
    /// (M162): the root form's descendant `img` elements
    /// whose `id`/`name` is the name — the `form[name]`
    /// step-2 multi-match.
    FormImagesNamed(String),
    /// M200: `document.links` — a/area with href; `anchors` —
    /// a with name. Tag + required attribute.
    ByTagWithAttr(Vec<&'static str>, &'static str),
    /// M241: `fieldset.elements` — listed elements that are
    /// descendants of the root fieldset.
    FieldsetElements,
    /// M246: `document.getElementsByName` — descendants
    /// whose `name` attribute equals the argument.
    ByName(String),
    /// M246: `getElementsByTagNameNS` — descendants in the
    /// namespace (None = null, "*" handled by caller mapping
    /// to the wildcard flag in the local name slot) with the
    /// local name ("*" = any).
    ByTagNameNS(Option<String>, String),
}

/// Evaluate a filter against the live tree, in tree order.
pub(crate) fn evaluate_filter(root: &NodeRef, filter: &CollectionFilter) -> Vec<NodeRef> {
    match filter {
        CollectionFilter::Children => root.borrow().children.clone(),
        CollectionFilter::ElementChildren => root
            .borrow()
            .children
            .iter()
            .filter(|c| matches!(c.borrow().kind, NodeKind::Element(_)))
            .cloned()
            .collect(),
        CollectionFilter::TableRows => table_rows(root),
        CollectionFilter::TableBodies => child_elements_with_tag(root, "tbody"),
        CollectionFilter::SectionRows => section_rows(root),
        CollectionFilter::RowCells => row_cells(root),
        CollectionFilter::Labels => labels_of(root),
        CollectionFilter::Options => options_of(root),
        CollectionFilter::ByTagName(tag) => get_elements_by_tag_name(root, tag)
            .into_iter()
            .filter(|n| !Rc::ptr_eq(n, root))
            .collect(),
        CollectionFilter::ByClassName(classes) => {
            let wanted: Vec<&str> = classes.iter().map(|c| c.as_str()).collect();
            elements_by_classes(root, &wanted)
        }
        CollectionFilter::Static(nodes) => nodes.clone(),
        CollectionFilter::FormElements => crate::form::listed_elements(root),
        CollectionFilter::FormControlsNamed(name) => crate::form::listed_elements(root)
            .into_iter()
            .filter(|n| crate::form::matches_form_name(n, name))
            .collect(),
        CollectionFilter::ByTagWithAttr(tags, attr) => {
            veyra_dom::descendants_inclusive(root)
                .into_iter()
                .filter(|n| {
                    !Rc::ptr_eq(n, root)
                        && crate::form::tag_of(n)
                            .map(|t| tags.contains(&t.as_str()))
                            .unwrap_or(false)
                        && n.borrow().get_attribute(attr).is_some()
                })
                .collect()
        }
        CollectionFilter::ByName(name) => veyra_dom::descendants_inclusive(root)
            .into_iter()
            .filter(|n| {
                !Rc::ptr_eq(n, root)
                    && n.borrow().get_attribute("name") == Some(name.as_str())
            })
            .collect(),
        CollectionFilter::ByTagNameNS(ns, local) => {
            veyra_dom::descendants_inclusive(root)
                .into_iter()
                .filter(|n| {
                    if Rc::ptr_eq(n, root) {
                        return false;
                    }
                    let borrowed = n.borrow();
                    let veyra_dom::NodeKind::Element(data) = &borrowed.kind else {
                        return false;
                    };
                    let elem_ns = borrowed.namespace().map(|n| n.uri());
                    let ns_ok = match ns.as_deref() {
                        Some("*") => true,
                        other => elem_ns.as_deref() == other,
                    };
                    let elem_local = data
                        .tag
                        .split_once(':')
                        .map(|(_, l)| l)
                        .unwrap_or(&data.tag);
                    ns_ok && (local == "*" || elem_local == local)
                })
                .collect()
        }
        CollectionFilter::FieldsetElements => veyra_dom::descendants_inclusive(root)
            .into_iter()
            .filter(|n| {
                !Rc::ptr_eq(n, root) && crate::form::is_listed_element(n)
            })
            .collect(),
        CollectionFilter::FormImagesNamed(name) => {
            let root_clone = root.clone();
            veyra_dom::descendants_inclusive(root)
                .into_iter()
                .filter(|n| {
                    crate::form::tag_of(n).as_deref() == Some("img")
                        && crate::form::matches_form_name(n, name)
                        && crate::form::ancestor_form(n)
                            .as_ref()
                            .map(|o| Rc::ptr_eq(o, &root_clone))
                            .unwrap_or(false)
                })
                .collect()
        }
    }
}

/// `namedItem` matching (DOM §4.2.10.2): the first element in
/// `nodes` whose ID is `name`, else the first whose `name`
/// attribute is `name`, else `None`. Pure, so the ID-before-
/// name order is unit-testable without a Boa `Context`.
pub(crate) fn named_item(nodes: &[NodeRef], name: &str) -> Option<NodeRef> {
    nodes
        .iter()
        .find(|n| n.borrow().get_attribute("id") == Some(name))
        .cloned()
        .or_else(|| {
            nodes
                .iter()
                .find(|n| n.borrow().get_attribute("name") == Some(name))
                .cloned()
        })
}

/// WebIDL `unsigned long` conversion of a `ToNumber` result
/// for `item(index)`: NaN → 0; non-finite or negative → out
/// of range (`None`); otherwise truncate and wrap mod 2^32
/// (so `item(2**32)` reads index 0, Chrome-faithful). Pure.
fn coerce_item_index(n: f64) -> Option<usize> {
    if n.is_nan() {
        return Some(0);
    }
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    Some((n.trunc() as u64 % (1u64 << 32)) as usize)
}

/// Trap data for one collection proxy: the shared `HostState`
/// + the root + the filter + the kind + whether the object is
/// iterable (always true now: `NodeList` via `iterable<Node>`,
/// `HTMLCollection` via WebIDL §3.7.9 step 1.1 — every
/// interface with an indexed property getter gets `@@iterator`).
/// The empty `Trace`
/// is sound on the same justification as `ClassListTrapData`:
/// `HostState` holds no GC-managed pointer that is not
/// reachable from the realm's own roots, the `NodeRef` and
/// the filter are plain Rust data, and the data lives exactly
/// as long as its realm.
pub(crate) struct CollectionTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub root: NodeRef,
    pub filter: CollectionFilter,
    pub kind: CollectionKind,
    pub iterable: bool,
}

unsafe impl Trace for CollectionTrapData {
    custom_trace!(this, _mark, {});
}

impl Finalize for CollectionTrapData {}

impl boa_engine::JsData for CollectionTrapData {}

/// The `__veyra_refs` key for a `[SameObject]` cached
/// collection: per (node, accessor) — NOT per node alone
/// (`el.children` and `el.childNodes` are different
/// objects, and `table.rows` differs from `table.tBodies`).
fn collection_cache_key(accessor: &str, root: &NodeRef) -> String {
    format!("__coll_{accessor}_{:p}", Rc::as_ptr(root))
}

/// A `[SameObject]` attribute getter's collection: the cached
/// proxy from `__veyra_refs`, or a fresh one. The cache holds
/// the proxy, the proxy holds the root, so the node's address
/// cannot be reused while the entry lives (the classList
/// justification).
pub(crate) fn cached_collection(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    filter: CollectionFilter,
    kind: CollectionKind,
    iterable: bool,
    accessor: &str,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let key = collection_cache_key(accessor, root);
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proxy = build_collection_proxy(state, root, filter, kind, iterable, ctx)?;
    store_in_refs(state, &key, BoaValue::from(proxy.clone()), ctx);
    Ok(BoaValue::from(proxy))
}

/// A fresh (uncached) collection: `getElementsByTagName` /
/// `getElementsByClassName` (identity MAY, not MUST) and
/// `querySelectorAll` (a new static list per call).
pub(crate) fn fresh_collection(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    filter: CollectionFilter,
    kind: CollectionKind,
    iterable: bool,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let proxy = build_collection_proxy(state, root, filter, kind, iterable, ctx)?;
    Ok(BoaValue::from(proxy))
}

/// `querySelectorAll`'s static `NodeList`: a snapshot taken
/// at call time, iterable, `instanceof NodeList`.
pub(crate) fn static_node_list(
    state: &Rc<RefCell<HostState>>,
    nodes: Vec<NodeRef>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    fresh_collection(
        state,
        // The root is unused by the Static filter, but the
        // trap data still needs one; the first node (or a
        // detached element when empty) keeps the shape.
        &nodes
            .first()
            .cloned()
            .unwrap_or_else(|| veyra_dom::Node::element("div")),
        CollectionFilter::Static(nodes),
        CollectionKind::NodeList,
        true,
        ctx,
    )
}

/// The shared prototype for a kind, from `__veyra_refs`
/// (installed by `install_globals`; reaching this without it
/// is a host bug, like `wrap_event`'s missing event proto).
fn collection_proto(
    state: &Rc<RefCell<HostState>>,
    kind: CollectionKind,
    ctx: &mut Context,
) -> JsObject {
    let key = match kind {
        CollectionKind::NodeList => "__nodelist_proto",
        CollectionKind::HtmlCollection => "__htmlcollection_proto",
        CollectionKind::HtmlFormControlsCollection => "__formcontrolscollection_proto",
        CollectionKind::RadioNodeList => "__radionodelist_proto",
    };
    match get_from_refs(state, key, ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => panic!("collection prototype {key} not installed"),
    }
}

/// What a named lookup on a collection resolved to: one
/// element, or several (the caller wraps those in a
/// `RadioNodeList` — M162, only `HTMLFormControlsCollection`
/// ever yields `Multiple`).
pub(crate) enum CollectionNamedLookup {
    Single(NodeRef),
    Multiple(Vec<NodeRef>),
}

/// The named resolution for `kind` over `nodes` (already
/// filter-evaluated, tree order): `HTMLCollection` →
/// `named_item` (id first, then `name`, first match only);
/// `HTMLFormControlsCollection` → ALL elements whose
/// `id`/`name` is `name` (one → `Single`, several →
/// `Multiple`, none → `None`). The empty name never
/// matches. Pure, so the id/name order is unit-testable
/// without a Boa `Context`.
pub(crate) fn collection_named_lookup(
    nodes: &[NodeRef],
    kind: CollectionKind,
    name: &str,
) -> Option<CollectionNamedLookup> {
    if name.is_empty() {
        return None;
    }
    match kind {
        CollectionKind::HtmlFormControlsCollection => {
            let matches: Vec<NodeRef> = nodes
                .iter()
                .filter(|n| crate::form::matches_form_name(n, name))
                .cloned()
                .collect();
            match matches.len() {
                0 => None,
                1 => Some(CollectionNamedLookup::Single(matches[0].clone())),
                _ => Some(CollectionNamedLookup::Multiple(matches)),
            }
        }
        CollectionKind::HtmlCollection => {
            named_item(nodes, name).map(CollectionNamedLookup::Single)
        }
        _ => None,
    }
}

/// Build a fresh live `RadioNodeList` over the root form's
/// elements (or descendant imgs) matching `name`: the
/// object a multi-match `namedItem` / named getter returns.
/// The filter re-runs on every access, so a rename changes
/// membership (the M162 §6 liveness rule).
pub(crate) fn radio_node_list(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    name: &str,
    over_images: bool,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let filter = if over_images {
        CollectionFilter::FormImagesNamed(name.to_string())
    } else {
        CollectionFilter::FormControlsNamed(name.to_string())
    };
    fresh_collection(state, root, filter, CollectionKind::RadioNodeList, true, ctx)
}

/// Build one collection proxy: a target carrying the trap
/// data + the methods and the `length` accessor as own
/// properties (each closing over this collection's root +
/// filter), over the kind's shared proto, and the six traps.
fn build_collection_proxy(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    filter: CollectionFilter,
    kind: CollectionKind,
    iterable: bool,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    let proto = collection_proto(state, kind, ctx);
    let data = CollectionTrapData {
        state: state.clone(),
        root: root.clone(),
        filter: filter.clone(),
        kind,
        iterable,
    };
    let target =
        ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build();
    install_collection_members(&target, ctx, state, root, &filter, kind, iterable)?;
    let proxy = JsProxy::builder(target)
        .get(collection_trap_get)
        .set(collection_trap_set)
        .delete_property(collection_trap_delete)
        .own_keys(collection_trap_own_keys)
        .get_own_property_descriptor(collection_trap_get_own_property_descriptor)
        .has(collection_trap_has)
        .build(ctx)?;
    Ok(JsObject::from(proxy))
}

/// The methods + `length` accessor on the target, each
/// closing over this collection's root + filter (the shared
/// proto cannot — it serves every collection, and Boa
/// 0.22.0 exposes no public proxy-target accessor). The
/// closures capture plain-Rust data (`NodeRef` is an `Rc`,
/// the filter holds `String`s / `NodeRef`s — not Boa
/// values), so the `NativeFunction` safety justification is
/// the same as `make_native`'s.
#[allow(clippy::too_many_arguments)]
fn install_collection_members(
    target: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    filter: &CollectionFilter,
    kind: CollectionKind,
    iterable: bool,
) -> Result<(), BoaError> {
    // `length` — getter only (a getter-only accessor throws
    // on assignment in strict mode, like the real thing).
    let root_len = root.clone();
    let filter_len = filter.clone();
    let get = native_fn(ctx, "get length", 0, state, move |_this, _args, _state, _ctx| {
        Ok(BoaValue::from(
            evaluate_filter(&root_len, &filter_len).len() as f64,
        ))
    });
    define_accessor(target, "length", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;

    // `item(index)` — WebIDL `unsigned long`: missing arg →
    // TypeError (required-argument rule, the classList
    // precedent); explicit `undefined` → NaN → 0; out of
    // range (incl. negative, non-finite) → null.
    let root_item = root.clone();
    let filter_item = filter.clone();
    set_method(
        target,
        ctx,
        state,
        "item",
        1,
        move |_this, args, _state, ctx| {
            if args.is_empty() {
                return Err(type_error("item() requires an index argument"));
            }
            let n = args[0].to_number(ctx)?;
            match coerce_item_index(n) {
                Some(idx) => match evaluate_filter(&root_item, &filter_item).get(idx) {
                    Some(node) => Ok(BoaValue::from(wrap_node(node, ctx, _state))),
                    None => Ok(BoaValue::null()),
                },
                None => Ok(BoaValue::null()),
            }
        },
    );

    // `namedItem(name)` — HTMLCollection only. Missing arg →
    // TypeError (required-argument rule).
    if kind.is_html_collection() {
        let root_named = root.clone();
        let filter_named = filter.clone();
        set_method(
            target,
            ctx,
            state,
            "namedItem",
            1,
            move |_this, args, _state, ctx| {
                if args.is_empty() {
                    return Err(type_error("namedItem() requires a name argument"));
                }
                let name = arg_string(args, 0, ctx)?;
                if name.is_empty() {
                    return Ok(BoaValue::null());
                }
                let nodes = evaluate_filter(&root_named, &filter_named);
                match collection_named_lookup(&nodes, kind, &name) {
                    Some(CollectionNamedLookup::Single(node)) => {
                        Ok(BoaValue::from(wrap_node(&node, ctx, _state)))
                    }
                    // M162: several elements share the name —
                    // a live `RadioNodeList` over them (the
                    // `HTMLFormControlsCollection` rule; a
                    // plain `HTMLCollection` never yields this).
                    Some(CollectionNamedLookup::Multiple(_)) => {
                        radio_node_list(_state, &root_named, &name, false, ctx)
                    }
                    None => Ok(BoaValue::null()),
                }
            },
        );
    }

    // `RadioNodeList.value` (M162, WHATWG
    // `common-dom-interfaces` §2.5.2.2): getter = the first
    // checked radio's value (`"on"` without a `value`
    // attribute, `""` when nothing is checked); setter =
    // check the first radio whose value matches. The list
    // re-evaluates live, so a rename changes both.
    if kind == CollectionKind::RadioNodeList {
        let root_value = root.clone();
        let filter_value = filter.clone();
        let get = native_fn(ctx, "get value", 0, state, move |_this, _args, state, _ctx| {
            let nodes = evaluate_filter(&root_value, &filter_value);
            Ok(js_str(&crate::form::radio_list_value(&nodes, state)))
        });
        let root_value_set = root.clone();
        let filter_value_set = filter.clone();
        let set = native_fn(ctx, "set value", 1, state, move |_this, args, state, ctx| {
            let value = arg_string(args, 0, ctx)?;
            let nodes = evaluate_filter(&root_value_set, &filter_value_set);
            crate::form::set_radio_list_value(&nodes, &value, state);
            Ok(BoaValue::undefined())
        });
        define_accessor(target, "value", Some(get), Some(set), ctx)
            .map_err(|e| type_error(e.to_string()))?;
    }

    // `@@iterator` — the values iterator (WebIDL §3.7.9 step
    // 1.1: every interface with an indexed property getter
    // gets `@@iterator` === `%Array.prototype.values%`), live:
    // `next()` re-runs the filter on every call. Installed on
    // every collection when `iterable` (always true now).
    if iterable {
        let root_iter = root.clone();
        let filter_iter = filter.clone();
        let iterator_fn = native_fn(
            ctx,
            "[Symbol.iterator]",
            0,
            state,
            move |_this, _args, state, ctx| {
                Ok(BoaValue::from(make_collection_iterator(
                    &root_iter,
                    &filter_iter,
                    CollectionIteratorKind::Value,
                    ctx,
                    state,
                )?))
            },
        );
        let _ = target.set(
            JsSymbol::iterator(),
            BoaValue::from(iterator_fn),
            false,
            ctx,
        );
    }

    // `values` / `keys` / `entries` / `forEach` — WebIDL §3.7.9
    // step 1.2: only interfaces with a value iterator
    // (`iterable<T>`) get them. `NodeList` declares
    // `iterable<Node>` (and `RadioNodeList` inherits it);
    // `HTMLCollection` declares none, so it gets ONLY
    // `@@iterator` (step 1.1) — these four are
    // deliberately absent there (unit-pinned).
    if kind.is_node_list() {
        for (name, iter_kind) in [
            ("values", CollectionIteratorKind::Value),
            ("keys", CollectionIteratorKind::Key),
            ("entries", CollectionIteratorKind::KeyValue),
        ] {
            let root_it = root.clone();
            let filter_it = filter.clone();
            set_method(target, ctx, state, name, 0, move |_this, _args, state, ctx| {
                Ok(BoaValue::from(make_collection_iterator(
                    &root_it, &filter_it, iter_kind, ctx, state,
                )?))
            });
        }
        // `forEach(callback, thisArg)` — the value-iterator
        // shape: callback(value, index, collection). The node
        // list is snapshotted once at call time (like
        // `%Array.prototype.forEach%`, which reads `length`
        // once); mutations made by the callback do not extend
        // the visit.
        let root_each = root.clone();
        let filter_each = filter.clone();
        set_method(target, ctx, state, "forEach", 1, move |this, args, state, ctx| {
            let Some(callback) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error("NodeList.forEach requires a callback"));
            };
            let Some(func) = JsFunction::from_object(callback) else {
                return Err(type_error("NodeList.forEach requires a callback"));
            };
            let this_arg = args.get(1).cloned().unwrap_or(BoaValue::undefined());
            let nodes = evaluate_filter(&root_each, &filter_each);
            let collection = this.clone();
            for (i, node) in nodes.iter().enumerate() {
                func.call(
                    &this_arg,
                    &[
                        BoaValue::from(wrap_node(node, ctx, state)),
                        BoaValue::from(i as f64),
                        collection.clone(),
                    ],
                    ctx,
                )?;
            }
            Ok(BoaValue::undefined())
        });
    }
    Ok(())
}

/// Read the trap data off a trap's `target` argument
/// (`args[0]`): the target object + the shared `HostState` +
/// the root + the filter + the kind. Every trap starts here.
/// Failing means the proxy was built without its data —
/// impossible through `build_collection_proxy`, so this is a
/// `TypeError`, not a silent fallback.
fn collection_trap_data(
    args: &[BoaValue],
) -> Result<(JsObject, Rc<RefCell<HostState>>, NodeRef, CollectionFilter, CollectionKind, bool), BoaError>
{
    let Some(target) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error("collection proxy trap called without a target"));
    };
    let Some(data) = target.downcast_ref::<CollectionTrapData>() else {
        return Err(type_error("collection proxy target has no trap data"));
    };
    Ok((
        target.clone(),
        data.state.clone(),
        data.root.clone(),
        data.filter.clone(),
        data.kind,
        data.iterable,
    ))
}

/// A trap key as its canonical string form. Boa's
/// `to_property_key` turns canonical numeric strings into
/// `PropertyKey::Index` (`"1"` → `Index(1)`), so a trap that
/// only matches `PropertyKey::String` NEVER sees an index key
/// — `list[1]` would fall through to the target and read
/// `undefined` (the M95 `style[1]` lesson). Symbols have no
/// string form and return `None`. (Local copy of the
/// classList helper — same rule, same wording.)
fn trap_key_string(pkey: &PropertyKey) -> Option<String> {
    match pkey {
        PropertyKey::String(name) => Some(name.to_std_string_lossy()),
        PropertyKey::Index(idx) => Some(idx.get().to_string()),
        PropertyKey::Symbol(_) => None,
    }
}

/// A string key is a canonical array index (`"0"`, `"12"` —
/// not `"01"`, `"-1"`, `"1.5"`, `""`) when it round-trips
/// through `usize`. (Local copy of the classList helper.)
fn canonical_index(key: &str) -> Option<usize> {
    if key.is_empty() {
        return None;
    }
    let n: usize = key.parse().ok()?;
    if n.to_string() == key {
        Some(n)
    } else {
        None
    }
}

/// The JS value a named property resolves to on a
/// collection proxy: a wrapped node, or a fresh
/// `RadioNodeList` when several elements share the name
/// (`HTMLFormControlsCollection` only — M162). `None` when
/// the name matches nothing. The traps use this instead of
/// `named_item` so `form.elements.foo` returns the list
/// for a shared name, like `namedItem` does.
fn collection_named_value(
    state: &Rc<RefCell<HostState>>,
    root: &NodeRef,
    filter: &CollectionFilter,
    kind: CollectionKind,
    name: &str,
    ctx: &mut Context,
) -> Result<Option<BoaValue>, BoaError> {
    let nodes = evaluate_filter(root, filter);
    match collection_named_lookup(&nodes, kind, name) {
        Some(CollectionNamedLookup::Single(node)) => {
            Ok(Some(BoaValue::from(wrap_node(&node, ctx, state))))
        }
        Some(CollectionNamedLookup::Multiple(_)) => {
            Ok(Some(radio_node_list(state, root, name, false, ctx)?))
        }
        None => Ok(None),
    }
}

/// Whether `name` is a supported property name on the
/// collection (any match — the set/delete/has traps only
/// need existence, never the value).
fn collection_has_named(
    root: &NodeRef,
    filter: &CollectionFilter,
    kind: CollectionKind,
    name: &str,
) -> bool {
    collection_named_lookup(&evaluate_filter(root, filter), kind, name).is_some()
}

/// `get` trap: the target's own properties (methods,
/// `length`, `@@iterator`) win; then a canonical index (the
/// node at that index, `undefined` out of range); then — for
/// an HTMLCollection — a supported property name (`namedItem`
/// match, ID before `name`); anything else is `undefined`.
/// Symbol keys fall through to the target (`@@iterator` lives
/// there).
fn collection_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, root, filter, kind, _iterable) = collection_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("collection proxy get trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return target.get(pkey, ctx);
        }
        if let Some(idx) = canonical_index(&key_str) {
            return match evaluate_filter(&root, &filter).get(idx) {
                Some(node) => Ok(BoaValue::from(wrap_node(node, ctx, &state))),
                None => Ok(BoaValue::undefined()),
            };
        }
        if kind.is_html_collection() {
            if let Some(value) =
                collection_named_value(&state, &root, &filter, kind, &key_str, ctx)?
            {
                return Ok(value);
            }
        }
        return Ok(BoaValue::undefined());
    }
    target.get(pkey, ctx)
}

/// `set` trap: the target's own properties forward to the
/// target (`length` has no setter, a method name is
/// shadowed); a canonical index is a silent no-op (indexed
/// properties are read-only); a supported property name is a
/// silent no-op (named properties are read-only); anything
/// else forwards to the target (an expando on the instance —
/// Chrome parity, the classList precedent).
fn collection_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, root, filter, kind, _iterable) = collection_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("collection proxy set trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            let value = args.get(2).cloned().unwrap_or_default();
            let ok = target.set(pkey, value, false, ctx)?;
            return Ok(BoaValue::from(ok));
        }
        if canonical_index(&key_str).is_some() {
            return Ok(BoaValue::from(true));
        }
        if kind.is_html_collection() && collection_has_named(&root, &filter, kind, &key_str) {
            return Ok(BoaValue::from(true));
        }
    }
    let value = args.get(2).cloned().unwrap_or_default();
    let ok = target.set(pkey, value, false, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `deleteProperty` trap: the target's own properties
/// forward to the target; a canonical index is a silent
/// no-op (indexed properties are virtual); a supported
/// property name is a silent no-op; anything else forwards
/// to the target (expando deletion).
fn collection_trap_delete(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, root, filter, kind, _iterable) = collection_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "collection proxy delete trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if canonical_index(&key_str).is_some()
            && !target.has_property(JsString::from(key_str.as_str()), ctx)?
        {
            return Ok(BoaValue::from(true));
        }
        if kind.is_html_collection() && collection_has_named(&root, &filter, kind, &key_str) {
            return Ok(BoaValue::from(true));
        }
    }
    let ok = target.delete_property_or_throw(pkey, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `ownKeys` trap: the numeric indices only — the target's
/// own properties (methods, `length`) are deliberately not
/// listed, and the named properties are
/// `LegacyUnenumerableNamedProperties`, so `Object.keys(coll)`
/// is the list-like surface (`["0", "1", ...]`), the
/// classList precedent.
fn collection_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, root, filter, _kind, _iterable) = collection_trap_data(args)?;
    let nodes = evaluate_filter(&root, &filter);
    let keys: Vec<BoaValue> = (0..nodes.len())
        .map(|i| BoaValue::from(JsString::from(i.to_string())))
        .collect();
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

/// `getOwnPropertyDescriptor` trap: a canonical index
/// reports a plain enumerable/configurable/writable data
/// descriptor holding the node at that index; a supported
/// property name (HTMLCollection) reports a NON-enumerable
/// configurable/writable data descriptor holding the named
/// node; anything else is not an own property of the proxy
/// (the target's own properties are configurable, so
/// reporting them absent violates no invariant).
fn collection_trap_get_own_property_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, state, root, filter, kind, _iterable) = collection_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "collection proxy descriptor trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        let nodes = evaluate_filter(&root, &filter);
        let found: Option<(BoaValue, bool)> = canonical_index(&key_str)
            .and_then(|idx| nodes.get(idx))
            .map(|node| (BoaValue::from(wrap_node(node, ctx, &state)), true))
            .or_else(|| {
                if kind.is_html_collection() {
                    match collection_named_lookup(&nodes, kind, &key_str) {
                        Some(CollectionNamedLookup::Single(node)) => Some((
                            BoaValue::from(wrap_node(&node, ctx, &state)),
                            false,
                        )),
                        // M162: a shared name reports the
                        // `RadioNodeList` (non-enumerable,
                        // like every named property).
                        Some(CollectionNamedLookup::Multiple(_)) => {
                            radio_node_list(&state, &root, &key_str, false, ctx)
                                .ok()
                                .map(|v| (v, false))
                        }
                        None => None,
                    }
                } else {
                    None
                }
            });
        if let Some((value, enumerable)) = found {
            let desc = ObjectInitializer::new(ctx).build();
            define_data(&desc, "value", value, true, true, true, ctx)
                .map_err(|e| type_error(e.to_string()))?;
            define_data(&desc, "writable", BoaValue::from(true), true, true, true, ctx)
                .map_err(|e| type_error(e.to_string()))?;
            define_data(
                &desc,
                "enumerable",
                BoaValue::from(enumerable),
                true,
                true,
                true,
                ctx,
            )
            .map_err(|e| type_error(e.to_string()))?;
            define_data(
                &desc,
                "configurable",
                BoaValue::from(true),
                true,
                true,
                true,
                ctx,
            )
            .map_err(|e| type_error(e.to_string()))?;
            return Ok(BoaValue::from(desc));
        }
    }
    Ok(BoaValue::undefined())
}

/// `has` trap: the target's own properties (methods,
/// `length`, `@@iterator`); a canonical index below
/// `length`; a supported property name (HTMLCollection).
/// False for everything else.
fn collection_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, root, filter, kind, _iterable) = collection_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("collection proxy has trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return Ok(BoaValue::from(true));
        }
        if let Some(idx) = canonical_index(&key_str) {
            if idx < evaluate_filter(&root, &filter).len() {
                return Ok(BoaValue::from(true));
            }
        }
        if kind.is_html_collection() && collection_has_named(&root, &filter, kind, &key_str) {
            return Ok(BoaValue::from(true));
        }
        return Ok(BoaValue::from(false));
    }
    let found = target.has_property(pkey, ctx)?;
    Ok(BoaValue::from(found))
}

// ---------------------------------------------------------------------------
// The iterator
// ---------------------------------------------------------------------------

/// What a collection iterator yields (WebIDL §3.7.9): the
/// `@@iterator` / `values()` kind yields nodes; `keys()`
/// yields indices; `entries()` yields `[index, node]` pairs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CollectionIteratorKind {
    Value,
    Key,
    KeyValue,
}

/// Iterator state: the root + filter (re-run live on every
/// `next()`, like the WebIDL iterable reading through the
/// indexed getter) + the position + the yield kind.
pub(crate) struct CollectionIteratorData {
    pub root: NodeRef,
    pub filter: CollectionFilter,
    pub index: Rc<Cell<usize>>,
    pub kind: CollectionIteratorKind,
}

unsafe impl Trace for CollectionIteratorData {
    custom_trace!(this, _mark, {});
}

impl Finalize for CollectionIteratorData {}

impl boa_engine::JsData for CollectionIteratorData {}

/// Build one iterator object for a collection proxy, yielding
/// per `kind` (values / keys / entries).
fn make_collection_iterator(
    root: &NodeRef,
    filter: &CollectionFilter,
    kind: CollectionIteratorKind,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__collection_iterator_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => {
            let proto = build_collection_iterator_proto(ctx, state)?;
            store_in_refs(
                state,
                "__collection_iterator_proto",
                BoaValue::from(proto.clone()),
                ctx,
            );
            proto
        }
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        CollectionIteratorData {
            root: root.clone(),
            filter: filter.clone(),
            index: Rc::new(Cell::new(0)),
            kind,
        },
        proto,
        ctx,
    )
    .build())
}

/// The iterator prototype: a single `next()` method returning
/// `{ value, done }` plain objects, live over the
/// collection's nodes.
fn build_collection_iterator_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "next", 0, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let Some(data) = obj.downcast_ref::<CollectionIteratorData>() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let nodes = evaluate_filter(&data.root, &data.filter);
        let i = data.index.get();
        let result = ObjectInitializer::new(ctx).build();
        if i >= nodes.len() {
            let _ = result.set(js_string!("value"), BoaValue::undefined(), false, ctx);
            let _ = result.set(js_string!("done"), js_bool(true), false, ctx);
            return Ok(BoaValue::from(result));
        }
        data.index.set(i + 1);
        let value = match data.kind {
            CollectionIteratorKind::Value => {
                BoaValue::from(wrap_node(&nodes[i], ctx, state))
            }
            CollectionIteratorKind::Key => BoaValue::from(i as f64),
            CollectionIteratorKind::KeyValue => BoaValue::from(JsArray::from_iter(
                [
                    BoaValue::from(i as f64),
                    BoaValue::from(wrap_node(&nodes[i], ctx, state)),
                ],
                ctx,
            )),
        };
        let _ = result.set(js_string!("value"), value, false, ctx);
        let _ = result.set(js_string!("done"), js_bool(false), false, ctx);
        Ok(BoaValue::from(result))
    });
    // Iterators are themselves iterable: `[Symbol.iterator]`
    // returns `this` (spec) — without it, spread / `for...of`
    // over the iterator throws "not iterable".
    let iterator_fn = native_fn(ctx, "[Symbol.iterator]", 0, state, |this, _args, _state, _ctx| {
        Ok(this.clone())
    });
    let _ = proto.set(
        JsSymbol::iterator(),
        BoaValue::from(iterator_fn),
        false,
        ctx,
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// Pure-Rust helpers (unit-tested)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::{append_child, Node};

    /// A `<div>` with two element children + one text child.
    fn tree() -> NodeRef {
        let root = Node::element("div");
        let a = Node::element("span");
        a.borrow_mut().set_attribute("id", "a");
        let b = Node::element("span");
        b.borrow_mut().set_attribute("id", "b");
        let text = Node::text("hi");
        append_child(&root, a).unwrap();
        append_child(&root, text).unwrap();
        append_child(&root, b).unwrap();
        root
    }

    #[test]
    fn held_children_follow_append() {
        // The filter re-reads the live tree on every call: a
        // "held" evaluation goes stale only if the caller
        // caches the Vec — the proxy never does.
        let root = tree();
        assert_eq!(evaluate_filter(&root, &CollectionFilter::Children).len(), 3);
        let c = Node::element("i");
        append_child(&root, c).unwrap();
        let after = evaluate_filter(&root, &CollectionFilter::Children);
        assert_eq!(after.len(), 4);
        assert_eq!(after[3].borrow().tag_name(), Some("i"));
        // ElementChildren skips the text node.
        assert_eq!(
            evaluate_filter(&root, &CollectionFilter::ElementChildren).len(),
            3
        );
    }

    #[test]
    fn held_rows_follow_insert_row() {
        // The M157 demo, at the filter level: `table.rows`
        // re-read after a mutation sees the new row.
        let table = Node::element("table");
        let tbody = Node::element("tbody");
        append_child(&table, tbody.clone()).unwrap();
        let tr = Node::element("tr");
        append_child(&tbody, tr.clone()).unwrap();
        assert_eq!(evaluate_filter(&table, &CollectionFilter::TableRows).len(), 1);
        let tr2 = Node::element("tr");
        append_child(&tbody, tr2).unwrap();
        assert_eq!(evaluate_filter(&table, &CollectionFilter::TableRows).len(), 2);
        // Section rows are scoped to the section.
        assert_eq!(
            evaluate_filter(&tbody, &CollectionFilter::SectionRows).len(),
            2
        );
        let td = Node::element("td");
        append_child(&tr, td).unwrap();
        assert_eq!(evaluate_filter(&tr, &CollectionFilter::RowCells).len(), 1);
    }

    #[test]
    fn cache_key_is_per_node_and_accessor() {
        // The §7 risk: a cache keyed by node alone would make
        // `el.children` and `el.childNodes` the same object.
        let root = tree();
        let k_children = collection_cache_key("children", &root);
        let k_child_nodes = collection_cache_key("childNodes", &root);
        let k_rows = collection_cache_key("rows", &root);
        assert_ne!(k_children, k_child_nodes);
        assert_ne!(k_children, k_rows);
        // Same (node, accessor) → same key.
        assert_eq!(k_children, collection_cache_key("children", &root));
        // A different node → a different key.
        let other = Node::element("div");
        assert_ne!(k_children, collection_cache_key("children", &other));
    }

    #[test]
    fn item_out_of_range_is_null() {
        // `coerce_item_index` returns `None` exactly when
        // `item()` must return null.
        assert_eq!(coerce_item_index(0.0), Some(0));
        assert_eq!(coerce_item_index(1.9), Some(1));
        assert_eq!(coerce_item_index(f64::NAN), Some(0));
        assert_eq!(coerce_item_index(-1.0), None);
        assert_eq!(coerce_item_index(f64::INFINITY), None);
        assert_eq!(coerce_item_index(f64::NEG_INFINITY), None);
        // Wraps mod 2^32 (Chrome-faithful unsigned long).
        assert_eq!(coerce_item_index(4294967296.0), Some(0));
        assert_eq!(coerce_item_index(4294967297.0), Some(1));
    }

    #[test]
    fn named_item_by_id_then_name() {
        let root = tree();
        let nodes = evaluate_filter(&root, &CollectionFilter::ElementChildren);
        // By id.
        assert_eq!(
            named_item(&nodes, "a").unwrap().borrow().get_attribute("id"),
            Some("a")
        );
        assert!(named_item(&nodes, "tidak-ada").is_none());
        // `name` matches when no id does — and id wins when
        // both exist on different elements.
        let named = Node::element("input");
        named.borrow_mut().set_attribute("name", "field");
        append_child(&root, named).unwrap();
        let nodes = evaluate_filter(&root, &CollectionFilter::ElementChildren);
        assert_eq!(
            named_item(&nodes, "field")
                .unwrap()
                .borrow()
                .tag_name(),
            Some("input")
        );
        let both = Node::element("input");
        both.borrow_mut().set_attribute("id", "field");
        both.borrow_mut().set_attribute("name", "other");
        append_child(&root, both).unwrap();
        let nodes = evaluate_filter(&root, &CollectionFilter::ElementChildren);
        // "field" as an id (the later element) beats "field"
        // as a name (the earlier one).
        assert_eq!(
            named_item(&nodes, "field")
                .unwrap()
                .borrow()
                .get_attribute("id"),
            Some("field")
        );
        assert_eq!(
            named_item(&nodes, "other")
                .unwrap()
                .borrow()
                .get_attribute("name"),
            Some("other")
        );
    }

    #[test]
    fn kind_iterability() {
        // The kind decides `is_html_collection` (and hence
        // `namedItem`); iterability itself follows WebIDL
        // §3.7.9 step 1.1 for BOTH kinds (every indexed
        // property getter gets `@@iterator`) — the M158
        // "HTMLCollection is not iterable" reading was wrong,
        // corrected by the M158 follow-up. `select.options`
        // is iterable by the same rule, not by exception.
        assert!(CollectionKind::NodeList != CollectionKind::HtmlCollection);
        assert!(CollectionKind::NodeList.is_html_collection() == false);
        assert!(CollectionKind::HtmlCollection.is_html_collection());
    }

    #[test]
    fn query_selector_all_stays_static() {
        // The Static filter ignores later mutations — the
        // snapshot a querySelectorAll call took is frozen.
        let root = tree();
        let snap = evaluate_filter(&root, &CollectionFilter::ElementChildren);
        let filter = CollectionFilter::Static(snap);
        let c = Node::element("i");
        append_child(&root, c).unwrap();
        assert_eq!(evaluate_filter(&root, &filter).len(), 2);
        assert_eq!(
            evaluate_filter(&root, &CollectionFilter::ElementChildren).len(),
            3
        );
    }

    #[test]
    fn get_elements_by_tag_name_live() {
        let root = tree();
        let filter = CollectionFilter::ByTagName("span".to_string());
        assert_eq!(evaluate_filter(&root, &filter).len(), 2);
        // The root itself never matches, even when its own tag
        // is the query (the Node method's rule).
        let by_div = CollectionFilter::ByTagName("div".to_string());
        assert!(evaluate_filter(&root, &by_div).is_empty());
        let s = Node::element("span");
        append_child(&root, s).unwrap();
        assert_eq!(evaluate_filter(&root, &filter).len(), 3);
        // `*` matches every element descendant (the root
        // itself is excluded by the filter).
        let star = CollectionFilter::ByTagName("*".to_string());
        assert_eq!(evaluate_filter(&root, &star).len(), 3);
    }

    #[test]
    fn get_elements_by_class_name_live() {
        let root = tree();
        let a = &evaluate_filter(&root, &CollectionFilter::ElementChildren)[0];
        a.borrow_mut().set_attribute("class", "hot cold");
        let filter = CollectionFilter::ByClassName(vec!["hot".to_string()]);
        assert_eq!(evaluate_filter(&root, &filter).len(), 1);
        let b = Node::element("em");
        b.borrow_mut().set_attribute("class", "hot");
        append_child(&root, b).unwrap();
        assert_eq!(evaluate_filter(&root, &filter).len(), 2);
        // All classes must match (AND, like the method).
        let both = CollectionFilter::ByClassName(vec!["hot".to_string(), "cold".to_string()]);
        assert_eq!(evaluate_filter(&root, &both).len(), 1);
    }

    #[test]
    fn options_follow_append() {
        let select = Node::element("select");
        let o1 = Node::element("option");
        append_child(&select, o1).unwrap();
        assert_eq!(evaluate_filter(&select, &CollectionFilter::Options).len(), 1);
        let o2 = Node::element("option");
        append_child(&select, o2).unwrap();
        assert_eq!(evaluate_filter(&select, &CollectionFilter::Options).len(), 2);
        // Options inside an optgroup count too.
        let group = Node::element("optgroup");
        let o3 = Node::element("option");
        append_child(&group, o3).unwrap();
        append_child(&select, group).unwrap();
        assert_eq!(evaluate_filter(&select, &CollectionFilter::Options).len(), 3);
    }

    // -- JS-level iterability tests (M158 follow-up §2.5) --
    // The harness mirrors runtime.rs tests: a real BoaRuntime
    // over a parsed document, `var` throughout (one realm —
    // the M133/M134/M151 duplicate-`const` trap).

    #[cfg(feature = "js")]
    fn runtime_for(html: &str) -> crate::runtime::BoaRuntime {
        crate::runtime::BoaRuntime::new(&veyra_html::parse_document(html).document)
            .expect("runtime creation")
    }

    #[cfg(feature = "js")]
    fn eval_bool(rt: &mut crate::runtime::BoaRuntime, src: &str) -> bool {
        match rt.eval(src, "test").expect("eval succeeds") {
            crate::runtime::JsValue::Bool(b) => b,
            other => panic!("expected a boolean from {src:?}, got {other:?}"),
        }
    }

    #[cfg(feature = "js")]
    const ITER_FIXTURE: &str = "<html><head></head><body><div id=\"host\"><span id=\"a\"></span><span id=\"b\"></span></div><table id=\"t\"><tr id=\"r1\"><td>x</td></tr><tr id=\"r2\"><td>y</td></tr></table></body></html>";

    #[test]
    #[cfg(feature = "js")]
    fn html_collection_is_iterable() {
        // WebIDL §3.7.9 step 1.1: `item` is an indexed
        // property getter, so HTMLCollection gets `@@iterator`
        // with no `iterable<>` declaration.
        let mut rt = runtime_for(ITER_FIXTURE);
        assert!(eval_bool(
            &mut rt,
            "typeof document.getElementById('host').children[Symbol.iterator] === 'function'"
        ));
        assert!(eval_bool(
            &mut rt,
            "[...document.getElementById('host').children].map(function(e) { return e.id; }).join(',') === 'a,b'"
        ));
        assert!(eval_bool(
            &mut rt,
            "[...document.getElementsByTagName('span')].length === 2"
        ));
        assert!(eval_bool(
            &mut rt,
            "var n = 0; for (var r of document.getElementById('t').rows) { n++; } n === 2"
        ));
        // NodeList stays iterable too.
        assert!(eval_bool(
            &mut rt,
            "[...document.getElementById('host').childNodes].length === 2"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn html_collection_iterator_is_live() {
        // The iterator re-runs the filter on every `next()`:
        // an element appended after the iterator is created
        // is visible to the next call (same shape as the
        // M158 NodeList live re-read).
        let mut rt = runtime_for(ITER_FIXTURE);
        assert!(eval_bool(
            &mut rt,
            "var host = document.getElementById('host'); \
             var it = host.children[Symbol.iterator](); \
             var first = it.next().value.id; \
             var em = document.createElement('em'); em.id = 'c'; host.appendChild(em); \
             var second = it.next().value.id; \
             var third = it.next().value.id; \
             var done = it.next().done; \
             [first, second, third, done].join(',') === 'a,b,c,true'"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn html_collection_has_no_value_iterator_methods() {
        // WebIDL §3.7.9 step 1.2: `entries` / `keys` /
        // `values` / `forEach` come only with a value-iterator
        // declaration — HTMLCollection declares none.
        let mut rt = runtime_for(ITER_FIXTURE);
        assert!(eval_bool(
            &mut rt,
            "var c = document.getElementById('host').children; \
             c.values === undefined && c.keys === undefined && \
             c.entries === undefined && c.forEach === undefined"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn node_list_has_value_iterator_methods() {
        // `NodeList` declares `iterable<Node>` (a value
        // iterator), so step 1.2 applies: `values` / `keys` /
        // `entries` / `forEach` all exist and are live.
        let mut rt = runtime_for(ITER_FIXTURE);
        assert!(eval_bool(
            &mut rt,
            "typeof document.getElementById('host').childNodes.values === 'function'"
        ));
        assert!(eval_bool(
            &mut rt,
            "[...document.getElementById('host').childNodes.values()].length === 2"
        ));
        assert!(eval_bool(
            &mut rt,
            "[...document.getElementById('host').childNodes.keys()].join(',') === '0,1'"
        ));
        assert!(eval_bool(
            &mut rt,
            "var e = document.getElementById('host').childNodes.entries().next().value; e[0] === 0 && e[1].id === 'a'"
        ));
        assert!(eval_bool(
            &mut rt,
            "var seen = []; document.getElementById('host').childNodes.forEach(function(n, i, coll) { seen.push(i + ':' + n.id + ':' + (coll === document.getElementById('host').childNodes)); }); seen.join(',') === '0:a:true,1:b:true'"
        ));
    }

    // -- M162: `document.forms` / `form.elements` / `RadioNodeList` at JS level --

    #[cfg(feature = "js")]
    const FORMS_FIXTURE: &str = "<html><head></head><body>\
      <form id=\"f1\" name=\"satu\">\
      <fieldset id=\"fs\"><input id=\"a\" type=\"text\" name=\"a\"></fieldset>\
      <input id=\"ph\" type=\"text\" name=\"ph\" placeholder=\"ketik\">\
      <input id=\"r1\" type=\"radio\" name=\"warna\" value=\"merah\" checked>\
      <input id=\"r2\" type=\"radio\" name=\"warna\" value=\"biru\">\
      <input id=\"img\" type=\"image\" name=\"pic\">\
      <output id=\"o\" name=\"hasil\">42</output>\
      </form>\
      <form id=\"f2\" name=\"dua\"><input id=\"b\" type=\"text\" name=\"b\"></form>\
      <input id=\"luar\" type=\"text\" name=\"luar\" form=\"f1\">\
      </body></html>";

    #[test]
    #[cfg(feature = "js")]
    fn document_forms_is_live_and_same_object() {
        let mut rt = runtime_for(FORMS_FIXTURE);
        assert!(eval_bool(
            &mut rt,
            "document.forms === document.forms && document.forms.length === 2"
        ));
        assert!(eval_bool(
            &mut rt,
            "document.forms[0].id === 'f1' && document.forms[1].id === 'f2'"
        ));
        // Liveness: append a form → 3, remove it → 2.
        assert!(eval_bool(
            &mut rt,
            "var f = document.createElement('form'); f.id = 'f3'; document.body.appendChild(f); \
             var n1 = document.forms.length; document.body.removeChild(f); \
             var n2 = document.forms.length; n1 === 3 && n2 === 2"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn form_elements_and_named_getter() {
        let mut rt = runtime_for(FORMS_FIXTURE);
        // `elements`: fieldset + text + radios + output +
        // the outside control (form="f1"); the image input
        // is excluded. SameObject, live length, index getter.
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); \
             f.elements === f.elements && f.length === f.elements.length && f.length === 7"
        ));
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); \
             f[0].id === 'fs' && f.elements[0].id === 'fs' && f[0] === f.elements[0]"
        ));
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); \
             f.elements.namedItem('luar') !== null && f.elements.namedItem('luar').id === 'luar'"
        ));
        // Named getter: one name → the element; the shared
        // radio name → a RadioNodeList with .value.
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); f['a'].id === 'a'"
        ));
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); \
             var w = f['warna']; w.length === 2 && w.value === 'merah' && \
             typeof w.values === 'function' && w instanceof RadioNodeList && w instanceof NodeList"
        ));
        // The .value setter checks the matching radio.
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); var w = f['warna']; w.value = 'biru'; \
             w.value === 'biru' && document.getElementById('r2').checked === true && \
             document.getElementById('r1').checked === false"
        ));
        // `form.elements` is an HTMLFormControlsCollection.
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); \
             f.elements instanceof HTMLFormControlsCollection && f.elements instanceof HTMLCollection"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn input_reflections_and_form_owner() {
        let mut rt = runtime_for(FORMS_FIXTURE);
        // Reflections assert via the ATTRIBUTE side (the
        // M162 §3 vacuous-pass trap: reading the property
        // back proves nothing on an own-property fallback).
        assert!(eval_bool(
            &mut rt,
            "var i = document.getElementById('a'); i.name = 'baru'; \
             i.getAttribute('name') === 'baru'"
        ));
        assert!(eval_bool(
            &mut rt,
            "var i = document.getElementById('ph'); i.placeholder = 'isi'; \
             i.getAttribute('placeholder') === 'isi'"
        ));
        assert!(eval_bool(
            &mut rt,
            "var i = document.getElementById('a'); i.form === document.getElementById('f1')"
        ));
        assert!(eval_bool(
            &mut rt,
            "var o = document.getElementById('luar'); o.form === document.getElementById('f1')"
        ));
        assert!(eval_bool(
            &mut rt,
            "var f = document.getElementById('f1'); f.name = 'ganti'; \
             f.getAttribute('name') === 'ganti'"
        ));
        assert!(eval_bool(
            &mut rt,
            "var o = document.getElementById('o'); o.form === document.getElementById('f1') && \
             (function() { o.name = 'x'; return o.getAttribute('name') === 'x'; })()"
        ));
    }

    #[test]
    fn labels_follow_append() {
        // `.labels` re-reads: a label appended after the
        // first evaluation joins the collection.
        let root = Node::element("div");
        let input = Node::element("input");
        input.borrow_mut().set_attribute("id", "x");
        append_child(&root, input.clone()).unwrap();
        assert!(evaluate_filter(&input, &CollectionFilter::Labels).is_empty());
        let label = Node::element("label");
        label.borrow_mut().set_attribute("for", "x");
        append_child(&root, label).unwrap();
        assert_eq!(evaluate_filter(&input, &CollectionFilter::Labels).len(), 1);
    }

    // -- M162: `form.elements` / `RadioNodeList` filters --

    fn form_doc() -> (NodeRef, NodeRef) {
        // A parsed document: form f1 with a fieldset, a
        // text input, an image input, an output, an object,
        // and a control OUTSIDE the form with form="f1".
        let doc = veyra_html::parse_document(
            "<html><body><form id=\"f1\">\
             <fieldset id=\"fs\"><input id=\"a\" type=\"text\" name=\"a\"></fieldset>\
             <input id=\"img\" type=\"image\" name=\"pic\">\
             <output id=\"o\" name=\"out\">x</output>\
             <object id=\"ob\" name=\"obj\"></object>\
             </form>\
             <input id=\"out\" type=\"text\" name=\"luar\" form=\"f1\">\
             <form id=\"f2\"><input id=\"b\" type=\"text\" name=\"b\"></form>\
             </body></html>",
        )
        .document;
        let f1 = veyra_dom::get_element_by_id(&doc.root, "f1").unwrap();
        (doc.root, f1)
    }

    #[test]
    fn form_elements_filter() {
        let (_root, f1) = form_doc();
        let els = evaluate_filter(&f1, &CollectionFilter::FormElements);
        let tags: Vec<String> = els
            .iter()
            .map(|n| n.borrow().tag_name_lower().unwrap())
            .collect();
        // fieldset + text input + output + object + the
        // OUTSIDE control (form="f1"); the image input is
        // excluded; f2's input is excluded.
        assert_eq!(tags, vec!["fieldset", "input", "output", "object", "input"]);
        assert_eq!(
            els[4].borrow().get_attribute("id"),
            Some("out"),
            "the form='f1' control outside the form joins elements"
        );
        // Live: appending a control INSIDE the form joins
        // the next evaluation (a formless sibling would NOT
        // — no form owner — see the form.rs owner tests).
        let extra = Node::element("input");
        extra.borrow_mut().set_attribute("name", "baru");
        veyra_dom::append_child(&f1, extra).unwrap();
        assert_eq!(
            evaluate_filter(&f1, &CollectionFilter::FormElements).len(),
            6
        );
    }

    #[test]
    fn form_controls_named_filter_follows_rename() {
        let (_root, f1) = form_doc();
        // A name-only input (no `id` — the fixture's #a has
        // id="a" too, so it would keep matching "a" by id).
        let solo = Node::element("input");
        solo.borrow_mut().set_attribute("name", "solo");
        veyra_dom::append_child(&f1, solo.clone()).unwrap();
        let filter = CollectionFilter::FormControlsNamed("solo".to_string());
        let found = evaluate_filter(&f1, &filter);
        assert_eq!(found.len(), 1);
        assert!(Rc::ptr_eq(&found[0], &solo));
        // A rename changes membership (live view, not a
        // snapshot): "solo" empties, "lain" gains the node.
        solo.borrow_mut().set_attribute("name", "lain");
        assert!(evaluate_filter(&f1, &filter).is_empty());
        assert_eq!(
            evaluate_filter(&f1, &CollectionFilter::FormControlsNamed("lain".to_string())).len(),
            1
        );
    }

    #[test]
    fn collection_named_lookup_multi() {
        let (_root, f1) = form_doc();
        let nodes = evaluate_filter(&f1, &CollectionFilter::FormElements);
        // One match → Single.
        assert!(matches!(
            collection_named_lookup(&nodes, CollectionKind::HtmlFormControlsCollection, "a"),
            Some(CollectionNamedLookup::Single(_))
        ));
        // No match → None; the empty name never matches.
        assert!(collection_named_lookup(
            &nodes,
            CollectionKind::HtmlFormControlsCollection,
            "tidak-ada"
        )
        .is_none());
        assert!(collection_named_lookup(
            &nodes,
            CollectionKind::HtmlFormControlsCollection,
            ""
        )
        .is_none());
        // Two radios sharing a name → Multiple.
        let r1 = Node::element("input");
        r1.borrow_mut().set_attribute("type", "radio");
        r1.borrow_mut().set_attribute("name", "warna");
        let r2 = Node::element("input");
        r2.borrow_mut().set_attribute("type", "radio");
        r2.borrow_mut().set_attribute("name", "warna");
        veyra_dom::append_child(&f1, r1).unwrap();
        veyra_dom::append_child(&f1, r2).unwrap();
        let nodes = evaluate_filter(&f1, &CollectionFilter::FormElements);
        assert!(matches!(
            collection_named_lookup(&nodes, CollectionKind::HtmlFormControlsCollection, "warna"),
            Some(CollectionNamedLookup::Multiple(_))
        ));
        // A plain HTMLCollection never yields Multiple.
        assert!(matches!(
            collection_named_lookup(&nodes, CollectionKind::HtmlCollection, "warna"),
            Some(CollectionNamedLookup::Single(_))
        ));
        // The new kinds keep their iterator classes:
        // RadioNodeList is a NodeList (value-iterator
        // methods), FormControlsCollection is an
        // HTMLCollection (namedItem, no value-iterator).
        assert!(CollectionKind::RadioNodeList.is_node_list());
        assert!(!CollectionKind::RadioNodeList.is_html_collection());
        assert!(CollectionKind::HtmlFormControlsCollection.is_html_collection());
        assert!(!CollectionKind::HtmlFormControlsCollection.is_node_list());
    }
}
