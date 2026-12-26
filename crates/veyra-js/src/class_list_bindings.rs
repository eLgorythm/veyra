//! `Element.classList` (M132): a live `DOMTokenList`-like
//! object, one per element.
//!
//! Mechanism (the M95 `Element.style` cached-proxy precedent):
//! a `JsProxy` with the same six traps as the M49 storage proxy
//! (`bindings.rs`, `build_storage_proxy`), trap data =
//! `HostState` + the element's `NodeRef`, and every trap /
//! method re-reads the element's `class` attribute at call
//! time (tokenize → operate → write back), so the object is
//! live even if the attribute is set directly via
//! `setAttribute` / `className` / `removeAttribute`. No
//! cross-tab leak: per-tab runtimes, no statics (M41/M42
//! rule); the proxy is cached per element in `__veyra_refs`,
//! keyed by the node's address.
//!
//! The target carries the trap data plus the methods and the
//! two accessors as its own properties (per element, closing
//! over the node — the shared proto cannot, it serves every
//! element, and Boa 0.22.0 exposes no public proxy-target
//! accessor a shared-proto method could use to recover the
//! node from `this`): `length` (getter only) + `value`
//! (getter + setter) + `item` / `contains` / `add` /
//! `remove` / `toggle` / `replace` / `toString` /
//! `@@iterator`. That keeps method identity
//! (`el.classList.add === el.classList.add`) and the correct
//! strict-mode behaviour for `length` (a getter-only accessor
//! throws on assignment, like the real thing). The target's
//! own properties are all configurable, so the traps may
//! report them absent from `ownKeys` /
//! `getOwnPropertyDescriptor` without violating a proxy
//! invariant (the target stays extensible, no
//! non-configurable own properties — the M49 comment's rule).
//! Consequence, recorded honestly: `a.classList.add ===
//! b.classList.add` is FALSE (per-element closures), unlike
//! Chrome where the methods live on `DOMTokenList.prototype`.
//! Same-object identity (`el.classList === el.classList`,
//! `el.classList.add === el.classList.add`) holds.
//!
//! Spec: DOM Standard §7.1 (`DOMTokenList`), read live
//! 2026-11-23 (crawled 10:47 UTC) — citations in the eval
//! doc §2.3. The proven rules:
//! - The token set is the `class` attribute parsed as an
//!   ordered set (ASCII-whitespace split, dedup, first-seen
//!   order); the attribute is the source of truth, read
//!   fresh on every call.
//! - Update steps: if the attribute is absent AND the set is
//!   empty, do nothing (no attribute is created); otherwise
//!   set the attribute to the ordered-set serializer of the
//!   set — the concatenation of the set using U+0020 SPACE
//!   (DOM §1.2). A mutation RE-SERIALIZES the whole
//!   attribute, normalizing whitespace: `class="a  b"` +
//!   `add('c')` → `class="a b c"` (gate check 14 pins this).
//! - Serialize steps (`value` getter, `toString()`): the
//!   attribute value VERBATIM, not the re-serialized set.
//! - Validation: empty token → `SyntaxError`; token
//!   containing ASCII whitespace → `InvalidCharacterError`
//!   (the plan's §2.3 says SyntaxError for both — the live
//!   standard distinguishes; see eval §5). `contains`
//!   does NOT validate (its formal steps are a bare
//!   existence check): `contains('')` / `contains('a b')`
//!   are false, never a throw.
//! - `add`/`remove` validate ALL arguments before mutating
//!   anything (atomic: `add('x', '')` throws and adds
//!   nothing); `replace` returns false + no change when the
//!   old token is absent, and uses the Infra ordered-set
//!   replace when present (first instance of either token
//!   becomes `new`, the other instance is removed — so
//!   `new` ends up at `min(index(old), index(new))`).
//! - `toggle` runs the update steps only when it actually
//!   changes the set (spec note, web-compat); same for
//!   `replace`.
//!
//! Deliberate deviations / Tier 1 cuts, recorded here:
//! - No `entries()`/`keys()`/`values()`/`forEach()` (Tier 2,
//!   plan §2.1). `@@iterator` (values) IS Tier 1.
//! - No `supports()` (the `class` attribute defines no
//!   supported tokens, so it would throw `TypeError` —
//!   out of scope).
//! - `Object.keys(list)` returns only the numeric indices
//!   (the style precedent) and
//!   `Object.getOwnPropertyDescriptor(list, 'length')`
//!   reports absent (same as style) — the methods live on
//!   the target, not on the proxy's own-key enumeration.
//! - A missing required argument is a `TypeError` (style's
//!   `item()` precedent); `add()`/`remove()` with zero args
//!   are no-ops (spec). `contains()` with no argument is a
//!   `TypeError` here, not `false` — the `arg_string`
//!   convention would give `""`, but the required-argument
//!   rule is the WebIDL shape.
//! - The iterator re-reads the tokens on every `next()`
//!   (live, like the WebIDL iterable reading through the
//!   indexed getter) instead of snapshotting at creation
//!   like the `URLSearchParams` / `FormData` iterators.
//! - Assigning an unknown property creates an expando on
//!   the target (Chrome parity); assigning a canonical
//!   index is a silent no-op (style parity).
//! - `className`-setter writes do NOT record a
//!   `MutationEvent` (pre-existing gap, follow-up — the
//!   classList mutations DO record, like `setAttribute`).

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{
    builtins::{JsArray, JsProxy},
    ObjectInitializer,
};
use boa_engine::property::PropertyKey;
use boa_engine::symbol::JsSymbol;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::NodeRef;

