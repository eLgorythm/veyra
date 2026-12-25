//! `HTMLCanvasElement` + `CanvasRenderingContext2D` — M85
//! Tier 1, M240 core completion.
//!
//! Design: the drawing surface lives in `veyra-paint`
//! (`CanvasSurface` over tiny-skia); this module is a THIN
//! binding — colours through the CSS parser, numbers through
//! WebIDL-ish conversion, every operation through
//! `with_surface`, which (re)creates the surface at the LIVE
//! `width`/`height` attributes before each op (a resize
//! blanks the bitmap and clears state, per spec; the cached
//! `fillStyle`/`strokeStyle` JS values are dropped with it).
//!
//! M240 scope: arc/arcTo/rect/roundRect/ellipse/curves/clip/
//! strokeRect, transform matrix ops + `getTransform`
//! (DOMMatrix), line style + dash, globalAlpha/composite
//! (all 26 modes), gradients + patterns (real raster paint,
//! `addColorStop` live through a shared spec), drawImage
//! (canvas + decoded `<img>` via the engine image-cache
//! hook, 3/5/9 args), putImageData/createImageData/toBlob,
//! measureText/fillText/strokeText + font/align/baseline,
//! isPointInPath/isPointInStroke, reset, canvas backref,
//! ImageData constructor.
//!
//! Absent on purpose (never faked): filter, shadow*,
//! createConicGradient, captureStream,
//! transferControlToOffscreen, letterSpacing/wordSpacing/
//! fontKerning/textRendering, direction, Path2D (the surface
//! path is not exposed as a reusable object — deferred),
//! CanvasPattern.setTransform, imageSmoothingQuality.
//!
//! Deviations: toDataURL/toBlob always PNG (no JPEG/WebP
//! encoder); surface over MAX_PIXELS throws RangeError;
//! pattern snapshots its source bitmap at creation;
//! drawImage of a not-yet-loaded img is a no-op, a broken
//! img throws InvalidStateError, video throws
//! InvalidStateError (no decoded frames exist).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{
    AlignedVec, JsArray, JsArrayBuffer, JsFunction, JsUint8ClampedArray,
};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::property::Attribute;
use boa_engine::{js_string, Context, JsData, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_css::{parse_color, Color as CssColor};
use veyra_dom::NodeRef;
use veyra_paint::{
    CanvasFillRule, CanvasFont, CanvasLineCap, CanvasLineJoin, CanvasPaint, CanvasSurface,
    CompositeOp, GradientSpec, PatternRepeat, PatternSpec, PaintColor, TextAlign, TextBaseline,
    DEFAULT_HEIGHT, DEFAULT_WIDTH, MAX_IMAGE_DATA_PIXELS, MAX_PIXELS,
};

use crate::bindings::{
    arg_node, call_stored_callback_thrown, construct_dom_exception, define_accessor,
    delete_from_refs, get_from_refs, img_src_url, is_dom_exception_name, js_bool, js_str,
    make_native, native_fn, next_ref_id, set_method, store_in_refs, this_is_constructed,
    this_node, type_error, wrap_node,
};
use crate::blob_bindings::{make_blob_object, typed_array_bytes};
use crate::file_reader_bindings::base64_encode;
use crate::navigator_window_bindings::{matrix_2d_components, matrix_from_2d, wrap_matrix};
use crate::runtime::{boa_error_to_js, HostState, ImageState, JsError};

/// The 2d context's native data: the canvas element.
#[derive(Debug)]
struct CanvasCtxData {
    node: NodeRef,
}
unsafe impl Trace for CanvasCtxData {
    custom_trace!(this, _mark, {});
}
impl Finalize for CanvasCtxData {}
impl JsData for CanvasCtxData {}

/// `CanvasGradient` native data: the shared spec (the same
/// `Rc` the drawing state holds, so `addColorStop` is live).
struct GradientData {
    spec: Rc<RefCell<GradientSpec>>,
    radial: bool,
}
unsafe impl Trace for GradientData {
    custom_trace!(this, _mark, {});
}
impl Finalize for GradientData {}
impl JsData for GradientData {}

/// `CanvasPattern` native data.
struct PatternData {
    spec: Rc<PatternSpec>,
}
unsafe impl Trace for PatternData {
    custom_trace!(this, _mark, {});
}
impl Finalize for PatternData {}
impl JsData for PatternData {}

fn named_error(ctx: &mut Context, name: &str, message: &str) -> Result<BoaValue, BoaError> {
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

fn throw_named(ctx: &mut Context, name: &str, message: &str) -> BoaError {
    match named_error(ctx, name, message) {
        Ok(value) => BoaError::from_opaque(value),
        Err(e) => e,
    }
}

fn this_ctx(this: &BoaValue) -> Result<NodeRef, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-canvas-context object"));
    };
    let Some(data) = obj.downcast_ref::<CanvasCtxData>() else {
        return Err(type_error("method called on a non-canvas-context object"));
    };
    Ok(data.node.clone())
}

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

fn surface_key(node: &NodeRef) -> usize {
    Rc::as_ptr(node) as *const () as usize
}

/// Drop the cached fill/stroke JS values + style stack for a
/// canvas (resize / reset: state returned to defaults).
fn clear_style_cache(node: &NodeRef, state: &Rc<RefCell<HostState>>, ctx: &mut Context) {
    let key = surface_key(node);
    store_in_refs(state, &format!("__canvas_fill_{key}"), BoaValue::undefined(), ctx);
    store_in_refs(state, &format!("__canvas_stroke_{key}"), BoaValue::undefined(), ctx);
    store_in_refs(
        state,
        &format!("__canvas_style_stack_{key}"),
        BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx)),
        ctx,
    );
}

fn with_surface(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    op: impl FnOnce(&mut CanvasSurface, &mut Context) -> Result<BoaValue, BoaError>,
) -> Result<BoaValue, BoaError> {
    let (w, h) = canvas_attr_size(node);
    let mut resized = false;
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
        resized = surface.width() != w || surface.height() != h;
        if !surface.ensure_size(w, h) {
            return Err(throw_named(
                ctx,
                "RangeError",
                &format!("canvas size {w}×{h} exceeds the {MAX_PIXELS}-pixel cap"),
            ));
        }
        op(surface, ctx)
    };
    if resized {
        clear_style_cache(node, state, ctx);
    }
    if result.is_ok() {
        state.borrow_mut().shared.borrow_mut().canvas_bitmaps_dirty = true;
    }
    result
}

