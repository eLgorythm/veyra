//! `document.evaluate` + `XPathResult` (M103).
//!
//! The JS surface over the one Rust XPath core (`xpath.rs`): the
//! binding parses the expression, pre-resolves namespace prefixes
//! through the JS resolver (one call per prefix, before evaluation
//! — the core's `namespaces` hook is a plain `Fn` and cannot call
//! back into JS), applies the DOM `XPathResult` result-type
//! contract, and hands the caller an `XPathResult` object.
//!
//! # Result-type contract (DOM Standard §4.9)
//!
//! * `ANY_TYPE` (0) → the natural type: a scalar type for scalar
//!   results, `UNORDERED_NODE_ITERATOR_TYPE` for node-sets.
//! * A node-set result with a scalar type requested converts via
//!   the first node in document order (the core pre-computes all
//!   three conversions for every result).
//! * A scalar result with a node type requested throws `TypeError`.
//! * Out-of-range `resultType` throws `TypeError`.
//! * A malformed expression, or an evaluation error (unknown
//!   function, unbound variable, ...), throws `SyntaxError` with
//!   the core's message.
//! * Accessors throw `TypeError` when read against the wrong
//!   result type (`stringValue` on a number result, `iterateNext`
//!   on a snapshot result, ...), per the spec.
//! * `invalidIteratorState` is always `false` in Tier 1: Veyra
//!   does not track DOM mutations against live iterators
//!   (recorded deviation).
//! * The 5th argument reuses the passed `XPathResult` when its
//!   type matches the computed type, otherwise a new object is
//!   created.
//!
//! The result object's state lives as native data on the JS object
//! itself (`XPathResultNative`, interior `RefCell` for the iterator
//! index) — no `HostState` map, no ref ids; the GC owns the
//! lifetime. Node results hold `NodeRef`s, so the nodes stay alive
//! as long as the result object does.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_dom::NodeRef;

use crate::bindings::{
    arg_node_or_null, arg_string, build_abstract_constructor, define_accessor, get_from_refs,
    js_bool, js_str, native_fn, set_method, store_in_refs, this_node, throw_named, type_error,
    wrap_node,
};
use crate::runtime::{HostState, JsError};
use crate::xpath;

// ---------------------------------------------------------------------------
// Native state
// ---------------------------------------------------------------------------

/// The mutable state of one `XPathResult` JS object.
#[derive(Debug)]
pub struct XPathResultInner {
    /// The effective result type (after `ANY_TYPE` resolution).
    result_type: u16,
    /// Node-set results, in document order; empty for scalars.
    nodes: Vec<NodeRef>,
    /// `iterateNext()` cursor into `nodes`.
    index: usize,
    /// The three XPath conversions of the result, pre-computed by
    /// the core (whatever the natural type was).
    string_value: String,
    number_value: f64,
    boolean_value: bool,
}

/// Native data on an `XPathResult` JS object. The state is an
/// `Rc` so `this_xpath_result` can hand out the LIVE state (the
/// `EventData` pattern — a plain `RefCell` cannot be borrowed out
/// of a `downcast_ref`). Plain Rust data only (`NodeRef`s are
/// `Rc`s, not GC values), so the empty `Trace` impl is sound.
#[derive(Debug)]
pub struct XPathResultNative {
    pub inner: Rc<RefCell<XPathResultInner>>,
}

unsafe impl Trace for XPathResultNative {
    custom_trace!(this, _mark, {});
}

impl Finalize for XPathResultNative {}

impl JsData for XPathResultNative {}

/// `this` as the native state of an `XPathResult` object — the
/// LIVE `Rc`, so `iterateNext` mutates the object's own index
/// (the `this_event_state` pattern).
fn this_xpath_result(this: &BoaValue) -> Result<Rc<RefCell<XPathResultInner>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-XPathResult object"));
    };
    let Some(data) = obj.downcast_ref::<XPathResultNative>() else {
        return Err(type_error("method called on a non-XPathResult object"));
    };
    Ok(data.inner.clone())
}

// ---------------------------------------------------------------------------
// Wrapping
// ---------------------------------------------------------------------------

/// Wrap an `XPathResultInner` as a JS object on the
/// `__xpath_result_proto` prototype.
pub(crate) fn wrap_xpath_result(
    inner: XPathResultInner,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let proto = match get_from_refs(state, "__xpath_result_proto", ctx).and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => panic!("xpath result prototype not installed"),
    };
    ObjectInitializer::with_native_data_and_proto(
        XPathResultNative { inner: Rc::new(RefCell::new(inner)) },
        proto,
        ctx,
    )
    .build()
}

// ---------------------------------------------------------------------------
// The `document.evaluate` implementation
// ---------------------------------------------------------------------------