use crate::bindings::{
    arg_string, define_accessor, define_data, get_from_refs, js_bool, js_str, mark_mutated,
    native_fn, record_dom_mutation, set_method, store_in_refs, syntax_error, throw_named,
    type_error,
};
use crate::observer::MutationEvent;
use crate::runtime::HostState;

/// Trap data for one classList proxy: the shared `HostState` +
/// the element. The empty `Trace` is sound on the same
/// justification as `StyleTrapData` (`style_bindings.rs`):
/// `HostState` holds no GC-managed pointer that is not
/// reachable from the realm's own roots, the `NodeRef` is
/// plain Rust data (an `Rc`, not a Boa value), and the data
/// lives exactly as long as its realm.
pub(crate) struct ClassListTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub node: NodeRef,
    /// M241: the reflected attribute ("class" for classList,
    /// "rel" for relList) — one DOMTokenList mechanism.
    pub attr: &'static str,
}

unsafe impl Trace for ClassListTrapData {
    custom_trace!(this, _mark, {});
}

impl Finalize for ClassListTrapData {}

impl boa_engine::JsData for ClassListTrapData {}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/// The element's current tokens: the `class` attribute split
/// on ASCII whitespace, empties dropped, deduped preserving
/// first-seen order (the DOM ordered set). Absent attribute
/// → empty.
fn tokens_of(node: &NodeRef, attr_name: &str) -> Vec<String> {
    let borrowed = node.borrow();
    let Some(attr) = borrowed.get_attribute(attr_name) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for tok in attr.split_ascii_whitespace() {
        if !out.iter().any(|t| t == tok) {
            out.push(tok.to_string());
        }
    }
    out
}

/// The ordered set serializer (DOM §1.2): the concatenation
/// of the set using U+0020 SPACE.
fn serialize_tokens(tokens: &[String]) -> String {
    tokens.join(" ")
}

/// The error a token fails validation with (DOM §7.1 method
/// steps): empty → `SyntaxError`, ASCII whitespace →
/// `InvalidCharacterError`; `None` when the token is valid.
/// Pure, so the names are unit-testable without a Boa
/// `Context`.
fn token_error_kind(token: &str) -> Option<&'static str> {
    if token.is_empty() {
        return Some("SyntaxError");
    }
    if token.chars().any(|c| c.is_ascii_whitespace()) {
        return Some("InvalidCharacterError");
    }
    None
}