fn num_arg(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<f64, BoaError> {
    match args.get(i) {
        None => Ok(f64::NAN),
        Some(v) => v.to_number(ctx),
    }
}

fn int_arg(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<i32, BoaError> {
    Ok(num_arg(args, i, ctx)? as i32)
}

fn f32_arg(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<f32, BoaError> {
    Ok(num_arg(args, i, ctx)? as f32)
}

/// WebIDL DOMString conversion then CSS colour parse.
/// Conversion failure (Symbol, throwing toString) propagates
/// as TypeError; an unparseable colour is `None` (setter
/// ignores it / addColorStop throws SyntaxError).
fn style_color(value: &BoaValue, ctx: &mut Context) -> Result<Option<PaintColor>, BoaError> {
    let s = value.to_string(ctx)?.to_std_string_lossy();
    Ok(parse_color(&s).map(|c| PaintColor::from_css(&c)))
}

fn color_to_css(c: PaintColor) -> String {
    CssColor::rgba(c.r, c.g, c.b, c.a as f32 / 255.0).to_css()
}

fn fill_rule_arg(args: &[BoaValue], i: usize, ctx: &mut Context) -> CanvasFillRule {
    match args.get(i) {
        Some(v) if !v.is_undefined() => {
            let s = v
                .to_string(ctx)
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default();
            if s == "evenodd" {
                CanvasFillRule::EvenOdd
            } else {
                CanvasFillRule::NonZero
            }
        }
        _ => CanvasFillRule::NonZero,
    }
}

/// Ensure the CanvasGradient / CanvasPattern prototypes exist
/// in refs (idempotent; called from both install paths).
fn ensure_canvas_protos(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    if get_from_refs(state, "__canvas_gradient_proto", ctx)
        .map(|v| !v.is_undefined())
        .unwrap_or(false)
    {
        return Ok(());
    }
    let gradient_proto = ObjectInitializer::new(ctx).build();
    set_method(
        &gradient_proto,
        ctx,
        state,
        "addColorStop",
        2,
        |this, args, _state, ctx| {
            let Some(obj) = this.as_object() else {
                return Err(type_error("addColorStop called on a non-CanvasGradient object"));
            };
            let Some(data) = obj.downcast_ref::<GradientData>() else {
                return Err(type_error("addColorStop called on a non-CanvasGradient object"));
            };
            let spec = data.spec.clone();
            let offset = num_arg(args, 0, ctx)?;
            if !offset.is_finite() || !(0.0..=1.0).contains(&offset) {
                return Err(throw_named(
                    ctx,
                    "IndexSizeError",
                    "addColorStop offset must be between 0 and 1",
                ));
            }
            let Some(color) = (match args.get(1) {
                Some(v) => style_color(v, ctx)?,
                None => None,
            }) else {
                return Err(throw_named(
                    ctx,
                    "SyntaxError",
                    "addColorStop color could not be parsed",
                ));
            };
            spec.borrow_mut().stops.push((offset as f32, color));
            Ok(BoaValue::undefined())
        },
    );
    store_in_refs(
        state,
        "__canvas_gradient_proto",
        BoaValue::from(gradient_proto),
        ctx,
    );
    let pattern_proto = ObjectInitializer::new(ctx).build();
    store_in_refs(
        state,
        "__canvas_pattern_proto",
        BoaValue::from(pattern_proto),
        ctx,
    );
    Ok(())
}

fn make_gradient_object(
    spec: Rc<RefCell<GradientSpec>>,
    radial: bool,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    ensure_canvas_protos(ctx, state).map_err(|_| type_error("canvas prototypes not installed"))?;
    let proto = get_from_refs(state, "__canvas_gradient_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("CanvasGradient prototype not installed"))?;
    Ok(BoaValue::from(
        ObjectInitializer::with_native_data_and_proto(
            GradientData { spec, radial },
            proto,
            ctx,
        )
        .build(),
    ))
}

fn make_pattern_object(
    spec: Rc<PatternSpec>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    ensure_canvas_protos(ctx, state).map_err(|_| type_error("canvas prototypes not installed"))?;
    let proto = get_from_refs(state, "__canvas_pattern_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| type_error("CanvasPattern prototype not installed"))?;
    Ok(BoaValue::from(
        ObjectInitializer::with_native_data_and_proto(PatternData { spec }, proto, ctx).build(),
    ))
}

/// Build an `ImageData` object (prototype from refs when the
/// global constructor has been installed).
fn make_image_data_object(
    width: u32,
    height: u32,
    bytes: Vec<u8>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    make_image_data_object_with_data(width, height, bytes, None, ctx, state)
}

/// `existing_data`: the caller's `Uint8ClampedArray` for the
/// `new ImageData(data, w, h)` overload — identity is
/// preserved (`imageData.data === data`, spec). The own
/// properties are non-writable, so identity must be installed
/// at construction, not assigned afterwards.
fn make_image_data_object_with_data(
    width: u32,
    height: u32,
    bytes: Vec<u8>,
    existing_data: Option<BoaValue>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    let data = match existing_data {
        Some(data) => data,
        None => {
            let block = AlignedVec::from_iter(0, bytes.iter().copied());
            let buffer = JsArrayBuffer::from_byte_block(block, ctx)?;
            BoaValue::from(JsUint8ClampedArray::from_array_buffer(buffer, ctx)?)
        }
    };
    let mut obj = ObjectInitializer::new(ctx);
    obj.property(
        js_string!("width"),
        BoaValue::from(width as f64),
        Attribute::ENUMERABLE,
    );
    obj.property(
        js_string!("height"),
        BoaValue::from(height as f64),
        Attribute::ENUMERABLE,
    );
    obj.property(js_string!("data"), data, Attribute::ENUMERABLE);
    let obj = obj.build();
    if let Some(proto) =
        get_from_refs(state, "__image_data_proto", ctx).and_then(|v| v.as_object())
    {
        obj.set_prototype(Some(proto));
    }
    Ok(BoaValue::from(obj))
}

/// Extract (width, height, bytes) from an ImageData-shaped
/// argument.
fn image_data_arg(
    value: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<(u32, u32, Vec<u8>), BoaError> {
    let Some(obj) = value.and_then(|v| v.as_object()) else {
        return Err(type_error("argument is not an ImageData object"));
    };
    let width = obj
        .get(js_string!("width"), ctx)?
        .to_number(ctx)?;
    let height = obj
        .get(js_string!("height"), ctx)?
        .to_number(ctx)?;
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(throw_named(
            ctx,
            "IndexSizeError",
            "ImageData width/height must be positive",
        ));
    }
    let (width, height) = (width as u32, height as u32);
    let data_value = obj.get(js_string!("data"), ctx)?;
    let bytes = typed_array_bytes(&data_value, ctx)
        .ok_or_else(|| type_error("ImageData data is not a typed array"))?;
    if (bytes.len() as u64) < (width as u64) * (height as u64) * 4 {
        return Err(throw_named(
            ctx,
            "IndexSizeError",
            "ImageData data length does not match width/height",
        ));
    }
    Ok((width, height, bytes))
}

/// A resolved image source for drawImage/createPattern.
enum ImageSource {
    Ready(u32, u32, Vec<u8>),
    /// Not yet loaded: drawImage no-ops (spec).
    Pending,
}

fn resolve_image_source(
    value: Option<&BoaValue>,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    for_pattern: bool,
) -> Result<ImageSource, BoaError> {
    // `createPattern` returns null for a source that is not
    // fully decodable (zero-size / broken / no frame), where
    // `drawImage` throws InvalidStateError for the same
    // source. `Pending` is the shared "no pixels" signal:
    // drawImage no-ops on it only when merely not-yet-loaded,
    // which is decided below before this flag matters.
    let unavailable = |ctx: &mut Context, message: &str| -> Result<ImageSource, BoaError> {
        if for_pattern {
            Ok(ImageSource::Pending)
        } else {
            Err(throw_named(ctx, "InvalidStateError", message))
        }
    };
    let node = arg_node(&[value.cloned().unwrap_or(BoaValue::undefined())], 0)
        .map_err(|_| type_error("image argument is not a canvas or img element"))?;
    let tag = node.borrow().tag_name_lower();
    match tag.as_deref() {
        Some("canvas") => {
            let (w, h) = canvas_attr_size(&node);
            if w == 0 || h == 0 {
                return unavailable(ctx, "canvas source has zero size");
            }
            // Snapshot bytes (self-draw safe).
            let bytes = with_surface(&node, state, ctx, |surface, _ctx| {
                Ok(BoaValue::from(
                    surface
                        .image_data(0, 0, w, h)
                        .unwrap_or_else(|| vec![0u8; (w as usize) * (h as usize) * 4])
                        .len() as f64,
                ))
            })
            .map(|_| {
                let borrowed = state.borrow();
                let shared = borrowed.shared.borrow();
                shared
                    .canvas_surfaces
                    .get(&surface_key(&node))
                    .and_then(|s| s.image_data(0, 0, w, h))
                    .unwrap_or_else(|| vec![0u8; (w as usize) * (h as usize) * 4])
            })?;
            Ok(ImageSource::Ready(w, h, bytes))
        }
        Some("img") => {
            let Some(url) = img_src_url(&node, state) else {
                return unavailable(ctx, "img source has no image data");
            };
            let (hook_state, pixels) = {
                let borrowed = state.borrow();
                let shared = borrowed.shared.borrow();
                let hook_state = shared
                    .image_hook
                    .as_ref()
                    .and_then(|hook| hook(&url));
                let pixels = shared
                    .image_pixels_hook
                    .as_ref()
                    .and_then(|hook| hook(&url));
                (hook_state, pixels)
            };
            match (hook_state, pixels) {
                (_, Some(img)) if img.width > 0 && img.height > 0 => {
                    Ok(ImageSource::Ready(img.width, img.height, img.rgba.clone()))
                }
                (Some(ImageState::Failed), _) => unavailable(ctx, "img source is broken"),
                (Some(ImageState::Loaded(_, _)), _) => {
                    unavailable(ctx, "img pixels are no longer available")
                }
                _ => Ok(ImageSource::Pending),
            }
        }
        Some("video") => unavailable(ctx, "video source has no decoded frame"),
        _ => Err(type_error(
            "image argument is not a canvas or img element",
        )),
    }
}

/// Parse a CSS `font` shorthand subset: [style] [weight]
/// size[/line-height] family[, ...]. `None` = invalid
/// (setter ignored per spec).
fn parse_canvas_font(raw: &str) -> Option<CanvasFont> {
    let mut rest = raw.trim();
    if rest.is_empty() {
        return None;
    }
    let mut italic = false;
    let mut weight: u16 = 400;
    // Consume leading style/weight keywords.
    loop {
        let (token, tail) = match rest.find(char::is_whitespace) {
            Some(i) => (&rest[..i], rest[i..].trim_start()),
            None => (rest, ""),
        };
        match token.to_ascii_lowercase().as_str() {
            "italic" | "oblique" => italic = true,
            "normal" | "small-caps" => {}
            "bold" | "bolder" => weight = 700,
            "lighter" => weight = 300,
            other => {
                if let Ok(w) = other.parse::<u16>() {
                    if (100..=900).contains(&w) {
                        weight = w;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        if tail.is_empty() {
            return None;
        }
        rest = tail;
    }
    // Size token, optionally with /line-height.
    let (size_token, tail) = match rest.find(char::is_whitespace) {
        Some(i) => (&rest[..i], rest[i..].trim_start()),
        None => return None,
    };
    let size_part = size_token.split('/').next().unwrap_or("");
    let (number, unit) = {
        let split = size_part
            .find(|c: char| c.is_ascii_alphabetic() || c == '%')
            .unwrap_or(size_part.len());
        (&size_part[..split], &size_part[split..])
    };
    let value: f32 = number.parse().ok()?;
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let size = match unit.to_ascii_lowercase().as_str() {
        "px" => value,
        "pt" => value * 96.0 / 72.0,
        "pc" => value * 16.0,
        "em" | "rem" => value * 16.0,
        "%" => value * 16.0 / 100.0,
        "ex" => value * 8.0,
        "ch" => value * 8.0,
        "vw" | "vh" | "vmin" | "vmax" => value * 10.0,
        _ => return None,
    };
    if tail.is_empty() {
        return None;
    }
    let family = tail
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim()
        .to_string();
    if family.is_empty() {
        return None;
    }
    let size_str = if size == size.trunc() {
        format!("{}", size as i64)
    } else {
        format!("{size}")
    };
    let mut serialized = String::new();
    if italic {
        serialized.push_str("italic ");
    }
    if weight == 700 {
        serialized.push_str("bold ");
    } else if weight != 400 {
        serialized.push_str(&format!("{weight} "));
    }
    serialized.push_str(&format!("{size_str}px {family}"));
    Some(CanvasFont {
        size,
        family,
        weight,
        italic,
        raw: serialized,
    })
}

fn composite_from_str(s: &str) -> Option<CompositeOp> {
    Some(match s {
        "source-over" => CompositeOp::SourceOver,
        "source-in" => CompositeOp::SourceIn,
        "source-out" => CompositeOp::SourceOut,
        "source-atop" => CompositeOp::SourceAtop,
        "destination-over" => CompositeOp::DestinationOver,
        "destination-in" => CompositeOp::DestinationIn,
        "destination-out" => CompositeOp::DestinationOut,
        "destination-atop" => CompositeOp::DestinationAtop,
        "lighter" => CompositeOp::Lighter,
        "copy" => CompositeOp::Copy,
        "xor" => CompositeOp::Xor,
        "multiply" => CompositeOp::Multiply,
        "screen" => CompositeOp::Screen,
        "overlay" => CompositeOp::Overlay,
        "darken" => CompositeOp::Darken,
        "lighten" => CompositeOp::Lighten,
        "color-dodge" => CompositeOp::ColorDodge,
        "color-burn" => CompositeOp::ColorBurn,
        "hard-light" => CompositeOp::HardLight,
        "soft-light" => CompositeOp::SoftLight,
        "difference" => CompositeOp::Difference,
        "exclusion" => CompositeOp::Exclusion,
        "hue" => CompositeOp::Hue,
        "saturation" => CompositeOp::Saturation,
        "color" => CompositeOp::Color,
        "luminosity" => CompositeOp::Luminosity,
        _ => return None,
    })
}

fn composite_to_str(op: CompositeOp) -> &'static str {
    match op {
        CompositeOp::SourceOver => "source-over",
        CompositeOp::SourceIn => "source-in",
        CompositeOp::SourceOut => "source-out",
        CompositeOp::SourceAtop => "source-atop",
        CompositeOp::DestinationOver => "destination-over",
        CompositeOp::DestinationIn => "destination-in",
        CompositeOp::DestinationOut => "destination-out",
        CompositeOp::DestinationAtop => "destination-atop",
        CompositeOp::Lighter => "lighter",
        CompositeOp::Copy => "copy",
        CompositeOp::Xor => "xor",
        CompositeOp::Multiply => "multiply",
        CompositeOp::Screen => "screen",
        CompositeOp::Overlay => "overlay",
        CompositeOp::Darken => "darken",
        CompositeOp::Lighten => "lighten",
        CompositeOp::ColorDodge => "color-dodge",
        CompositeOp::ColorBurn => "color-burn",
        CompositeOp::HardLight => "hard-light",
        CompositeOp::SoftLight => "soft-light",
        CompositeOp::Difference => "difference",
        CompositeOp::Exclusion => "exclusion",
        CompositeOp::Hue => "hue",
        CompositeOp::Saturation => "saturation",
        CompositeOp::Color => "color",
        CompositeOp::Luminosity => "luminosity",
    }
}

/// Install the `CanvasRenderingContext2D` members.
fn install_2d_context_proto(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // --- canvas backref ---
    let get = native_fn(ctx, "get canvas", 0, state, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        Ok(BoaValue::from(wrap_node(&node, ctx, state)))
    });
    define_accessor(proto, "canvas", Some(get), None, ctx)?;

    // --- rects ---
    set_method(proto, ctx, state, "fillRect", 4, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let (x, y, w, h) = (
            f32_arg(args, 0, ctx)?,
            f32_arg(args, 1, ctx)?,
            f32_arg(args, 2, ctx)?,
            f32_arg(args, 3, ctx)?,
        );
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.fill_rect(x, y, w, h);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "strokeRect", 4, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let (x, y, w, h) = (
            f32_arg(args, 0, ctx)?,
            f32_arg(args, 1, ctx)?,
            f32_arg(args, 2, ctx)?,
            f32_arg(args, 3, ctx)?,
        );
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.stroke_rect(x, y, w, h);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "clearRect", 4, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let (x, y, w, h) = (
            f32_arg(args, 0, ctx)?,
            f32_arg(args, 1, ctx)?,
            f32_arg(args, 2, ctx)?,
            f32_arg(args, 3, ctx)?,
        );
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.clear_rect(x, y, w, h);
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
        let (x, y) = (f32_arg(args, 0, ctx)?, f32_arg(args, 1, ctx)?);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.move_to(x, y);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "lineTo", 2, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let (x, y) = (f32_arg(args, 0, ctx)?, f32_arg(args, 1, ctx)?);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.line_to(x, y);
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
    set_method(
        proto,
        ctx,
        state,
        "quadraticCurveTo",
        4,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let v: Vec<f32> = (0..4).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
            with_surface(&node, state, ctx, |surface, _ctx| {
                surface.quadratic_curve_to(v[0], v[1], v[2], v[3]);
                Ok(BoaValue::undefined())
            })
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "bezierCurveTo",
        6,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let v: Vec<f32> = (0..6).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
            with_surface(&node, state, ctx, |surface, _ctx| {
                surface.bezier_curve_to(v[0], v[1], v[2], v[3], v[4], v[5]);
                Ok(BoaValue::undefined())
            })
        },
    );
    set_method(proto, ctx, state, "arc", 5, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let v: Vec<f32> = (0..5).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
        if v[2].is_finite() && v[2] < 0.0 {
            return Err(throw_named(ctx, "IndexSizeError", "arc radius must not be negative"));
        }
        let ccw = args.get(5).map(|a| a.to_boolean()).unwrap_or(false);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.arc(v[0], v[1], v[2], v[3], v[4], ccw);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "ellipse", 7, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let v: Vec<f32> = (0..7).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
        if (v[2].is_finite() && v[2] < 0.0) || (v[3].is_finite() && v[3] < 0.0) {
            return Err(throw_named(
                ctx,
                "IndexSizeError",
                "ellipse radii must not be negative",
            ));
        }
        let ccw = args.get(7).map(|a| a.to_boolean()).unwrap_or(false);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.ellipse(v[0], v[1], v[2], v[3], v[4], v[5], v[6], ccw);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "arcTo", 5, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let v: Vec<f32> = (0..5).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
        if v[4].is_finite() && v[4] < 0.0 {
            return Err(throw_named(
                ctx,
                "IndexSizeError",
                "arcTo radius must not be negative",
            ));
        }
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.arc_to(v[0], v[1], v[2], v[3], v[4]);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "rect", 4, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let v: Vec<f32> = (0..4).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.rect_path(v[0], v[1], v[2], v[3]);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "roundRect", 4, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let v: Vec<f32> = (0..4).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
        // Radii: number | {x,y} | array of those (1-4).
        let parse_radius = |value: &BoaValue, ctx: &mut Context| -> Result<(f32, f32), BoaError> {
            if let Some(obj) = value.as_object() {
                // DOMPointInit: missing/undefined x or y = 0.
                let component = |name: &str, ctx: &mut Context| -> Result<f32, BoaError> {
                    let v = obj.get(boa_engine::JsString::from(name), ctx)?;
                    if v.is_undefined() {
                        Ok(0.0)
                    } else {
                        Ok(v.to_number(ctx)? as f32)
                    }
                };
                Ok((component("x", ctx)?, component("y", ctx)?))
            } else {
                let r = value.to_number(ctx)? as f32;
                Ok((r, r))
            }
        };
        let mut radii_list: Vec<(f32, f32)> = Vec::new();
        match args.get(4) {
            None => radii_list.push((0.0, 0.0)),
            Some(value) => {
                if let Some(obj) = value.as_object() {
                    if let Ok(len) = obj.get(js_string!("length"), ctx) {
                        if let Some(len) = len.as_number() {
                            if len == 0.0 || len > 4.0 {
                                return Err(throw_named(
                                    ctx,
                                    "RangeError",
                                    "roundRect radii must have 1 to 4 entries",
                                ));
                            }
                            for i in 0..len as usize {
                                let item = obj.get(boa_engine::JsString::from(i.to_string()), ctx)?;
                                radii_list.push(parse_radius(&item, ctx)?);
                            }
                        } else {
                            radii_list.push(parse_radius(value, ctx)?);
                        }
                    } else {
                        radii_list.push(parse_radius(value, ctx)?);
                    }
                } else {
                    radii_list.push(parse_radius(value, ctx)?);
                }
            }
        }
        if radii_list
            .iter()
            .any(|(x, y)| (*x < 0.0 && x.is_finite()) || (*y < 0.0 && y.is_finite()))
        {
            return Err(throw_named(
                ctx,
                "RangeError",
                "roundRect radii must not be negative",
            ));
        }
        if radii_list.iter().any(|(x, y)| !x.is_finite() || !y.is_finite())
            || !v.iter().all(|n| n.is_finite())
        {
            return Ok(BoaValue::undefined());
        }
        let radii: [(f32, f32); 4] = match radii_list.len() {
            1 => [radii_list[0]; 4],
            2 => [radii_list[0], radii_list[1], radii_list[0], radii_list[1]],
            3 => [radii_list[0], radii_list[1], radii_list[2], radii_list[1]],
            _ => [radii_list[0], radii_list[1], radii_list[2], radii_list[3]],
        };
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.round_rect_path(v[0], v[1], v[2], v[3], radii);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "fill", 0, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let rule = fill_rule_arg(args, 0, ctx);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.fill_path_rule(rule);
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
    set_method(proto, ctx, state, "clip", 0, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let rule = fill_rule_arg(args, 0, ctx);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.clip_path(rule);
            Ok(BoaValue::undefined())
        })
    });
    set_method(
        proto,
        ctx,
        state,
        "isPointInPath",
        2,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let (x, y) = (f32_arg(args, 0, ctx)?, f32_arg(args, 1, ctx)?);
            let rule = fill_rule_arg(args, 2, ctx);
            with_surface(&node, state, ctx, |surface, _ctx| {
                Ok(js_bool(surface.is_point_in_path(x, y, rule)))
            })
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "isPointInStroke",
        2,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let (x, y) = (f32_arg(args, 0, ctx)?, f32_arg(args, 1, ctx)?);
            with_surface(&node, state, ctx, |surface, _ctx| {
                Ok(js_bool(surface.is_point_in_stroke(x, y)))
            })
        },
    );

    // --- save/restore/reset (style JS values mirrored) ---
    set_method(proto, ctx, state, "save", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        let key = surface_key(&node);
        let fill = get_from_refs(state, &format!("__canvas_fill_{key}"), ctx)
            .unwrap_or(BoaValue::undefined());
        let stroke = get_from_refs(state, &format!("__canvas_stroke_{key}"), ctx)
            .unwrap_or(BoaValue::undefined());
        let stack = get_from_refs(state, &format!("__canvas_style_stack_{key}"), ctx)
            .and_then(|v| v.as_object())
            .unwrap_or_else(|| JsArray::from_iter(Vec::<BoaValue>::new(), ctx).into());
        let len = stack
            .get(js_string!("length"), ctx)
            .ok()
            .and_then(|v| v.as_number())
            .unwrap_or(0.0) as usize;
        let pair = JsArray::from_iter([fill, stroke], ctx);
        let _ = stack.set(
            boa_engine::JsString::from(len.to_string()),
            BoaValue::from(pair),
            false,
            ctx,
        );
        store_in_refs(
            state,
            &format!("__canvas_style_stack_{key}"),
            BoaValue::from(stack),
            ctx,
        );
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.save();
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "restore", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        let key = surface_key(&node);
        if let Some(stack) = get_from_refs(state, &format!("__canvas_style_stack_{key}"), ctx)
            .and_then(|v| v.as_object())
        {
            let len = stack
                .get(js_string!("length"), ctx)
                .ok()
                .and_then(|v| v.as_number())
                .unwrap_or(0.0) as usize;
            if len > 0 {
                if let Ok(pair) =
                    stack.get(boa_engine::JsString::from((len - 1).to_string()), ctx)
                {
                    if let Some(pair) = pair.as_object() {
                        let fill = pair
                            .get(js_string!("0"), ctx)
                            .unwrap_or(BoaValue::undefined());
                        let stroke = pair
                            .get(js_string!("1"), ctx)
                            .unwrap_or(BoaValue::undefined());
                        store_in_refs(state, &format!("__canvas_fill_{key}"), fill, ctx);
                        store_in_refs(state, &format!("__canvas_stroke_{key}"), stroke, ctx);
                    }
                }
                let _ = stack.set(js_string!("length"), BoaValue::from((len - 1) as f64), false, ctx);
            }
        }
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.restore();
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "reset", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        let result = with_surface(&node, state, ctx, |surface, _ctx| {
            surface.reset();
            Ok(BoaValue::undefined())
        });
        clear_style_cache(&node, state, ctx);
        result
    });

    // --- transforms ---
    set_method(proto, ctx, state, "scale", 2, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let (sx, sy) = (f32_arg(args, 0, ctx)?, f32_arg(args, 1, ctx)?);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.scale(sx, sy);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "translate", 2, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let (tx, ty) = (f32_arg(args, 0, ctx)?, f32_arg(args, 1, ctx)?);
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.translate(tx, ty);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "rotate", 1, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let angle = f32_arg(args, 0, ctx)?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.rotate(angle);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "transform", 6, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let v: Vec<f32> = (0..6).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.transform(v[0], v[1], v[2], v[3], v[4], v[5]);
            Ok(BoaValue::undefined())
        })
    });
    set_method(
        proto,
        ctx,
        state,
        "setTransform",
        0,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            if args.is_empty() {
                return with_surface(&node, state, ctx, |surface, _ctx| {
                    surface.reset_transform();
                    Ok(BoaValue::undefined())
                });
            }
            if args.len() == 1 {
                if let Some((a, b, c, d, e, f)) = matrix_2d_components(args.first(), ctx)? {
                    return with_surface(&node, state, ctx, |surface, _ctx| {
                        surface.set_transform(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32);
                        Ok(BoaValue::undefined())
                    });
                }
                return Err(type_error("setTransform argument is not a DOMMatrixInit"));
            }
            let v: Vec<f32> = (0..6).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
            with_surface(&node, state, ctx, |surface, _ctx| {
                surface.set_transform(v[0], v[1], v[2], v[3], v[4], v[5]);
                Ok(BoaValue::undefined())
            })
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "resetTransform",
        0,
        |this, _args, state, ctx| {
            let node = this_ctx(this)?;
            with_surface(&node, state, ctx, |surface, _ctx| {
                surface.reset_transform();
                Ok(BoaValue::undefined())
            })
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "getTransform",
        0,
        |this, _args, state, ctx| {
            let node = this_ctx(this)?;
            // Through with_surface so a setAttribute resize
            // (state reset) is reflected, not the stale CTM.
            let mut components = (1.0f32, 0.0f32, 0.0f32, 1.0f32, 0.0f32, 0.0f32);
            with_surface(&node, state, ctx, |surface, _ctx| {
                components = surface.transform_components();
                Ok(BoaValue::undefined())
            })?;
            let (a, b, c, d, e, f) = components;
            Ok(BoaValue::from(wrap_matrix(
                ctx,
                state,
                matrix_from_2d(a as f64, b as f64, c as f64, d as f64, e as f64, f as f64),
            )?))
        },
    );

    // --- fillStyle / strokeStyle ---
    for (name, is_fill) in [("fillStyle", true), ("strokeStyle", false)] {
        let get = native_fn(
            ctx,
            &format!("get {name}"),
            0,
            state,
            move |this, _args, state, ctx| {
                let node = this_ctx(this)?;
                // Sync a setAttribute resize first: it resets
                // state and clears the cached style values, so
                // the getter must not return the stale gradient.
                with_surface(&node, state, ctx, |_surface, _ctx| {
                    Ok(BoaValue::undefined())
                })?;
                let key = surface_key(&node);
                let cache_key = if is_fill {
                    format!("__canvas_fill_{key}")
                } else {
                    format!("__canvas_stroke_{key}")
                };
                if let Some(cached) = get_from_refs(state, &cache_key, ctx) {
                    if !cached.is_undefined() {
                        return Ok(cached);
                    }
                }
                let color = state
                    .borrow()
                    .shared
                    .borrow()
                    .canvas_surfaces
                    .get(&key)
                    .map(|s| {
                        if is_fill {
                            s.fill_color()
                        } else {
                            s.stroke_color()
                        }
                    })
                    .unwrap_or(PaintColor::BLACK);
                Ok(js_str(&color_to_css(color)))
            },
        );
        let set = native_fn(
            ctx,
            &format!("set {name}"),
            1,
            state,
            move |this, args, state, ctx| {
                let node = this_ctx(this)?;
                let Some(value) = args.first() else {
                    return Ok(BoaValue::undefined());
                };
                let key = surface_key(&node);
                let cache_key = if is_fill {
                    format!("__canvas_fill_{key}")
                } else {
                    format!("__canvas_stroke_{key}")
                };
                // Gradient / pattern object?
                if let Some(obj) = value.as_object() {
                    if let Some(data) = obj.downcast_ref::<GradientData>() {
                        let spec = data.spec.clone();
                        let paint = if data.radial {
                            CanvasPaint::Radial(spec)
                        } else {
                            CanvasPaint::Linear(spec)
                        };
                        let result = with_surface(&node, state, ctx, |surface, _ctx| {
                            if is_fill {
                                surface.set_fill_paint(paint);
                            } else {
                                surface.set_stroke_paint(paint);
                            }
                            Ok(BoaValue::undefined())
                        });
                        if result.is_ok() {
                            store_in_refs(state, &cache_key, value.clone(), ctx);
                        }
                        return result;
                    }
                    if let Some(data) = obj.downcast_ref::<PatternData>() {
                        let paint = CanvasPaint::Pattern(data.spec.clone());
                        let result = with_surface(&node, state, ctx, |surface, _ctx| {
                            if is_fill {
                                surface.set_fill_paint(paint);
                            } else {
                                surface.set_stroke_paint(paint);
                            }
                            Ok(BoaValue::undefined())
                        });
                        if result.is_ok() {
                            store_in_refs(state, &cache_key, value.clone(), ctx);
                        }
                        return result;
                    }
                }
                let Some(color) = style_color(value, ctx)? else {
                    return Ok(BoaValue::undefined());
                };
                let result = with_surface(&node, state, ctx, |surface, _ctx| {
                    if is_fill {
                        surface.set_fill(color);
                    } else {
                        surface.set_stroke(color);
                    }
                    Ok(BoaValue::undefined())
                });
                if result.is_ok() {
                    store_in_refs(state, &cache_key, js_str(&color_to_css(color)), ctx);
                }
                result
            },
        );
        define_accessor(proto, name, Some(get), Some(set), ctx)?;
    }

    // --- numeric / enum state accessors ---
    macro_rules! num_accessor {
        ($name:literal, $get:expr, $set:expr) => {{
            let get_fn: fn(&CanvasSurface) -> f64 = $get;
            let set_fn: fn(&mut CanvasSurface, f64) = $set;
            let get = native_fn(ctx, concat!("get ", $name), 0, state, move |this, _args, state, ctx| {
                let node = this_ctx(this)?;
                with_surface(&node, state, ctx, |surface, _ctx| {
                    Ok(BoaValue::from(get_fn(surface)))
                })
            });
            let set = native_fn(ctx, concat!("set ", $name), 1, state, move |this, args, state, ctx| {
                let node = this_ctx(this)?;
                let v = num_arg(args, 0, ctx)?;
                with_surface(&node, state, ctx, |surface, _ctx| {
                    set_fn(surface, v);
                    Ok(BoaValue::undefined())
                })
            });
            define_accessor(proto, $name, Some(get), Some(set), ctx)?;
        }};
    }
    num_accessor!("lineWidth", |s: &CanvasSurface| s.line_width(), |s: &mut CanvasSurface, v| s.set_line_width(v));
    num_accessor!("miterLimit", |s: &CanvasSurface| s.miter_limit(), |s: &mut CanvasSurface, v| s.set_miter_limit(v));
    num_accessor!("lineDashOffset", |s: &CanvasSurface| s.dash_offset(), |s: &mut CanvasSurface, v| s.set_dash_offset(v));
    num_accessor!("globalAlpha", |s: &CanvasSurface| s.global_alpha(), |s: &mut CanvasSurface, v| s.set_global_alpha(v));

    macro_rules! str_accessor {
        ($name:literal, $get:expr, $set:expr) => {{
            let get_fn: fn(&CanvasSurface) -> &'static str = $get;
            let set_fn: fn(&mut CanvasSurface, &str) = $set;
            let get = native_fn(ctx, concat!("get ", $name), 0, state, move |this, _args, state, ctx| {
                let node = this_ctx(this)?;
                with_surface(&node, state, ctx, |surface, _ctx| {
                    Ok(js_str(get_fn(surface)))
                })
            });
            let set = native_fn(ctx, concat!("set ", $name), 1, state, move |this, args, state, ctx| {
                let node = this_ctx(this)?;
                let Some(value) = args.first() else {
                    return Ok(BoaValue::undefined());
                };
                let text = value.to_string(ctx)?.to_std_string_lossy();
                with_surface(&node, state, ctx, |surface, _ctx| {
                    set_fn(surface, &text);
                    Ok(BoaValue::undefined())
                })
            });
            define_accessor(proto, $name, Some(get), Some(set), ctx)?;
        }};
    }
    str_accessor!(
        "lineCap",
        |s: &CanvasSurface| match s.line_cap() {
            CanvasLineCap::Butt => "butt",
            CanvasLineCap::Round => "round",
            CanvasLineCap::Square => "square",
        },
        |s: &mut CanvasSurface, v: &str| match v {
            "butt" => s.set_line_cap(CanvasLineCap::Butt),
            "round" => s.set_line_cap(CanvasLineCap::Round),
            "square" => s.set_line_cap(CanvasLineCap::Square),
            _ => {}
        }
    );
    str_accessor!(
        "lineJoin",
        |s: &CanvasSurface| match s.line_join() {
            CanvasLineJoin::Miter => "miter",
            CanvasLineJoin::Round => "round",
            CanvasLineJoin::Bevel => "bevel",
        },
        |s: &mut CanvasSurface, v: &str| match v {
            "miter" => s.set_line_join(CanvasLineJoin::Miter),
            "round" => s.set_line_join(CanvasLineJoin::Round),
            "bevel" => s.set_line_join(CanvasLineJoin::Bevel),
            _ => {}
        }
    );
    str_accessor!(
        "globalCompositeOperation",
        |s: &CanvasSurface| composite_to_str(s.composite()),
        |s: &mut CanvasSurface, v: &str| {
            if let Some(op) = composite_from_str(v) {
                s.set_composite(op);
            }
        }
    );
    str_accessor!(
        "textAlign",
        |s: &CanvasSurface| match s.text_align() {
            TextAlign::Start => "start",
            TextAlign::End => "end",
            TextAlign::Left => "left",
            TextAlign::Right => "right",
            TextAlign::Center => "center",
        },
        |s: &mut CanvasSurface, v: &str| match v {
            "start" => s.set_text_align(TextAlign::Start),
            "end" => s.set_text_align(TextAlign::End),
            "left" => s.set_text_align(TextAlign::Left),
            "right" => s.set_text_align(TextAlign::Right),
            "center" => s.set_text_align(TextAlign::Center),
            _ => {}
        }
    );
    str_accessor!(
        "textBaseline",
        |s: &CanvasSurface| match s.text_baseline() {
            TextBaseline::Alphabetic => "alphabetic",
            TextBaseline::Top => "top",
            TextBaseline::Hanging => "hanging",
            TextBaseline::Middle => "middle",
            TextBaseline::Ideographic => "ideographic",
            TextBaseline::Bottom => "bottom",
        },
        |s: &mut CanvasSurface, v: &str| match v {
            "alphabetic" => s.set_text_baseline(TextBaseline::Alphabetic),
            "top" => s.set_text_baseline(TextBaseline::Top),
            "hanging" => s.set_text_baseline(TextBaseline::Hanging),
            "middle" => s.set_text_baseline(TextBaseline::Middle),
            "ideographic" => s.set_text_baseline(TextBaseline::Ideographic),
            "bottom" => s.set_text_baseline(TextBaseline::Bottom),
            _ => {}
        }
    );

    // imageSmoothingEnabled (bool)
    {
        let get = native_fn(
            ctx,
            "get imageSmoothingEnabled",
            0,
            state,
            |this, _args, state, ctx| {
                let node = this_ctx(this)?;
                with_surface(&node, state, ctx, |surface, _ctx| {
                    Ok(js_bool(surface.smoothing()))
                })
            },
        );
        let set = native_fn(
            ctx,
            "set imageSmoothingEnabled",
            1,
            state,
            |this, args, state, ctx| {
                let node = this_ctx(this)?;
                let v = args.first().map(|a| a.to_boolean()).unwrap_or(false);
                with_surface(&node, state, ctx, |surface, _ctx| {
                    surface.set_smoothing(v);
                    Ok(BoaValue::undefined())
                })
            },
        );
        define_accessor(proto, "imageSmoothingEnabled", Some(get), Some(set), ctx)?;
    }

    // font
    {
        let get = native_fn(ctx, "get font", 0, state, |this, _args, state, ctx| {
            let node = this_ctx(this)?;
            with_surface(&node, state, ctx, |surface, _ctx| {
                Ok(js_str(&surface.font().raw.clone()))
            })
        });
        let set = native_fn(ctx, "set font", 1, state, |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let Some(value) = args.first() else {
                return Ok(BoaValue::undefined());
            };
            let text = value.to_string(ctx)?.to_std_string_lossy();
            let Some(font) = parse_canvas_font(&text) else {
                return Ok(BoaValue::undefined());
            };
            with_surface(&node, state, ctx, |surface, _ctx| {
                surface.set_font(font);
                Ok(BoaValue::undefined())
            })
        });
        define_accessor(proto, "font", Some(get), Some(set), ctx)?;
    }

    // --- dash ---
    set_method(proto, ctx, state, "setLineDash", 1, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        let Some(obj) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error("setLineDash argument is not a sequence"));
        };
        let len = obj
            .get(js_string!("length"), ctx)?
            .to_number(ctx)?;
        if !len.is_finite() || len < 0.0 {
            return Err(type_error("setLineDash argument is not a sequence"));
        }
        let mut dash: Vec<f64> = Vec::new();
        for i in 0..len as usize {
            let item = obj.get(boa_engine::JsString::from(i.to_string()), ctx)?;
            let v = item.to_number(ctx)?;
            if !v.is_finite() || v < 0.0 {
                return Err(throw_named(
                    ctx,
                    "NotSupportedError",
                    "setLineDash values must be finite and non-negative",
                ));
            }
            dash.push(v);
        }
        if dash.len() % 2 == 1 {
            let doubled = dash.clone();
            dash.extend(doubled);
        }
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.set_dash(dash);
            Ok(BoaValue::undefined())
        })
    });
    set_method(proto, ctx, state, "getLineDash", 0, |this, _args, state, ctx| {
        let node = this_ctx(this)?;
        with_surface(&node, state, ctx, |surface, ctx| {
            let values: Vec<BoaValue> = surface
                .dash()
                .iter()
                .map(|v| BoaValue::from(*v))
                .collect();
            Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
        })
    });

    // --- gradients / patterns ---
    set_method(
        proto,
        ctx,
        state,
        "createLinearGradient",
        4,
        |this, args, state, ctx| {
            let _node = this_ctx(this)?;
            let v: Vec<f32> = (0..4).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
            if !v.iter().all(|n| n.is_finite()) {
                return Err(throw_named(
                    ctx,
                    "NotSupportedError",
                    "createLinearGradient arguments must be finite",
                ));
            }
            let spec = Rc::new(RefCell::new(GradientSpec {
                x0: v[0],
                y0: v[1],
                r0: 0.0,
                x1: v[2],
                y1: v[3],
                r1: 0.0,
                stops: Vec::new(),
            }));
            make_gradient_object(spec, false, ctx, state)
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "createRadialGradient",
        6,
        |this, args, state, ctx| {
            let _node = this_ctx(this)?;
            let v: Vec<f32> = (0..6).map(|i| f32_arg(args, i, ctx)).collect::<Result<_, _>>()?;
            if !v.iter().all(|n| n.is_finite()) {
                return Err(throw_named(
                    ctx,
                    "NotSupportedError",
                    "createRadialGradient arguments must be finite",
                ));
            }
            if v[2] < 0.0 || v[5] < 0.0 {
                return Err(throw_named(
                    ctx,
                    "IndexSizeError",
                    "createRadialGradient radii must not be negative",
                ));
            }
            let spec = Rc::new(RefCell::new(GradientSpec {
                x0: v[0],
                y0: v[1],
                r0: v[2],
                x1: v[3],
                y1: v[4],
                r1: v[5],
                stops: Vec::new(),
            }));
            make_gradient_object(spec, true, ctx, state)
        },
    );
    set_method(
        proto,
        ctx,
        state,
        "createPattern",
        2,
        |this, args, state, ctx| {
            let _node = this_ctx(this)?;
            let repetition = match args.get(1) {
                None => "repeat".to_string(),
                Some(v) if v.is_null() || v.is_undefined() => "repeat".to_string(),
                Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            };
            let repeat = match repetition.as_str() {
                "repeat" | "" => PatternRepeat::Repeat,
                "repeat-x" => PatternRepeat::RepeatX,
                "repeat-y" => PatternRepeat::RepeatY,
                "no-repeat" => PatternRepeat::NoRepeat,
                _ => {
                    return Err(throw_named(
                        ctx,
                        "SyntaxError",
                        "createPattern repetition is not a valid value",
                    ))
                }
            };
            match resolve_image_source(args.first(), state, ctx, true)? {
                ImageSource::Pending => Ok(BoaValue::null()),
                ImageSource::Ready(width, height, rgba) => {
                    if width == 0 || height == 0 {
                        return Ok(BoaValue::null());
                    }
                    make_pattern_object(
                        Rc::new(PatternSpec {
                            width,
                            height,
                            rgba,
                            repeat,
                        }),
                        ctx,
                        state,
                    )
                }
            }
        },
    );

    // --- images ---
    set_method(proto, ctx, state, "drawImage", 3, |this, args, state, ctx| {
        let node = this_ctx(this)?;
        if !matches!(args.len(), 3 | 5 | 9) {
            return Err(type_error(
                "drawImage requires 3, 5, or 9 arguments",
            ));
        }
        let (src_w, src_h, rgba) = match resolve_image_source(args.first(), state, ctx, false)? {
            ImageSource::Pending => return Ok(BoaValue::undefined()),
            ImageSource::Ready(w, h, rgba) => (w, h, rgba),
        };
        let nums: Vec<f32> = (1..args.len())
            .map(|i| f32_arg(args, i, ctx))
            .collect::<Result<_, _>>()?;
        if !nums.iter().all(|n| n.is_finite()) {
            return Ok(BoaValue::undefined());
        }
        let (sx, sy, sw, sh, dx, dy, dw, dh) = match args.len() {
            3 => (
                0.0,
                0.0,
                src_w as f32,
                src_h as f32,
                nums[0],
                nums[1],
                src_w as f32,
                src_h as f32,
            ),
            5 => (
                0.0,
                0.0,
                src_w as f32,
                src_h as f32,
                nums[0],
                nums[1],
                nums[2],
                nums[3],
            ),
            _ => {
                if nums[2] == 0.0 || nums[3] == 0.0 {
                    return Err(throw_named(
                        ctx,
                        "IndexSizeError",
                        "drawImage source width/height must not be zero",
                    ));
                }
                (
                    nums[0], nums[1], nums[2], nums[3], nums[4], nums[5], nums[6], nums[7],
                )
            }
        };
        with_surface(&node, state, ctx, |surface, _ctx| {
            surface.draw_image(src_w, src_h, &rgba, sx, sy, sw, sh, dx, dy, dw, dh);
            Ok(BoaValue::undefined())
        })
    });

    set_method(
        proto,
        ctx,
        state,
        "createImageData",
        1,
        |this, args, state, ctx| {
            let _node = this_ctx(this)?;
            // (imagedata) or (width, height).
            if args.len() == 1 {
                let (w, h, _bytes) = image_data_arg(args.first(), ctx)?;
                return make_image_data_object(w, h, vec![0u8; (w as usize) * (h as usize) * 4], ctx, state);
            }
            let w = num_arg(args, 0, ctx)?;
            let h = num_arg(args, 1, ctx)?;
            if w == 0.0 || h == 0.0 || !w.is_finite() || !h.is_finite() {
                return Err(throw_named(
                    ctx,
                    "IndexSizeError",
                    "createImageData width/height must not be zero",
                ));
            }
            let (w, h) = (w.abs() as u32, h.abs() as u32);
            if (w as u64) * (h as u64) > MAX_IMAGE_DATA_PIXELS {
                return Err(throw_named(
                    ctx,
                    "RangeError",
                    "createImageData exceeds the pixel cap",
                ));
            }
            let _ = state;
            make_image_data_object(w, h, vec![0u8; (w as usize) * (h as usize) * 4], ctx, state)
        },
    );

    set_method(
        proto,
        ctx,
        state,
        "getImageData",
        4,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let mut sx = int_arg(args, 0, ctx)?;
            let mut sy = int_arg(args, 1, ctx)?;
            let mut sw = int_arg(args, 2, ctx)?;
            let mut sh = int_arg(args, 3, ctx)?;
            if sw == 0 || sh == 0 {
                return Err(throw_named(
                    ctx,
                    "IndexSizeError",
                    "getImageData width/height must not be zero",
                ));
            }
            if sw < 0 {
                sx += sw;
                sw = -sw;
            }
            if sh < 0 {
                sy += sh;
                sh = -sh;
            }
            let (sw_u, sh_u) = (sw as u32, sh as u32);
            // Extract bytes inside `with_surface`, build the
            // JS object outside it: `make_image_data_object`
            // reads the refs root, and `with_surface` holds
            // `state` mutably borrowed across the closure.
            let mut bytes: Option<Vec<u8>> = None;
            with_surface(&node, state, ctx, |surface, _ctx| {
                bytes = surface.image_data(sx, sy, sw_u, sh_u);
                Ok(BoaValue::undefined())
            })?;
            let Some(bytes) = bytes else {
                return Err(throw_named(
                    ctx,
                    "RangeError",
                    &format!(
                        "getImageData {sw_u}×{sh_u} exceeds the {MAX_IMAGE_DATA_PIXELS}-pixel cap"
                    ),
                ));
            };
            make_image_data_object(sw_u, sh_u, bytes, ctx, state)
        },
    );

    set_method(
        proto,
        ctx,
        state,
        "putImageData",
        3,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let (w, h, bytes) = image_data_arg(args.first(), ctx)?;
            let dx = int_arg(args, 1, ctx)?;
            let dy = int_arg(args, 2, ctx)?;
            let dirty = if args.len() >= 7 {
                Some((
                    int_arg(args, 3, ctx)?,
                    int_arg(args, 4, ctx)?,
                    int_arg(args, 5, ctx)?,
                    int_arg(args, 6, ctx)?,
                ))
            } else {
                None
            };
            with_surface(&node, state, ctx, |surface, _ctx| {
                surface.put_image_data(w, h, &bytes, dx, dy, dirty);
                Ok(BoaValue::undefined())
            })
        },
    );

    // --- text ---
    set_method(
        proto,
        ctx,
        state,
        "measureText",
        1,
        |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let text = match args.first() {
                Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
                None => String::new(),
            };
            with_surface(&node, state, ctx, |surface, ctx| {
                let width = surface.measure_text(&text);
                let size = surface.font().size;
                let mut obj = ObjectInitializer::new(ctx);
                for (name, value) in [
                    ("width", width),
                    ("actualBoundingBoxLeft", 0.0),
                    ("actualBoundingBoxRight", width),
                    ("actualBoundingBoxAscent", size * 0.8),
                    ("actualBoundingBoxDescent", size * 0.2),
                    ("fontBoundingBoxAscent", size * 0.8),
                    ("fontBoundingBoxDescent", size * 0.2),
                    ("alphabeticBaseline", 0.0),
                    ("hangingBaseline", size * 0.64),
                    ("ideographicBaseline", -size * 0.2),
                ] {
                    obj.property(
                        boa_engine::JsString::from(name),
                        BoaValue::from(value as f64),
                        Attribute::ENUMERABLE,
                    );
                }
                Ok(BoaValue::from(obj.build()))
            })
        },
    );
    for (name, stroke) in [("fillText", false), ("strokeText", true)] {
        set_method(proto, ctx, state, name, 3, move |this, args, state, ctx| {
            let node = this_ctx(this)?;
            let text = match args.first() {
                Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
                None => String::new(),
            };
            let x = f32_arg(args, 1, ctx)?;
            let y = f32_arg(args, 2, ctx)?;
            let max_width = match args.get(3) {
                Some(v) if !v.is_undefined() => Some(v.to_number(ctx)? as f32),
                _ => None,
            };
            with_surface(&node, state, ctx, |surface, _ctx| {
                if stroke {
                    surface.stroke_text(&text, x, y, max_width);
                } else {
                    surface.fill_text(&text, x, y, max_width);
                }
                Ok(BoaValue::undefined())
            })
        });
    }

    Ok(())
}

