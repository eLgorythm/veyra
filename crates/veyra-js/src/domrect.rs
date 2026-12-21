//! `DOMRect` + `DOMRectReadOnly` (M58).
//!
//! Both are constructible globals (`new DOMRect(x, y, width,
//! height)`, all args default 0, NaN → 0, other numbers kept —
//! the Geometry spec's constructor rule); a plain call throws
//! `TypeError` (WebIDL — the `Range` shape, not the abstract
//! `Node` shape). `DOMRectReadOnly.prototype` carries the
//! getters (`x` / `y` / `width` / `height` / `top` / `right` /
//! `bottom` / `left`) + `toJSON()`; `DOMRect.prototype` chains
//! to it and adds setters for `x` / `y` / `width` / `height`
//! (the derived `top` / `right` / `bottom` / `left` recompute
//! on read). `DOMRect.fromRect(rect)` (Tier 2) builds from a
//! plain rect-like object.
//!
//! The four numbers live in `DomRectState` (`Cell<f64>` —
//! mutation through a shared `Rc`, the `RangeData` pattern),
//! wrapped in `DomRectData` for the JS projection.
//!
//! `Element.getBoundingClientRect()` / `getClientRects()` and
//! the `Range` rect methods return `DOMRect` instances via
//! `new_dom_rect` — same numbers as the old plain objects
//! (`rect_object` now only serves `toJSON()`), so no geometry
//! moves.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, FunctionObjectBuilder, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    define_accessor, get_from_refs, make_native, native_fn, rect_object, set_method,
    this_is_constructed, type_error,
};
use crate::runtime::{HostState, JsError};

/// The numbers of a `DOMRect` / `DOMRectReadOnly`. `Cell`s so
/// the setters can write through a shared `Rc` (the `RangeData`
/// pattern — a borrowed reference into a JS object cannot
/// escape a native call, so the data is an `Rc` cloned out of
/// the wrapper, never a `&`).
#[derive(Debug)]
pub(crate) struct DomRectState {
    pub x: Cell<f64>,
    pub y: Cell<f64>,
    pub width: Cell<f64>,
    pub height: Cell<f64>,
    pub readonly: bool,
}

/// JS projection of a `DOMRect` / `DOMRectReadOnly`. Holds only
/// the shared `DomRectState` (plain Rust data, no GC-managed
/// pointer), so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct DomRectData {
    pub state: Rc<DomRectState>,
}

unsafe impl Trace for DomRectData {
    custom_trace!(this, _mark, {});
}

impl Finalize for DomRectData {}

impl JsData for DomRectData {}

/// `this` must be a `DOMRect` / `DOMRectReadOnly` object.
fn this_dom_rect(this: &BoaValue) -> Result<Rc<DomRectState>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-DOMRect object"));
    };
    let Some(data) = obj.downcast_ref::<DomRectData>() else {
        return Err(type_error("method called on a non-DOMRect object"));
    };
    Ok(data.state.clone())
}

/// Argument `i` as a number for the rect constructors (WebIDL
/// `unrestricted double` with default 0): missing / `undefined`
/// → 0, NaN → 0, anything else coerced with `to_number`
/// (strings coerce, like the spec).
fn arg_number(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<f64, BoaError> {
    match args.get(i) {
        None => Ok(0.0),
        Some(v) if v.is_undefined() => Ok(0.0),
        Some(v) => {
            let n = v.to_number(ctx)?;
            Ok(if n.is_nan() { 0.0 } else { n })
        }
    }
}

/// One getter on the readonly proto: reads the field, or the
/// derived edge for `top` / `right` / `bottom` / `left`.
fn getter(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
    name: &str,
    which: u8,
) -> Result<(), JsError> {
    let get = native_fn(ctx, name, 0, state, move |this, _args, _state, _ctx| {
        let data = this_dom_rect(this)?;
        let v = match which {
            0 => data.x.get(),
            1 => data.y.get(),
            2 => data.width.get(),
            3 => data.height.get(),
            4 => data.y.get(),
            5 => data.x.get() + data.width.get(),
            6 => data.y.get() + data.height.get(),
            _ => data.x.get(),
        };
        Ok(BoaValue::from(v))
    });
    define_accessor(proto, name, Some(get), None, ctx)
}

/// `DOMRectReadOnly.prototype`: the eight getters + `toJSON()`.
/// Stored in `__veyra_refs` as `__dom_rect_readonly_proto`.
pub(crate) fn build_dom_rect_readonly_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    getter(ctx, state, &proto, "x", 0)?;
    getter(ctx, state, &proto, "y", 1)?;
    getter(ctx, state, &proto, "width", 2)?;
    getter(ctx, state, &proto, "height", 3)?;
    getter(ctx, state, &proto, "top", 4)?;
    getter(ctx, state, &proto, "right", 5)?;
    getter(ctx, state, &proto, "bottom", 6)?;
    getter(ctx, state, &proto, "left", 7)?;
    // `toJSON()`: the plain rect object (`rect_object` — its
    // only remaining caller after the M58 conversion).
    set_method(&proto, ctx, state, "toJSON", 0, |this, _args, _state, ctx| {
        let data = this_dom_rect(this)?;
        Ok(BoaValue::from(rect_object(
            ctx,
            data.x.get() as f32,
            data.y.get() as f32,
            data.width.get() as f32,
            data.height.get() as f32,
        )))
    });
    Ok(proto)
}