/// Validate one token, throwing the spec error.
fn validate_token(ctx: &mut Context, token: &str) -> Result<(), BoaError> {
    match token_error_kind(token) {
        None => Ok(()),
        Some("SyntaxError") => Err(syntax_error("The token provided must not be empty.")),
        Some(_) => Err(throw_named(
            ctx,
            "InvalidCharacterError",
            "The token provided contains ASCII whitespace.",
        )),
    }
}

/// Replace within an ordered set (Infra, "replace within an
/// ordered set"): if the set contains `old` or `new`, replace
/// the first instance of either with `new` and remove all
/// other instances. The caller guarantees `old` is present
/// (the DOM `replace` steps return false first when it is
/// absent), so `new` ends up at `min(index(old),
/// index(new))` — in place when `new` is absent, deduped
/// when `new` is already present.
fn replace_in_ordered_set(tokens: &mut Vec<String>, old: &str, new: &str) {
    let Some(first) = tokens.iter().position(|t| t == old || t == new) else {
        return;
    };
    tokens[first] = new.to_string();
    let mut i = 0;
    while i < tokens.len() {
        if i != first && (tokens[i] == old || tokens[i] == new) {
            tokens.remove(i);
        } else {
            i += 1;
        }
    }
}

/// Run the DOM update steps for a mutated token set: if the
/// `class` attribute is absent AND the set is empty, do
/// nothing (no attribute is created); otherwise write the
/// serialized set via `set_attribute` + `mark_mutated` + an
/// Attributes `MutationEvent` (name `"class"`, like
/// `setAttribute`) — skipped entirely when the serialized
/// value did not change.
fn write_tokens(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    attr: &'static str,
    tokens: &[String],
) {
    let old = node.borrow().get_attribute(attr).map(|v| v.to_string());
    if old.is_none() && tokens.is_empty() {
        return;
    }
    let new_value = serialize_tokens(tokens);
    if old.as_deref() == Some(new_value.as_str()) {
        return;
    }
    node.borrow_mut().set_attribute(attr, &new_value);
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: node.clone(),
            name: attr.to_string(),
            old_value: old,
        },
    );
}

/// Set the `class` attribute to a raw value (the `value`
/// setter: "set an attribute value", no tokenization). Same
/// no-op-when-unchanged rule as `write_tokens`.
fn write_attribute_raw(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    attr: &'static str,
    value: &str,
) {
    let old = node.borrow().get_attribute(attr).map(|v| v.to_string());
    if old.as_deref() == Some(value) {
        return;
    }
    node.borrow_mut().set_attribute(attr, value);
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: node.clone(),
            name: attr.to_string(),
            old_value: old,
        },
    );
}

/// A trap key as its canonical string form. Boa's
/// `to_property_key` turns canonical numeric strings into
/// `PropertyKey::Index` (`"1"` → `Index(1)`), so a trap that
/// only matches `PropertyKey::String` NEVER sees an index key
/// — `list[1]` would fall through to the target and read
/// `undefined` (the M95 `style[1]` lesson). Symbols have no
/// string form and return `None`.
fn trap_key_string(pkey: &PropertyKey) -> Option<String> {
    match pkey {
        PropertyKey::String(name) => Some(name.to_std_string_lossy()),
        PropertyKey::Index(idx) => Some(idx.get().to_string()),
        PropertyKey::Symbol(_) => None,
    }
}

/// A string key is a canonical array index (`"0"`, `"12"` —
/// not `"01"`, `"-1"`, `"1.5"`, `""`) when it round-trips
/// through `usize`.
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

// ---------------------------------------------------------------------------
// The proxy
// ---------------------------------------------------------------------------

/// `Element.classList` for one element: the cached proxy from
/// `__veyra_refs` (keyed by the node's address — the cache
/// holds the proxy, the proxy holds the node, so the address
/// cannot be reused while the entry lives), or a fresh one.
pub(crate) fn element_class_list(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    element_token_list(state, node, ctx, "class")
}

/// M241: the same live DOMTokenList over another reflected
/// attribute (`rel` for `form.relList` / `anchor.relList`).
pub(crate) fn element_token_list(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    attr: &'static str,
) -> Result<BoaValue, BoaError> {
    let key = format!("__token_list_{attr}_{:p}", Rc::as_ptr(node));
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proxy = build_class_list_proxy(state, node, ctx, attr)?;
    store_in_refs(state, &key, BoaValue::from(proxy.clone()), ctx);
    Ok(BoaValue::from(proxy))
}