/// `width` / `height` IDL accessors on the canvas prototype:
/// reflect the attributes (default 300×150). A valid setter
/// write resets the bitmap and drawing state — including a
/// same-value write, per spec (`canvas.width = canvas.width`
/// is the classic clear idiom). An oversize resize of a live
/// surface throws `RangeError` and leaves the attribute
/// untouched (documented cap deviation, M85 shape).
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
        // is ignored (never throws, never clamps) — M85 shape.
        if !v.is_finite() || v < 0.0 || v > 2_147_483_647.0 {
            return Ok(BoaValue::undefined());
        }
        let value = v.floor() as u32;
        let (attr_w, attr_h) = canvas_attr_size(&node);
        let (nw, nh) = if name == "width" {
            (value, attr_h)
        } else {
            (attr_w, value)
        };
        {
            let borrowed = state.borrow_mut();
            let mut shared = borrowed.shared.borrow_mut();
            let key = surface_key(&node);
            if let Some(surface) = shared.canvas_surfaces.get_mut(&key) {
                if nw == surface.width() && nh == surface.height() {
                    surface.reset();
                } else if !surface.ensure_size(nw, nh) {
                    return Err(throw_named(
                        ctx,
                        "RangeError",
                        &format!("canvas size {nw}×{nh} exceeds the {MAX_PIXELS}-pixel cap"),
                    ));
                }
            }
        }
        node.borrow_mut().set_attribute(name, &value.to_string());
        {
            let borrowed = state.borrow_mut();
            let mut shared = borrowed.shared.borrow_mut();
            shared.mutated = true;
            shared.canvas_bitmaps_dirty = true;
        }
        clear_style_cache(&node, state, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, name, Some(get), Some(set), ctx)
}