/// Parse `resultType` (argument 3): missing / `undefined` / `null`
/// → `ANY_TYPE`; otherwise a number truncated to an integer in
/// 0..=9, else `TypeError`.
fn arg_result_type(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<u16, BoaError> {
    match args.get(i) {
        None => Ok(xpath::ANY_TYPE),
        Some(value) if value.is_null() || value.is_undefined() => Ok(xpath::ANY_TYPE),
        Some(value) => {
            // WebIDL unsigned-short conversion: ToNumber, truncate,
            // then the range check.
            let num = value.to_number(ctx).map_err(|_| {
                type_error("resultType must be a number")
            })?;
            let truncated = num.trunc();
            if !truncated.is_finite() || truncated < 0.0 || truncated > 9.0 {
                return Err(type_error("resultType must be an integer between 0 and 9"));
            }
            Ok(truncated as u16)
        }
    }
}

/// Call the JS namespace resolver for one prefix. The resolver is
/// either a function (`resolver(prefix)`) or an object with a
/// `lookupNamespaceURI` method. Returns `Some(uri)` for a string
/// answer, `None` for null/undefined (unbound — matches nothing).
fn call_resolver(
    ctx: &mut Context,
    resolver: &BoaValue,
    prefix: &str,
) -> Result<Option<String>, BoaError> {
    let Some(resolver_obj) = resolver.as_object() else {
        return Err(type_error(
            "namespace resolver must be a function or an object with lookupNamespaceURI",
        ));
    };
    let prefix_arg = js_str(prefix);
    let answer = if let Some(func) = JsFunction::from_object(resolver_obj.clone()) {
        func.call(&BoaValue::undefined(), &[prefix_arg], ctx)?
    } else {
        let method = resolver_obj.get(js_string!("lookupNamespaceURI"), ctx)?;
        let Some(method_obj) = method.as_object() else {
            return Err(type_error(
                "namespace resolver must be a function or an object with lookupNamespaceURI",
            ));
        };
        let Some(func) = JsFunction::from_object(method_obj) else {
            return Err(type_error(
                "namespace resolver must be a function or an object with lookupNamespaceURI",
            ));
        };
        func.call(resolver, &[prefix_arg], ctx)?
    };
    if answer.is_null() || answer.is_undefined() {
        return Ok(None);
    }
    if let Some(s) = answer.as_string() {
        return Ok(Some(s.to_std_string_lossy()));
    }
    // WebIDL `DOMString?`: coerce anything else to a string.
    match answer.to_string(ctx) {
        Ok(s) => Ok(Some(s.to_std_string_lossy())),
        Err(_) => Ok(None),
    }
}

/// `document.evaluate(expression, contextNode, namespaceResolver,
/// resultType, result)` — the method body, installed on the
/// document proto by `build_document_proto` in bindings.rs.
pub(crate) fn document_evaluate(
    this: &BoaValue,
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let doc_root = this_node(this)?;
    let expression = arg_string(args, 0, ctx)?;
    // Context node: missing / null / undefined → the document.
    let context = arg_node_or_null(args, 1)?.unwrap_or_else(|| doc_root.clone());
    let parsed = crate::xpath::parse_xpath(&expression).map_err(|e| {
        throw_named(
            ctx,
            "SyntaxError",
            &format!("Failed to execute 'evaluate' on 'Document': {e}"),
        )
    })?;
    // Pre-resolve every prefix the expression references, one JS
    // call per prefix, before evaluation starts. A prefix the
    // resolver answers null for (or that has no resolver at all)
    // is a NamespaceError per the DOM Standard — the core's
    // match-nothing policy is NOT exposed to JS.
    let mut namespaces: HashMap<String, Option<String>> = HashMap::new();
    if !parsed.prefixes.is_empty() {
        let resolver = args.get(2);
        if let Some(resolver) = resolver {
            if !resolver.is_null() && !resolver.is_undefined() {
                for prefix in &parsed.prefixes {
                    let uri = call_resolver(ctx, resolver, prefix)?;
                    namespaces.insert(prefix.clone(), uri);
                }
            }
        }
        for prefix in &parsed.prefixes {
            if !matches!(namespaces.get(prefix), Some(Some(_))) {
                return Err(throw_named(
                    ctx,
                    "NamespaceError",
                    &format!(
                        "Failed to execute 'evaluate' on 'Document': the expression uses a namespace prefix '{prefix}' that is not bound to a namespace"
                    ),
                ));
            }
        }
    }
    let outcome = crate::xpath::evaluate_xpath(&doc_root, &context, &parsed, &namespaces)
        .map_err(|e| {
            throw_named(
                ctx,
                "SyntaxError",
                &format!("Failed to execute 'evaluate' on 'Document': {e}"),
            )
        })?;
    let requested = arg_result_type(args, 3, ctx)?;
    let effective = if requested == xpath::ANY_TYPE {
        outcome.natural_type
    } else {
        requested
    };
    // A scalar result with a node type requested is a TypeError;
    // a node-set result with a scalar type requested converts
    // (the core already computed the conversions).
    let (nodes, string_value, number_value, boolean_value) = match &outcome.nodes {
        Some(nodes) => {
            if xpath::is_node_result_type(effective) {
                (
                    nodes.clone(),
                    outcome.string_value.clone(),
                    outcome.number_value,
                    outcome.boolean_value,
                )
            } else {
                (
                    Vec::new(),
                    outcome.string_value.clone(),
                    outcome.number_value,
                    outcome.boolean_value,
                )
            }
        }
        None => {
            if xpath::is_node_result_type(effective) {
                return Err(type_error(
                    "result is not a node-set but a node result type was requested",
                ));
            }
            (
                Vec::new(),
                outcome.string_value.clone(),
                outcome.number_value,
                outcome.boolean_value,
            )
        }
    };
    let inner = XPathResultInner {
        result_type: effective,
        nodes,
        index: 0,
        string_value,
        number_value,
        boolean_value,
    };
    // 5th argument: reuse the passed XPathResult when its type
    // matches the computed type.
    if let Some(value) = args.get(4) {
        if !value.is_null() && !value.is_undefined() {
            if let Some(obj) = value.as_object() {
                if let Some(data) = obj.downcast_ref::<XPathResultNative>() {
                    if data.inner.borrow().result_type == effective {
                        let mut borrowed = data.inner.borrow_mut();
                        borrowed.result_type = inner.result_type;
                        borrowed.nodes = inner.nodes;
                        borrowed.index = 0;
                        borrowed.string_value = inner.string_value;
                        borrowed.number_value = inner.number_value;
                        borrowed.boolean_value = inner.boolean_value;
                        return Ok(BoaValue::from(obj.clone()));
                    }
                    return Ok(BoaValue::from(wrap_xpath_result(inner, ctx, state)));
                }
            }
            return Err(type_error("result argument is not an XPathResult"));
        }
    }
    Ok(BoaValue::from(wrap_xpath_result(inner, ctx, state)))
}

// ---------------------------------------------------------------------------
// `XPathResult` prototype + constructor
// ---------------------------------------------------------------------------

/// `resultType` must be one of these for the accessor to be
/// readable; otherwise the getter throws `TypeError`.
fn require_type(inner: &XPathResultInner, expected: &[u16], name: &str) -> Result<(), BoaError> {
    if expected.contains(&inner.result_type) {
        Ok(())
    } else {
        Err(type_error(format!(
            "Failed to read the '{name}' property from 'XPathResult': the result type is not the expected type"
        )))
    }
}

/// The `XPathResult` prototype: `resultType` + the four scalar
/// accessors + `iterateNext` / `snapshotItem` / `snapshotLength` /
/// `singleNodeValue` / `invalidIteratorState`.
pub(crate) fn build_xpath_result_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(None, ());

    let get = native_fn(ctx, "get resultType", 0, state, |this, _args, _state, _ctx| {
        let inner = this_xpath_result(this)?;
        let result_type = inner.borrow().result_type;
        Ok(BoaValue::from(result_type as i32))
    });
    define_accessor(&proto, "resultType", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get stringValue", 0, state, |this, _args, _state, _ctx| {
        let inner = this_xpath_result(this)?;
        let borrowed = inner.borrow();
        require_type(&borrowed, &[xpath::STRING_TYPE], "stringValue")?;
        Ok(js_str(&borrowed.string_value))
    });
    define_accessor(&proto, "stringValue", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get numberValue", 0, state, |this, _args, _state, _ctx| {
        let inner = this_xpath_result(this)?;
        let borrowed = inner.borrow();
        require_type(&borrowed, &[xpath::NUMBER_TYPE], "numberValue")?;
        Ok(BoaValue::from(borrowed.number_value))
    });
    define_accessor(&proto, "numberValue", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get booleanValue", 0, state, |this, _args, _state, _ctx| {
        let inner = this_xpath_result(this)?;
        let borrowed = inner.borrow();
        require_type(&borrowed, &[xpath::BOOLEAN_TYPE], "booleanValue")?;
        Ok(js_bool(borrowed.boolean_value))
    });
    define_accessor(&proto, "booleanValue", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get singleNodeValue", 0, state, |this, _args, state, ctx| {
        let inner = this_xpath_result(this)?;
        let borrowed = inner.borrow();
        require_type(
            &borrowed,
            &[xpath::ANY_UNORDERED_NODE_TYPE, xpath::FIRST_ORDERED_NODE_TYPE],
            "singleNodeValue",
        )?;
        match borrowed.nodes.first() {
            Some(node) => Ok(BoaValue::from(wrap_node(node, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "singleNodeValue", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get snapshotLength", 0, state, |this, _args, _state, _ctx| {
        let inner = this_xpath_result(this)?;
        let borrowed = inner.borrow();
        require_type(
            &borrowed,
            &[xpath::UNORDERED_NODE_SNAPSHOT_TYPE, xpath::ORDERED_NODE_SNAPSHOT_TYPE],
            "snapshotLength",
        )?;
        Ok(BoaValue::from(borrowed.nodes.len() as i32))
    });
    define_accessor(&proto, "snapshotLength", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get invalidIteratorState", 0, state, |this, _args, _state, _ctx| {
        let _inner = this_xpath_result(this)?;
        // Tier 1: Veyra does not track DOM mutations against live
        // iterators, so the iterator is never invalidated.
        Ok(js_bool(false))
    });
    define_accessor(&proto, "invalidIteratorState", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "iterateNext", 0, |this, _args, state, ctx| {
        let inner = this_xpath_result(this)?;
        let mut borrowed = inner.borrow_mut();
        require_type(
            &borrowed,
            &[xpath::UNORDERED_NODE_ITERATOR_TYPE, xpath::ORDERED_NODE_ITERATOR_TYPE],
            "iterateNext",
        )?;
        match borrowed.nodes.get(borrowed.index) {
            Some(node) => {
                let node = node.clone();
                borrowed.index += 1;
                drop(borrowed);
                Ok(BoaValue::from(wrap_node(&node, ctx, state)))
            }
            None => Ok(BoaValue::null()),
        }
    });

    set_method(&proto, ctx, state, "snapshotItem", 1, |this, args, state, ctx| {
        let inner = this_xpath_result(this)?;
        let borrowed = inner.borrow();
        require_type(
            &borrowed,
            &[xpath::UNORDERED_NODE_SNAPSHOT_TYPE, xpath::ORDERED_NODE_SNAPSHOT_TYPE],
            "snapshotItem",
        )?;
        let index = match args.first() {
            None => 0f64,
            Some(value) if value.is_null() || value.is_undefined() => 0f64,
            Some(value) => value.to_number(ctx).unwrap_or(0f64),
        };
        let index = if index.is_finite() && index >= 0.0 {
            index.trunc() as usize
        } else {
            usize::MAX
        };
        match borrowed.nodes.get(index) {
            Some(node) => Ok(BoaValue::from(wrap_node(node, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });

    Ok(proto)
}

/// The `XPathResult` constructor: abstract (`new` and plain call
/// both throw `Illegal constructor`), with the 10 result-type
/// constants on the constructor itself (the `Node` pattern).
pub(crate) fn build_xpath_result_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<boa_engine::object::builtins::JsFunction, JsError> {
    let ctor = build_abstract_constructor(ctx, state, "XPathResult", proto)?;
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        for (name, value) in [
            ("ANY_TYPE", xpath::ANY_TYPE),
            ("NUMBER_TYPE", xpath::NUMBER_TYPE),
            ("STRING_TYPE", xpath::STRING_TYPE),
            ("BOOLEAN_TYPE", xpath::BOOLEAN_TYPE),
            ("UNORDERED_NODE_ITERATOR_TYPE", xpath::UNORDERED_NODE_ITERATOR_TYPE),
            ("ORDERED_NODE_ITERATOR_TYPE", xpath::ORDERED_NODE_ITERATOR_TYPE),
            ("UNORDERED_NODE_SNAPSHOT_TYPE", xpath::UNORDERED_NODE_SNAPSHOT_TYPE),
            ("ORDERED_NODE_SNAPSHOT_TYPE", xpath::ORDERED_NODE_SNAPSHOT_TYPE),
            ("ANY_UNORDERED_NODE_TYPE", xpath::ANY_UNORDERED_NODE_TYPE),
            ("FIRST_ORDERED_NODE_TYPE", xpath::FIRST_ORDERED_NODE_TYPE),
        ] {
            let _ = ctor_obj.set(js_string!(name), BoaValue::from(value as i32), false, ctx);
        }
    }
    Ok(ctor)
}

/// Install `XPathResult` (prototype in `__veyra_refs` as
/// `__xpath_result_proto`, constructor as the global). Called from
/// `install_globals` in bindings.rs.
pub(crate) fn install_xpath_result(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let proto = build_xpath_result_proto(ctx, state)?;
    store_in_refs(state, "__xpath_result_proto", BoaValue::from(proto.clone()), ctx);
    let ctor = build_xpath_result_constructor(ctx, state, &proto)?;
    ctx.global_object()
        .set(js_string!("XPathResult"), ctor, false, ctx)
        .map_err(|e| crate::runtime::boa_error_to_js(&e, None))?;
    Ok(())
}