/// The shared DOMTokenList prototype (M242: also the
/// `DOMTokenList.prototype` interface object target).
pub(crate) fn token_list_proto(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> JsObject {
    match get_from_refs(state, "__element_class_list_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(p) => p,
        None => {
            let p = ObjectInitializer::new(ctx).build();
            // M194 (issue 109): [object DOMTokenList].
            crate::bindings::set_to_string_tag(&p, "DOMTokenList", ctx);
            store_in_refs(
                state,
                "__element_class_list_proto",
                BoaValue::from(p.clone()),
                ctx,
            );
            p
        }
    }
}

/// Build one classList proxy: the shared (empty) proto from
/// `__veyra_refs`, a target carrying the trap data + the
/// methods and two accessors as own properties (each closing
/// over this element's node), and the six traps.
fn build_class_list_proxy(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    attr: &'static str,
) -> Result<JsObject, BoaError> {
    let proto = token_list_proto(state, ctx);
    let target = ObjectInitializer::with_native_data_and_proto(
        ClassListTrapData {
            state: state.clone(),
            node: node.clone(),
            attr,
        },
        proto,
        ctx,
    )
    .build();
    install_class_list_members(&target, ctx, state, node, attr)?;
    let proxy = JsProxy::builder(target)
        .get(class_list_trap_get)
        .set(class_list_trap_set)
        .delete_property(class_list_trap_delete)
        .own_keys(class_list_trap_own_keys)
        .get_own_property_descriptor(class_list_trap_get_own_property_descriptor)
        .has(class_list_trap_has)
        .build(ctx)?;
    Ok(JsObject::from(proxy))
}

/// The methods + two accessors on the target, each closing
/// over this element's node (the shared proto cannot — it
/// serves every element). The closures capture a plain-Rust
/// `NodeRef` (`Rc`, not a Boa value), so the `NativeFunction`
/// safety justification is the same as `make_native`'s:
/// nothing the GC could collect is captured, and the node is
/// kept alive by the `Rc` itself for exactly as long as the
/// target lives.
fn install_class_list_members(
    target: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    attr: &'static str,
) -> Result<(), BoaError> {
    // `length` — getter only (a getter-only accessor throws on
    // assignment in strict mode, like the real thing).
    let node_len = node.clone();
    let get = native_fn(ctx, "get length", 0, state, move |_this, _args, _state, _ctx| {
        Ok(BoaValue::from(tokens_of(&node_len, attr).len() as f64))
    });
    define_accessor(target, "length", Some(get), None, ctx)
        .map_err(|e| type_error(e.to_string()))?;

    // `value` — getter returns the attribute verbatim
    // (serialize steps); setter sets the attribute raw.
    let node_val = node.clone();
    let get = native_fn(ctx, "get value", 0, state, move |_this, _args, _state, _ctx| {
        let value = node_val
            .borrow()
            .get_attribute(attr)
            .unwrap_or("")
            .to_string();
        Ok(js_str(&value))
    });
    let node_val_set = node.clone();
    let set = native_fn(
        ctx,
        "set value",
        1,
        state,
        move |_this, args, state, ctx| {
            let value = arg_string(args, 0, ctx)?;
            write_attribute_raw(state, &node_val_set, ctx, attr, &value);
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(target, "value", Some(get), Some(set), ctx)
        .map_err(|e| type_error(e.to_string()))?;

    // `item(index)` — out of range (incl. negative) → null.
    // WebIDL `unsigned long`: NaN → 0, fractions truncate,
    // values wrap mod 2^32; non-finite / negative → null.
    let node_item = node.clone();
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
            let n = match args[0].to_number(ctx) {
                Ok(n) if n.is_nan() => 0.0,
                Ok(n) => n,
                Err(_) => 0.0,
            };
            if !n.is_finite() || n < 0.0 {
                return Ok(BoaValue::null());
            }
            let idx = (n.trunc() as u64 % (1u64 << 32)) as usize;
            match tokens_of(&node_item, attr).get(idx) {
                Some(tok) => Ok(js_str(tok)),
                None => Ok(BoaValue::null()),
            }
        },
    );

    // `contains(token)` — NO validation (the formal steps are
    // a bare existence check): `contains('')` /
    // `contains('a b')` are false, never a throw.
    let node_contains = node.clone();
    set_method(
        target,
        ctx,
        state,
        "contains",
        1,
        move |_this, args, _state, ctx| {
            if args.is_empty() {
                return Err(type_error("contains() requires a token argument"));
            }
            let token = arg_string(args, 0, ctx)?;
            Ok(js_bool(tokens_of(&node_contains, attr).iter().any(|t| t == &token)))
        },
    );

    // `add(...tokens)` — validate ALL first (atomic: a single
    // invalid token throws before anything is appended), then
    // append each absent token, then one update-steps write.
    // Zero args is a no-op.
    let node_add = node.clone();
    set_method(
        target,
        ctx,
        state,
        "add",
        0,
        move |_this, args, state, ctx| {
            let mut tokens: Vec<String> = Vec::with_capacity(args.len());
            for arg in args {
                tokens.push(arg.to_string(ctx)?.to_std_string_lossy());
            }
            for token in &tokens {
                validate_token(ctx, token)?;
            }
            let mut current = tokens_of(&node_add, attr);
            for token in tokens {
                if !current.iter().any(|t| t == &token) {
                    current.push(token);
                }
            }
            write_tokens(state, &node_add, ctx, attr, &current);
            Ok(BoaValue::undefined())
        },
    );

    // `remove(...tokens)` — validate ALL first (same atomic
    // rule), then remove each, then one update-steps write.
    // Zero args is a no-op. Removing an absent token is a
    // no-op.
    let node_remove = node.clone();
    set_method(
        target,
        ctx,
        state,
        "remove",
        0,
        move |_this, args, state, ctx| {
            let mut tokens: Vec<String> = Vec::with_capacity(args.len());
            for arg in args {
                tokens.push(arg.to_string(ctx)?.to_std_string_lossy());
            }
            for token in &tokens {
                validate_token(ctx, token)?;
            }
            let mut current = tokens_of(&node_remove, attr);
            for token in &tokens {
                current.retain(|t| t != token);
            }
            write_tokens(state, &node_remove, ctx, attr, &current);
            Ok(BoaValue::undefined())
        },
    );

    // `toggle(token, force?)` — the update steps run only when
    // the set actually changes (spec note, web-compat).
    // Returns the present-after state.
    let node_toggle = node.clone();
    set_method(
        target,
        ctx,
        state,
        "toggle",
        1,
        move |_this, args, state, ctx| {
            if args.is_empty() {
                return Err(type_error("toggle() requires a token argument"));
            }
            let token = arg_string(args, 0, ctx)?;
            validate_token(ctx, &token)?;
            let force = match args.get(1) {
                None => None,
                Some(v) if v.is_undefined() => None,
                Some(v) => Some(v.to_boolean()),
            };
            let mut current = tokens_of(&node_toggle, attr);
            let present = current.iter().any(|t| t == &token);
            if present {
                if force.is_none() || force == Some(false) {
                    current.retain(|t| t != &token);
                    write_tokens(state, &node_toggle, ctx, attr, &current);
                    return Ok(js_bool(false));
                }
                return Ok(js_bool(true));
            }
            if force.is_none() || force == Some(true) {
                current.push(token);
                write_tokens(state, &node_toggle, ctx, attr, &current);
                return Ok(js_bool(true));
            }
            Ok(js_bool(false))
        },
    );

    // `replace(oldToken, newToken)` — false + no change when
    // the old token is absent (the Infra ordered-set replace
    // when present: `new` ends up at min(index(old),
    // index(new))).
    let node_replace = node.clone();
    set_method(
        target,
        ctx,
        state,
        "replace",
        2,
        move |_this, args, state, ctx| {
            if args.len() < 2 {
                return Err(type_error("replace() requires two token arguments"));
            }
            let old_token = arg_string(args, 0, ctx)?;
            let new_token = arg_string(args, 1, ctx)?;
            validate_token(ctx, &old_token)?;
            validate_token(ctx, &new_token)?;
            let mut current = tokens_of(&node_replace, attr);
            if !current.iter().any(|t| t == &old_token) {
                return Ok(js_bool(false));
            }
            replace_in_ordered_set(&mut current, &old_token, &new_token);
            write_tokens(state, &node_replace, ctx, attr, &current);
            Ok(js_bool(true))
        },
    );

    // `toString()` — the stringifier: the serialize steps,
    // i.e. the attribute verbatim.
    let node_tostring = node.clone();
    set_method(
        target,
        ctx,
        state,
        "toString",
        0,
        move |_this, _args, _state, _ctx| {
            let value = node_tostring
                .borrow()
                .get_attribute(attr)
                .unwrap_or("")
                .to_string();
            Ok(js_str(&value))
        },
    );

    // `@@iterator` — the values iterator (WebIDL
    // `iterable<DOMString>`), live: `next()` re-reads the
    // tokens on every call.
    let node_iter = node.clone();
    let iterator_fn = native_fn(
        ctx,
        "[Symbol.iterator]",
        0,
        state,
        move |_this, _args, state, ctx| {
            Ok(BoaValue::from(make_class_list_iterator(
                &node_iter, attr, ctx, state,
            )?))
        },
    );
    let _ = target.set(JsSymbol::iterator(), BoaValue::from(iterator_fn), false, ctx);

    // M246 `supports(token)`: DOM Standard — an attribute
    // with no supported tokens (class, part) throws
    // TypeError; `rel` answers from the link-type registry
    // subset the engine honors.
    set_method(
        target,
        ctx,
        state,
        "supports",
        1,
        move |_this, args, _state, ctx| {
            let token = arg_string(args, 0, ctx)?.to_ascii_lowercase();
            match attr {
                "rel" => Ok(BoaValue::from(matches!(
                    token.as_str(),
                    "alternate" | "author" | "bookmark" | "dns-prefetch" | "external"
                        | "help" | "icon" | "license" | "manifest" | "me" | "modulepreload"
                        | "next" | "nofollow" | "noopener" | "noreferrer" | "opener"
                        | "pingback" | "preconnect" | "prefetch" | "preload" | "prerender"
                        | "prev" | "search" | "stylesheet" | "tag"
                ))),
                _ => Err(type_error(format!(
                    "DOMTokenList.supports: no supported tokens for '{attr}'"
                ))),
            }
        },
    );
    Ok(())
}

/// Read the trap data off a trap's `target` argument
/// (`args[0]`): the target object + the shared `HostState` +
/// the element. Every trap starts here. Failing means the
/// proxy was built without its data — impossible through
/// `build_class_list_proxy`, so this is a `TypeError`, not a
/// silent fallback.
fn class_list_trap_data(
    args: &[BoaValue],
) -> Result<(JsObject, Rc<RefCell<HostState>>, NodeRef, &'static str), BoaError> {
    let Some(target) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error("classList proxy trap called without a target"));
    };
    let Some(data) = target.downcast_ref::<ClassListTrapData>() else {
        return Err(type_error("classList proxy target has no trap data"));
    };
    Ok((target.clone(), data.state.clone(), data.node.clone(), data.attr))
}