/// Install the `HTMLCanvasElement` members on the `canvas`
/// prototype: `width` / `height`, `getContext`, `toDataURL`,
/// `toBlob` (M240). Also builds the 2d context prototype once
/// and stores it in `__veyra_refs` as `__canvas_2d_proto`.
pub(crate) fn install_canvas_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    install_size_accessor(proto, "width", ctx, state)?;
    install_size_accessor(proto, "height", ctx, state)?;
    ensure_canvas_protos(ctx, state)?;

    let ctx_proto = ObjectInitializer::new(ctx).build();
    install_2d_context_proto(&ctx_proto, ctx, state)?;
    store_in_refs(
        state,
        "__canvas_2d_proto",
        BoaValue::from(ctx_proto),
        ctx,
    );

    set_method(proto, ctx, state, "getContext", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let Some(kind_value) = args.first() else {
            return Err(type_error(
                "getContext requires a context type argument",
            ));
        };
        let kind = kind_value.to_string(ctx)?.to_std_string_lossy();
        // Only `'2d'` exists — `'webgl'` / `'webgl2'` /
        // anything else returns `null` (options ignored).
        if kind != "2d" {
            return Ok(BoaValue::null());
        }
        let key = surface_key(&node);
        if let Some(existing) = get_from_refs(state, &format!("__canvas_ctx_{key}"), ctx) {
            if !existing.is_undefined() {
                return Ok(existing);
            }
        }
        // The surface must exist before the first draw — an
        // oversize canvas throws `RangeError` here.
        with_surface(&node, state, ctx, |_surface, _ctx| Ok(BoaValue::undefined()))?;
        let Some(ctx_proto) =
            get_from_refs(state, "__canvas_2d_proto", ctx).and_then(|v| v.as_object())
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

    // Always PNG (no JPEG/WebP encoder); type argument ignored.
    set_method(proto, ctx, state, "toDataURL", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let (w, h) = canvas_attr_size(&node);
        if w == 0 || h == 0 {
            return Ok(js_str("data:,"));
        }
        let mut png: Vec<u8> = Vec::new();
        with_surface(&node, state, ctx, |surface, _ctx| {
            png = surface.to_png_bytes();
            Ok(BoaValue::undefined())
        })?;
        Ok(js_str(&format!(
            "data:image/png;base64,{}",
            base64_encode(&png)
        )))
    });

    // `toBlob(callback, type?, quality?)`: async delivery via
    // a generic job (the queueMicrotask vehicle). Always PNG;
    // a zero-size canvas delivers `null`, per spec.
    set_method(proto, ctx, state, "toBlob", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let Some(callback) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error("toBlob requires a callback function"));
        };
        if JsFunction::from_object(callback.clone()).is_none() {
            return Err(type_error("toBlob requires a callback function"));
        }
        let (w, h) = canvas_attr_size(&node);
        let png: Option<Vec<u8>> = if w == 0 || h == 0 {
            None
        } else {
            let mut bytes: Vec<u8> = Vec::new();
            with_surface(&node, state, ctx, |surface, _ctx| {
                bytes = surface.to_png_bytes();
                Ok(BoaValue::undefined())
            })?;
            Some(bytes)
        };
        let ref_id = next_ref_id(state);
        store_in_refs(
            state,
            &format!("__cb_{ref_id}"),
            BoaValue::from(callback),
            ctx,
        );
        let state2 = state.clone();
        let realm = ctx.realm().clone();
        ctx.enqueue_job(
            boa_engine::job::GenericJob::new(
                move |ctx: &mut Context| {
                    let value = match png {
                        Some(bytes) => make_blob_object(
                            Rc::new(bytes),
                            "image/png".to_string(),
                            ctx,
                            &state2,
                        )
                        .map(BoaValue::from)
                        .unwrap_or_else(|_| BoaValue::null()),
                        None => BoaValue::null(),
                    };
                    let result = call_stored_callback_thrown(
                        ctx,
                        &state2,
                        ref_id,
                        &BoaValue::undefined(),
                        &[value],
                    );
                    if let Err((err, thrown)) = result {
                        crate::events::record_and_report_callback_error(
                            ctx, &state2, err, thrown,
                        );
                    }
                    state2.borrow_mut().host_jobs_run += 1;
                    delete_from_refs(&state2, &format!("__cb_{ref_id}"), ctx);
                    Ok(BoaValue::undefined())
                },
                realm,
            )
            .into(),
        );
        Ok(BoaValue::undefined())
    });

    Ok(())
}

