//! `HTMLCanvasElement` + `CanvasRenderingContext2D` Tier 1 — M85.
//!
//! Design (plan §0): the drawing surface lives in `veyra-paint`
//! (`CanvasSurface` over tiny-skia); this module is a THIN
//! binding — colours go through the CSS parser
//! (`veyra_css::parse_color`), numbers through WebIDL-ish
//! conversion, and every operation runs through
//! `with_surface`, which (re)creates the surface at the LIVE
//! `width`/`height` attributes before each op. That one rule
//! kills the `setAttribute` deviation: the IDL setters and
//! `setAttribute` both land in the attributes, and the surface
//! follows them on the next op (a resize blanks the bitmap and
//! clears the state, per spec).
//!
//! Compositing (plan §0.1): per-tab surfaces live in
//! `HostState::canvas_surfaces` (node-pointer key — the same
//! precedent as `input_state`); draws set ONLY
//! `canvas_bitmaps_dirty` (never `mutated`), so a `fillRect`
//! repaints (paint-dirty only) without a style+layout rebuild.
//! `BoaRuntime::take_canvas_bitmaps` snapshots the dirty
//! surfaces into `Rc<DecodedImage>` for the display builder.
//! The `width`/`height` setters set BOTH flags: the intrinsic
//! size changed, so layout must re-run AND the bitmap must be
//! re-snapshotted.
//!
//! Tier 1 scope: `fillRect` / `clearRect`, `fillStyle` /
//! `strokeStyle`, `beginPath` / `moveTo` / `lineTo` /
//! `closePath` / `stroke` / `fill`, `save` / `restore`,
//! `scale` / `translate` / `rotate`, `width` / `height` (IDL,
//! reflect the attributes, reset on set), `getImageData`,
//! `toDataURL` (a canvas method, NOT a context method).
//! NOT here: `fillText` / `measureText`, gradients, patterns,
//! shadows, `drawImage`, `putImageData`, clipping, compositing
//! modes, `lineWidth` (stroke is 1px), the `ImageData`
//! constructor, `getContext('webgl')` (returns `null`, like
//! any unknown id).
//!
//! Documented deviations (Tier 1 floor, not silent):
//! - `toDataURL(type)` ignores its argument — always PNG
//!   (no JPEG/WebP encoder in the tree).
//! - A surface over [`MAX_PIXELS`] (2^24 px) throws
//!   `RangeError` from the `width`/`height` setter (when a
//!   surface exists), from `getContext('2d')`, and from the
//!   first draw on a `setAttribute`-oversized canvas —
//!   the spec has no cap, browsers cap by memory, and a Tier 1
//!   surface must not let one huge allocation kill the tab.
//! - M206 (A200-M35) budgets: a `getImageData` rect over
//!   `MAX_IMAGE_DATA_PIXELS` (2^24 px) throws `RangeError`;
//!   path segments cap at `MAX_PATH_SEGMENTS` and the
//!   `save()` stack at `MAX_SAVE_DEPTH` (further calls are
//!   ignored and counted on the surface, never OOM).
//! - `getImageData` integer args use Rust's saturating
//!   `f64 as i32` cast (NaN → 0, like ToInt32); huge values
//!   saturate instead of wrapping mod 2^32.
//! - Errors are real named `Error` objects (M84 `throw_named`
//!   convention); DOMException-named throws are real
//!   `DOMException` instances since M175.
//! No statics, no `OnceLock` (M41/M42 isolation).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{
    AlignedVec, JsArrayBuffer, JsFunction, JsUint8ClampedArray,
};
use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::{js_string, Context, JsData, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_css::{parse_color, Color as CssColor};
use veyra_dom::NodeRef;
use veyra_paint::{
    CanvasSurface, PaintColor, DEFAULT_HEIGHT, DEFAULT_WIDTH, MAX_IMAGE_DATA_PIXELS, MAX_PIXELS,
};

use crate::bindings::{
    construct_dom_exception, define_accessor, get_from_refs, is_dom_exception_name, js_str,
    native_fn, set_method, store_in_refs, this_node, type_error,
};
use crate::file_reader_bindings::base64_encode;
use crate::runtime::{HostState, JsError};

/// The 2d context's native data: the canvas element it draws
/// on. Holds only a `NodeRef`, so the empty `Trace` impl is
/// sound (the XHR `XhrData` precedent).
#[derive(Debug)]
struct CanvasCtxData {
    node: NodeRef,
}

unsafe impl Trace for CanvasCtxData {
    custom_trace!(this, _mark, {});
}

impl Finalize for CanvasCtxData {}

impl JsData for CanvasCtxData {}

/// Build a real `Error` object with an own `name` (the M84
/// `crypto_bindings::named_error` shape).
fn named_error(ctx: &mut Context, name: &str, message: &str) -> Result<BoaValue, BoaError> {
    // M175: a DOMException name routes to a real
    // `DOMException` (shared `is_dom_exception_name`
    // rule — `SyntaxError` / `RangeError` / `TypeError`
    // keep the named-`Error` shape).
    if is_dom_exception_name(name) {
        return construct_dom_exception(ctx, name, message);
    }
    let error_ctor = ctx.intrinsics().constructors().error().constructor();
    let Some(func) = JsFunction::from_object(error_ctor) else {
        return Err(type_error("Error constructor missing"));
    };
    let obj = func.construct(&[js_str(message)], None, ctx)?;
    let _ = obj.set(js_string!("name"), js_str(name), false, ctx);
    Ok(BoaValue::from(obj))
}

/// Throw a named `Error` (via `from_opaque`, so the thrown
/// value's `.name` reads as the spec name).
fn throw_named(ctx: &mut Context, name: &str, message: &str) -> BoaError {
    match named_error(ctx, name, message) {
        Ok(value) => BoaError::from_opaque(value),
        Err(e) => e,
    }
}

/// `this` must be a 2d-context object.
fn this_ctx(this: &BoaValue) -> Result<NodeRef, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-canvas-context object"));
    };
    let Some(data) = obj.downcast_ref::<CanvasCtxData>() else {
        return Err(type_error("method called on a non-canvas-context object"));
    };
    Ok(data.node.clone())
}