/// `get` trap: the target's own properties (methods,
/// `length`, `value`, `@@iterator`) win; then a canonical
/// index (the token at that index, `undefined` out of
/// range); anything else is `undefined`. Symbol keys fall
/// through to the target (`@@iterator` lives there).
fn class_list_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, node, attr) = class_list_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("classList proxy get trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return target.get(pkey, ctx);
        }
        if let Some(idx) = canonical_index(&key_str) {
            return match tokens_of(&node, attr).get(idx) {
                Some(tok) => Ok(js_str(tok)),
                None => Ok(BoaValue::undefined()),
            };
        }
        return Ok(BoaValue::undefined());
    }
    target.get(pkey, ctx)
}

/// `set` trap: the target's own properties forward to the
/// target (`value` writes, `length` has no setter, a method
/// name is shadowed); a canonical index is a silent no-op
/// (indexed properties are read-only); anything else
/// forwards to the target (an expando on the instance —
/// Chrome parity).
fn class_list_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, _node, _attr) = class_list_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("classList proxy set trap called without a key"));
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
    }
    let value = args.get(2).cloned().unwrap_or_default();
    let ok = target.set(pkey, value, false, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `deleteProperty` trap: the target's own properties
/// forward to the target; a canonical index is a silent
/// no-op (indexed properties are virtual); anything else
/// forwards to the target (expando deletion).
fn class_list_trap_delete(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, _node, _attr) = class_list_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "classList proxy delete trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if canonical_index(&key_str).is_some()
            && !target.has_property(JsString::from(key_str.as_str()), ctx)?
        {
            return Ok(BoaValue::from(true));
        }
    }
    let ok = target.delete_property_or_throw(pkey, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `ownKeys` trap: the numeric indices only — the target's
/// own properties (methods, `length`, `value`) are
/// deliberately not listed, so `Object.keys(list)` is the
/// list-like surface (`["0", "1", ...]`), the style
/// precedent.
fn class_list_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, node, attr) = class_list_trap_data(args)?;
    let tokens = tokens_of(&node, attr);
    let keys: Vec<BoaValue> = (0..tokens.len())
        .map(|i| BoaValue::from(JsString::from(i.to_string())))
        .collect();
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