/// WebIDL `unsigned long` conversion (modulo 2^32;
/// non-finite → 0).
fn webidl_u32(v: f64) -> u32 {
    if !v.is_finite() {
        return 0;
    }
    v.trunc().rem_euclid(4_294_967_296.0) as u32
}

/// An illegal-constructor interface object (`CanvasGradient`
/// and friends): instances come from the canvas API, never
/// from `new`.
fn install_illegal_ctor(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
    proto: &JsObject,
) -> Result<(), JsError> {
    let native = make_native(state, move |_this, _args, _state, _ctx| {
        Err(type_error(&format!("Illegal constructor: {name}")))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    global
        .set(boa_engine::JsString::from(name), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// Canvas globals (M240): the `ImageData` constructor
/// (`(width, height)` and `(data, width, height?)`; settings
/// argument accepted and ignored — colour space is always
/// sRGB) plus the illegal-constructor interface objects for
/// the context / gradient / pattern prototypes.
pub(crate) fn install_canvas_globals(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    ensure_canvas_protos(ctx, state)?;

    let image_data_proto = ObjectInitializer::new(ctx).build();
    store_in_refs(
        state,
        "__image_data_proto",
        BoaValue::from(image_data_proto.clone()),
        ctx,
    );
    let native = make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'ImageData': Please use the 'new' operator.",
            ));
        }
        let Some(first) = args.first() else {
            return Err(type_error(
                "Failed to construct 'ImageData': 2 arguments required.",
            ));
        };
        // (data, width, height?) overload.
        if let Some(obj) = first.as_object() {
            if JsUint8ClampedArray::from_object(obj).is_ok() {
                let bytes = typed_array_bytes(first, ctx).unwrap_or_default();
                if bytes.len() % 4 != 0 {
                    return Err(throw_named(
                        ctx,
                        "IndexSizeError",
                        "ImageData data length must be a multiple of 4",
                    ));
                }
                let Some(width_value) = args.get(1) else {
                    return Err(type_error(
                        "Failed to construct 'ImageData': width is required with data.",
                    ));
                };
                let width = webidl_u32(width_value.to_number(ctx)?);
                if width == 0 {
                    return Err(throw_named(
                        ctx,
                        "IndexSizeError",
                        "ImageData width must not be zero",
                    ));
                }
                let pixels = (bytes.len() / 4) as u64;
                if pixels % (width as u64) != 0 {
                    return Err(throw_named(
                        ctx,
                        "IndexSizeError",
                        "ImageData data length does not match width",
                    ));
                }
                let height = pixels / (width as u64);
                if height == 0 {
                    return Err(throw_named(
                        ctx,
                        "IndexSizeError",
                        "ImageData height must not be zero",
                    ));
                }
                // Optional height (a number); a settings
                // object in this position is ignored.
                if let Some(hv) = args.get(2) {
                    if hv.is_number() {
                        let given = webidl_u32(hv.to_number(ctx)?) as u64;
                        if given != height {
                            return Err(throw_named(
                                ctx,
                                "IndexSizeError",
                                "ImageData data length does not match width/height",
                            ));
                        }
                    }
                }
                if (width as u64) * height > MAX_IMAGE_DATA_PIXELS {
                    return Err(throw_named(
                        ctx,
                        "RangeError",
                        "ImageData exceeds the pixel cap",
                    ));
                }
                return make_image_data_object_with_data(
                    width,
                    height as u32,
                    bytes,
                    Some(first.clone()),
                    ctx,
                    state,
                );
            }
            if typed_array_bytes(first, ctx).is_some() {
                return Err(type_error(
                    "ImageData data must be a Uint8ClampedArray",
                ));
            }
        }
        // (width, height) overload.
        let Some(height_value) = args.get(1) else {
            return Err(type_error(
                "Failed to construct 'ImageData': 2 arguments required.",
            ));
        };
        let width = webidl_u32(first.to_number(ctx)?);
        let height = webidl_u32(height_value.to_number(ctx)?);
        if width == 0 || height == 0 {
            return Err(throw_named(
                ctx,
                "IndexSizeError",
                "ImageData width/height must not be zero",
            ));
        }
        if (width as u64) * (height as u64) > MAX_IMAGE_DATA_PIXELS {
            return Err(throw_named(
                ctx,
                "RangeError",
                "ImageData exceeds the pixel cap",
            ));
        }
        make_image_data_object(
            width,
            height,
            vec![0u8; (width as usize) * (height as usize) * 4],
            ctx,
            state,
        )
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("ImageData")
        .length(2)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(
            js_string!("prototype"),
            image_data_proto.clone(),
            false,
            ctx,
        );
        let _ = image_data_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    global
        .set(js_string!("ImageData"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    for (name, key) in [
        ("CanvasRenderingContext2D", "__canvas_2d_proto"),
        ("CanvasGradient", "__canvas_gradient_proto"),
        ("CanvasPattern", "__canvas_pattern_proto"),
    ] {
        if let Some(proto) = get_from_refs(state, key, ctx).and_then(|v| v.as_object()) {
            install_illegal_ctor(global, ctx, state, name, &proto)?;
        }
    }
    Ok(())
}