/// The canvas bitmap size from the LIVE `width`/`height`
/// attributes (default 300×150): a plain finite non-negative
/// number, floored (the `attr_size` rule in `veyra-layout`;
/// `"200px"` / `""` / `"-5"` are not numbers → default).
/// `pub(crate)`: the snapshot path in `runtime.rs` re-reads
/// the live attributes (a `setAttribute('width')` resize
/// lands there even when no draw ran since).
pub(crate) fn canvas_attr_size(node: &NodeRef) -> (u32, u32) {
    fn attr(node: &NodeRef, name: &str, default: u32) -> u32 {
        let borrowed = node.borrow();
        let Some(raw) = borrowed.get_attribute(name) else {
            return default;
        };
        match raw.parse::<f64>() {
            Ok(v) if v.is_finite() && v >= 0.0 => v.floor() as u32,
            _ => default,
        }
    }
    (
        attr(node, "width", DEFAULT_WIDTH),
        attr(node, "height", DEFAULT_HEIGHT),
    )
}

/// DOM-node pointer key for `HostState::canvas_surfaces` (the
/// engine's intrinsic-size / input-state precedent).
fn surface_key(node: &NodeRef) -> usize {
    Rc::as_ptr(node) as *const () as usize
}

/// Run `op` on the canvas's surface, creating it (or resizing
/// it to the live attributes) first. An oversize surface
/// throws `RangeError` (see module docs). On success the
/// canvas-dirty flag is set (paint-dirty only — never
/// `mutated`); the closure itself must NOT touch `state`
/// (the map is borrowed while it runs).
fn with_surface(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    op: impl FnOnce(&mut CanvasSurface, &mut Context) -> Result<BoaValue, BoaError>,
) -> Result<BoaValue, BoaError> {
    let (w, h) = canvas_attr_size(node);
    let result = {
        let borrowed = state.borrow_mut();
        let mut shared = borrowed.shared.borrow_mut();
        let key = surface_key(node);
        if !shared.canvas_surfaces.contains_key(&key) {
            let Some(surface) = CanvasSurface::new(w, h) else {
                return Err(throw_named(
                    ctx,
                    "RangeError",
                    &format!("canvas size {w}×{h} exceeds the {MAX_PIXELS}-pixel cap"),
                ));
            };
            shared.canvas_surfaces.insert(key, surface);
        }
        let surface = shared
            .canvas_surfaces
            .get_mut(&key)
            .expect("canvas surface just created");
        if !surface.ensure_size(w, h) {
            return Err(throw_named(
                ctx,
                "RangeError",
                &format!("canvas size {w}×{h} exceeds the {MAX_PIXELS}-pixel cap"),
            ));
        }
        op(surface, ctx)
    };
    if result.is_ok() {
        state.borrow_mut().shared.borrow_mut().canvas_bitmaps_dirty = true;
    }
    result
}