/// `getOwnPropertyDescriptor` trap: a canonical index
/// reports a plain enumerable/configurable/writable data
/// descriptor holding the token at that index; anything else
/// is not an own property of the proxy (the target's own
/// properties are configurable, so reporting them absent
/// violates no invariant).
fn class_list_trap_get_own_property_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, _state, node, attr) = class_list_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "classList proxy descriptor trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if let Some(idx) = canonical_index(&key_str) {
            if let Some(tok) = tokens_of(&node, attr).get(idx) {
                let desc = ObjectInitializer::new(ctx).build();
                define_data(&desc, "value", js_str(tok), true, true, true, ctx)
                    .map_err(|e| type_error(e.to_string()))?;
                define_data(&desc, "writable", BoaValue::from(true), true, true, true, ctx)
                    .map_err(|e| type_error(e.to_string()))?;
                define_data(
                    &desc,
                    "enumerable",
                    BoaValue::from(true),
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
    }
    Ok(BoaValue::undefined())
}

/// `has` trap: the target's own properties (methods,
/// `length`, `value`, `@@iterator`); a canonical index
/// below `length`. False for everything else.
fn class_list_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, _state, node, attr) = class_list_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("classList proxy has trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let Some(key_str) = trap_key_string(&pkey) {
        if target.has_property(JsString::from(key_str.as_str()), ctx)? {
            return Ok(BoaValue::from(true));
        }
        if let Some(idx) = canonical_index(&key_str) {
            if idx < tokens_of(&node, attr).len() {
                return Ok(BoaValue::from(true));
            }
        }
        return Ok(BoaValue::from(false));
    }
    let found = target.has_property(pkey, ctx)?;
    Ok(BoaValue::from(found))
}