/// `DOMRect.prototype`: chains to the readonly proto and adds
/// setters for `x` / `y` / `width` / `height` (shadowing the
/// readonly getters; `top` / `right` / `bottom` / `left` stay
/// computed). Stored in `__veyra_refs` as `__dom_rect_proto`.
pub(crate) fn build_dom_rect_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    readonly_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(readonly_proto.clone()), ());
    for (name, which) in [("x", 0u8), ("y", 1u8), ("width", 2u8), ("height", 3u8)] {
        let get = native_fn(ctx, name, 0, state, move |this, _args, _state, _ctx| {
            let data = this_dom_rect(this)?;
            let v = match which {
                0 => data.x.get(),
                1 => data.y.get(),
                2 => data.width.get(),
                _ => data.height.get(),
            };
            Ok(BoaValue::from(v))
        });
        let set = native_fn(ctx, name, 1, state, move |this, args, _state, ctx| {
            let data = this_dom_rect(this)?;
            check_writable(&data)?;
            let n = arg_number(args, 0, ctx)?;
            match which {
                0 => data.x.set(n),
                1 => data.y.set(n),
                2 => data.width.set(n),
                _ => data.height.set(n),
            }
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, name, Some(get), Some(set), ctx)?;
    }
    Ok(proto)
}

/// One constructor for both globals: `new DOMRect(...)` /
/// `new DOMRectReadOnly(...)`. The instance's prototype is read
/// from `__veyra_refs` at call time (the `Range` shape); the
/// `prototype` / `constructor` links are wired here at build
/// time. `readonly` decides whether the instance's fields are
/// writable — enforced by construction: a readonly instance is
/// built on the readonly proto (which has no setters), a
/// writable one on the `DOMRect` proto (which does).
pub(crate) fn build_dom_rect_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
    name: &'static str,
    readonly: bool,
    refs_key: &'static str,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, move |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(format!("{name} constructor requires 'new'")));
        }
        let proto = match get_from_refs(state, refs_key, ctx).and_then(|v| v.as_object()) {
            Some(proto) => proto,
            None => return Err(type_error("DOMRect prototype not installed")),
        };
        let data = DomRectData {
            state: Rc::new(DomRectState {
                x: Cell::new(arg_number(args, 0, ctx)?),
                y: Cell::new(arg_number(args, 1, ctx)?),
                width: Cell::new(arg_number(args, 2, ctx)?),
                height: Cell::new(arg_number(args, 3, ctx)?),
                readonly,
            }),
        };
        Ok(BoaValue::from(
            ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build(),
        ))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(4)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// `DOMRect.fromRect(rect)` (Tier 2): builds from a plain
/// rect-like object — missing / non-numeric fields read as 0
/// (the constructor's `arg_number` rule).
pub(crate) fn install_from_rect(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ctor: &JsFunction,
) -> Result<(), JsError> {
    let from_rect = native_fn(ctx, "fromRect", 1, state, |_this, args, state, ctx| {
        let Some(obj) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error(
                "DOMRect.fromRect() requires an object argument",
            ));
        };
        let mut nums = [0.0f64; 4];
        for (i, name) in ["x", "y", "width", "height"].iter().enumerate() {
            let v = obj.get(JsString::from(*name), ctx)?;
            nums[i] = match v.to_number(ctx) {
                Ok(n) if !n.is_nan() => n,
                _ => 0.0,
            };
        }
        let proto = match get_from_refs(state, "__dom_rect_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => return Err(type_error("DOMRect prototype not installed")),
        };
        let data = DomRectData {
            state: Rc::new(DomRectState {
                x: Cell::new(nums[0]),
                y: Cell::new(nums[1]),
                width: Cell::new(nums[2]),
                height: Cell::new(nums[3]),
                readonly: false,
            }),
        };
        Ok(BoaValue::from(
            ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build(),
        ))
    });
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("fromRect"), from_rect, false, ctx);
    }
    Ok(())
}

/// Build a fresh `DOMRect` instance with the given numbers —
/// the `getBoundingClientRect()` / `getClientRects()` call sites
/// use this instead of the old plain `rect_object`.
pub(crate) fn new_dom_rect(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__dom_rect_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("DOMRect prototype not installed")),
    };
    let data = DomRectData {
        state: Rc::new(DomRectState {
            x: Cell::new(x as f64),
            y: Cell::new(y as f64),
            width: Cell::new(width as f64),
            height: Cell::new(height as f64),
            readonly: false,
        }),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build())
}

/// Build a fresh `DOMRectReadOnly` instance (M198:
/// `ResizeObserverEntry.contentRect`).
pub(crate) fn new_dom_rect_readonly(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__dom_rect_readonly_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("DOMRectReadOnly prototype not installed")),
    };
    let data = DomRectData {
        state: Rc::new(DomRectState {
            x: Cell::new(x as f64),
            y: Cell::new(y as f64),
            width: Cell::new(width as f64),
            height: Cell::new(height as f64),
            readonly: true,
        }),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(data, proto, ctx).build())
}

/// A `DOMRect` setter on a readonly instance must throw: the
/// readonly proto has no setters, so a direct assignment
/// through the prototype chain would silently create an own
/// property in sloppy mode — guard it here instead. (Called by
/// the `DOMRect` proto's setters only when the instance is
/// readonly, which cannot happen through the public
/// constructors — kept as the honest backstop for a
/// prototype-swapped object.)
pub(crate) fn check_writable(data: &DomRectState) -> Result<(), BoaError> {
    if data.readonly {
        return Err(type_error(
            "Cannot assign to read-only property of DOMRectReadOnly",
        ));
    }
    Ok(())
}