/// A drawing argument as `f64`: missing / `undefined` →
/// `NaN` (WebIDL `double` — a `NaN` is a no-op for draws, per
/// spec); a throwing conversion propagates.
fn num_arg(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<f64, BoaError> {
    match args.get(i) {
        None => Ok(f64::NAN),
        Some(v) => v.to_number(ctx),
    }
}

/// A `getImageData` integer argument (ToInt32-ish: NaN → 0;
/// huge values saturate — see module docs).
fn int_arg(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<i32, BoaError> {
    Ok(num_arg(args, i, ctx)? as i32)
}

/// The CSS colour of a `fillStyle` / `strokeStyle` value:
/// a string the CSS parser accepts, else `None` (invalid or
/// non-string — gradients / patterns are Tier 2 — is ignored,
/// per spec, keeping the previous colour).
fn style_color(value: &BoaValue) -> Option<PaintColor> {
    let s = value.as_string()?.to_std_string_lossy();
    parse_color(&s).map(|c| PaintColor::from_css(&c))
}

/// Serialize a surface colour back to CSS (`#rrggbb` when
/// opaque, else `rgba(...)` — the `Color::to_css` rule).
fn color_to_css(c: PaintColor) -> String {
    CssColor::rgba(c.r, c.g, c.b, c.a as f32 / 255.0).to_css()
}

/// Install the `CanvasRenderingContext2D` members on `proto`
/// (the context prototype, stored in `__veyra_refs` as
/// `__canvas_2d_proto`). Every method downcasts `this` to
/// `CanvasCtxData` and runs through `with_surface`.
fn install_2d_context_proto(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // --- drawing rects ---
    set_method(proto, ctx, state, "fillRect", 4, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let x = num_arg(args, 0, ctx)?;
        let y = num_arg(args, 1, ctx)?;
        let w = num_arg(args, 2, ctx)?;
        let h = num_arg(args, 3, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.fill_rect(x as f32, y as f32, w as f32, h as f32);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "clearRect", 4, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let x = num_arg(args, 0, ctx)?;
        let y = num_arg(args, 1, ctx)?;
        let w = num_arg(args, 2, ctx)?;
        let h = num_arg(args, 3, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.clear_rect(x as f32, y as f32, w as f32, h as f32);
            Ok(BoaValue::undefined())
        })
    });

    // --- paths ---
    set_method(proto, ctx, state, "beginPath", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.begin_path();
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "moveTo", 2, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let x = num_arg(args, 0, ctx)?;
        let y = num_arg(args, 1, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.move_to(x as f32, y as f32);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "lineTo", 2, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let x = num_arg(args, 0, ctx)?;
        let y = num_arg(args, 1, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.line_to(x as f32, y as f32);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "closePath", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.close_path();
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "stroke", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.stroke_path();
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "fill", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.fill_path();
            Ok(BoaValue::undefined())
        })
    });

    // --- state ---
    set_method(proto, ctx, state, "save", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.save();
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "restore", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.restore();
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "scale", 2, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let sx = num_arg(args, 0, ctx)?;
        let sy = num_arg(args, 1, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.scale(sx as f32, sy as f32);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "translate", 2, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let tx = num_arg(args, 0, ctx)?;
        let ty = num_arg(args, 1, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.translate(tx as f32, ty as f32);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "rotate", 1, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let angle = num_arg(args, 0, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.rotate(angle as f32);
            Ok(BoaValue::undefined())
        })
    });

    // --- colours ---
    let get = native_fn(ctx, "get fillStyle", 0, state, |this, _args, state, _ctx| {
        let node = this_ctx(this)?;
        let color = state
            .borrow()
            .shared.borrow()
            .canvas_surfaces
            .get(&surface_key(&node))
            .map(|s| s.fill_color())
            .unwrap_or(PaintColor::BLACK);
        Ok(js_str(&color_to_css(color)))
    });
    let set = native_fn(ctx, "set fillStyle", 1, state, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let Some(value) = args.first() else {
            return Ok(BoaValue::undefined());
        };
        let Some(color) = style_color(value) else {
            return Ok(BoaValue::undefined());
        };
        // A colour set on a canvas with no surface yet must
        // survive until the first draw: create the surface
        // now (it also pins the size to the live attributes).
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.set_fill(color);
            Ok(BoaValue::undefined())
        })
    });
    define_accessor(proto, "fillStyle", Some(get), Some(set), ctx)?;
    let get = native_fn(ctx, "get strokeStyle", 0, state, |this, _args, state, _ctx| {
        let node = this_ctx(this)?;
        let color = state
            .borrow()
            .shared.borrow()
            .canvas_surfaces
            .get(&surface_key(&node))
            .map(|s| s.stroke_color())
            .unwrap_or(PaintColor::BLACK);
        Ok(js_str(&color_to_css(color)))
    });
    let set = native_fn(ctx, "set strokeStyle", 1, state, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let Some(value) = args.first() else {
            return Ok(BoaValue::undefined());
        };
        let Some(color) = style_color(value) else {
            return Ok(BoaValue::undefined());
        };
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.set_stroke(color);
            Ok(BoaValue::undefined())
        })
    });
    define_accessor(proto, "strokeStyle", Some(get), Some(set), ctx)?;

    // --- pixel reads ---
    set_method(
        proto,
        ctx,
        state,
        "getImageData",
        4,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let sx = int_arg(args, 0, ctx)?;
            let sy = int_arg(args, 1, ctx)?;
            let sw = int_arg(args, 2, ctx)?;
            let sh = int_arg(args, 3, ctx)?;
            if sw <= 0 || sh <= 0 {
                return Err(throw_named(
                    ctx,
                    "IndexSizeError",
                    "getImageData width/height must be positive",
                ));
            }
            let (sw, sh) = (sw as u32, sh as u32);
            with_surface(&node, state, ctx, |surface, ctx| {
                // M206 A200-M35: over-budget read throws
                // RangeError instead of allocating unchecked.
                let Some(bytes) = surface.image_data(sx, sy, sw, sh) else {
                    return Err(throw_named(
                        ctx,
                        "RangeError",
                        &format!(
                            "getImageData {sw}×{sh} exceeds the {MAX_IMAGE_DATA_PIXELS}-pixel cap"
                        ),
                    ));
                };
                let block = AlignedVec::from_iter(0, bytes.iter().copied());
                let buffer = JsArrayBuffer::from_byte_block(block, ctx)?;
                let data = JsUint8ClampedArray::from_array_buffer(buffer, ctx)?;
                let mut obj = ObjectInitializer::new(ctx);
                obj.property(
                    js_string!("width"),
                    BoaValue::from(sw as f64),
                    Attribute::ENUMERABLE,
                );
                obj.property(
                    js_string!("height"),
                    BoaValue::from(sh as f64),
                    Attribute::ENUMERABLE,
                );
                obj.property(
                    js_string!("data"),
                    BoaValue::from(data),
                    Attribute::ENUMERABLE,
                );
                Ok(BoaValue::from(obj.build()))
            })
        },
    );

    Ok(())
}