// ---------------------------------------------------------------------------
// The iterator
// ---------------------------------------------------------------------------

/// Iterator state: the element (re-read live on every
/// `next()`, like the WebIDL iterable reading through the
/// indexed getter) + the position.
pub(crate) struct ClassListIteratorData {
    pub node: NodeRef,
    pub attr: &'static str,
    pub index: Rc<Cell<usize>>,
}

unsafe impl Trace for ClassListIteratorData {
    custom_trace!(this, _mark, {});
}

impl Finalize for ClassListIteratorData {}

impl boa_engine::JsData for ClassListIteratorData {}

/// Build one values-iterator object for a classList proxy.
fn make_class_list_iterator(
    node: &NodeRef,
    attr: &'static str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__class_list_iterator_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => {
            let proto = build_class_list_iterator_proto(ctx, state)?;
            store_in_refs(
                state,
                "__class_list_iterator_proto",
                BoaValue::from(proto.clone()),
                ctx,
            );
            proto
        }
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        ClassListIteratorData {
            node: node.clone(),
            attr,
            index: Rc::new(Cell::new(0)),
        },
        proto,
        ctx,
    )
    .build())
}

/// The iterator prototype: a single `next()` method returning
/// `{ value, done }` plain objects, live over the element's
/// tokens.
fn build_class_list_iterator_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "next", 0, |this, _args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let Some(data) = obj.downcast_ref::<ClassListIteratorData>() else {
            return Err(type_error("next called on a non-iterator"));
        };
        let tokens = tokens_of(&data.node, data.attr);
        let i = data.index.get();
        let result = ObjectInitializer::new(ctx).build();
        if i >= tokens.len() {
            let _ = result.set(js_string!("value"), BoaValue::undefined(), false, ctx);
            let _ = result.set(js_string!("done"), js_bool(true), false, ctx);
            return Ok(BoaValue::from(result));
        }
        data.index.set(i + 1);
        let _ = result.set(js_string!("value"), js_str(&tokens[i]), false, ctx);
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

    #[test]
    fn tokenize_splits_dedups_and_preserves_order() {
        use veyra_dom::Node;
        let node = Node::element("div");
        node.borrow_mut()
            .set_attribute("class", "b  a\tb\nc\ra a");
        assert_eq!(tokens_of(&node, "class"), vec!["b", "a", "c"]);
        // Absent attribute → empty; blank attribute → empty.
        let bare = Node::element("div");
        assert!(tokens_of(&bare, "class").is_empty());
        bare.borrow_mut().set_attribute("class", "   \t\n ");
        assert!(tokens_of(&bare, "class").is_empty());
        // M241: the same mechanism over `rel` (relList).
        bare.borrow_mut().set_attribute("rel", "noopener  noreferrer noopener");
        assert_eq!(tokens_of(&bare, "rel"), vec!["noopener", "noreferrer"]);
    }

    #[test]
    fn serialize_joins_with_single_space() {
        assert_eq!(
            serialize_tokens(&["a".to_string(), "b".to_string()]),
            "a b"
        );
        // The serializer is what normalizes `class="a  b"` to
        // `"a b"` on the next mutation (gate check 14).
        assert_eq!(serialize_tokens(&["a".to_string()]), "a");
    }

    #[test]
    fn replace_in_ordered_set_positions() {
        // Old present, new absent → new takes old's position.
        let mut v = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        replace_in_ordered_set(&mut v, "b", "x");
        assert_eq!(v, vec!["a", "x", "c"]);
        // Old present, new present LATER → new takes old's
        // position, the later instance is removed.
        let mut v = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        replace_in_ordered_set(&mut v, "a", "c");
        assert_eq!(v, vec!["c", "b"]);
        // Old present, new present EARLIER → new stays at the
        // earlier position, old is removed.
        let mut v = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        replace_in_ordered_set(&mut v, "c", "a");
        assert_eq!(v, vec!["a", "b"]);
        // Old == new → unchanged.
        let mut v = vec!["a".to_string(), "b".to_string()];
        replace_in_ordered_set(&mut v, "a", "a");
        assert_eq!(v, vec!["a", "b"]);
        // Old absent → no change (the DOM steps return false
        // before reaching here; the helper itself is a no-op).
        let mut v = vec!["a".to_string()];
        replace_in_ordered_set(&mut v, "z", "b");
        assert_eq!(v, vec!["a"]);
    }

    #[test]
    fn token_error_kind_names() {
        assert_eq!(token_error_kind(""), Some("SyntaxError"));
        assert_eq!(token_error_kind("a b"), Some("InvalidCharacterError"));
        assert_eq!(token_error_kind("a\tb"), Some("InvalidCharacterError"));
        assert_eq!(token_error_kind("a\nb"), Some("InvalidCharacterError"));
        assert_eq!(token_error_kind("a"), None);
        assert_eq!(token_error_kind("a-b_c.d:e"), None);
    }
}