/// `width` / `height` IDL accessors on the canvas prototype:
/// reflect the attributes (default 300×150). The setter
/// follows the HTML rule — a finite value in
/// 0..=2_147_483_647 is floored and written to the attribute
/// (anything else is ignored); a resize resets the surface
/// (eagerly, when one exists — an oversize value throws
/// `RangeError` and leaves the attribute untouched) and marks
/// the document mutated (intrinsic size changed → full
/// invalidation) AND canvas-dirty (re-snapshot).
fn install_size_accessor(
    proto: &JsObject,
    name: &'static str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get_name = if name == "width" { "get width" } else { "get height" };
    let get = native_fn(ctx, get_name, 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let (w, h) = canvas_attr_size(&node);
        Ok(BoaValue::from((if name == "width" { w } else { h }) as f64))
    });
    let set_name = if name == "width" { "set width" } else { "set height" };
    let set = native_fn(ctx, set_name, 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let v = num_arg(args, 0, ctx)?;
        // WebIDL `unsigned long`: non-finite or out of range
        // is ignored (never throws, never clamps).
        if !v.is_finite() || v < 0.0 || v > 2_147_483_647.0 {
            return Ok(BoaValue::undefined());
        }
        let value = v.floor() as u32;
        // Resize the live surface eagerly: a `RangeError`
        // here leaves the attribute (and the bitmap) alone.
        {
            let borrowed = state.borrow_mut();
            let mut shared = borrowed.shared.borrow_mut();
            let key = surface_key(&node);
            if let Some(surface) = shared.canvas_surfaces.get_mut(&key) {
                let (nw, nh) = if name == "width" {
                    (value, surface.height())
                } else {
                    (surface.width(), value)
                };
                if !surface.ensure_size(nw, nh) {
                    return Err(throw_named(
                        ctx,
                        "RangeError",
                        &format!("canvas size exceeds the {MAX_PIXELS}-pixel cap"),
                    ));
                }
            }
        }
        node.borrow_mut().set_attribute(name, &value.to_string());
        state.borrow_mut().shared.borrow_mut().mutated = true;
        state.borrow_mut().shared.borrow_mut().canvas_bitmaps_dirty = true;
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, name, Some(get), Some(set), ctx)
}

/// Install the `HTMLCanvasElement` members on the `canvas`
/// prototype (M85): `width` / `height` (IDL, reflect the
/// attributes), `getContext`, and `toDataURL`. Also builds
/// the 2d context prototype once and stores it in
/// `__veyra_refs` as `__canvas_2d_proto` (the context object
/// is created per canvas on first `getContext('2d')` and
/// cached per element for identity).
pub(crate) fn install_canvas_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    install_size_accessor(proto, "width", ctx, state)?;
    install_size_accessor(proto, "height", ctx, state)?;

    // The 2d context prototype: a plain object (its `this`
    // is the context object, never the canvas).
    let ctx_proto = ObjectInitializer::new(ctx).build();
    install_2d_context_proto(&ctx_proto, ctx, state)?;
    store_in_refs(
        state,
        "__canvas_2d_proto",
        BoaValue::from(ctx_proto.clone()),
        ctx,
    );

    set_method(proto, ctx, state, "getContext", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let kind = match args.first() {
            None => String::new(),
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
        };
        // Only `'2d'` exists in Tier 1 — `'webgl'` /
        // `'webgl2'` / anything else returns `null` (the
        // options argument, if any, is accepted and ignored).
        if kind != "2d" {
            return Ok(BoaValue::null());
        }
        let key = surface_key(&node);
        // Same object every time (spec: repeated `getContext`
        // calls return the same context).
        if let Some(existing) = get_from_refs(state, &format!("__canvas_ctx_{key}"), ctx) {
            if !existing.is_undefined() {
                return Ok(existing);
            }
        }
        // The surface must exist before the first draw — an
        // oversize canvas throws `RangeError` here, not a
        // half-built context.
        with_surface(&node, state, ctx, |_surface, _ctx| Ok(BoaValue::undefined()))?;
        let Some(ctx_proto) = get_from_refs(state, "__canvas_2d_proto", ctx)
            .and_then(|v| v.as_object())
        else {
            return Err(type_error("Canvas 2d prototype not installed"));
        };
        let obj = ObjectInitializer::with_native_data_and_proto(
            CanvasCtxData { node: node.clone() },
            ctx_proto,
            ctx,
        )
        .build();
        store_in_refs(
            state,
            &format!("__canvas_ctx_{key}"),
            BoaValue::from(obj.clone()),
            ctx,
        );
        Ok(BoaValue::from(obj))
    });

    // `toDataURL` is a canvas method (HTMLCanvasElement),
    // not a context method. Always PNG in Tier 1 (the type
    // argument is ignored — no JPEG/WebP encoder exists).
    set_method(proto, ctx, state, "toDataURL", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let (w, h) = canvas_attr_size(&node);
        if w == 0 || h == 0 {
            return Ok(js_str("data:,"));
        }
        with_surface(&node, state, ctx, |surface, _ctx| {
            let png = surface.to_png_bytes();
            Ok(js_str(&format!(
                "data:image/png;base64,{}",
                base64_encode(&png)
            )))
        })
    });

    Ok(())
}
