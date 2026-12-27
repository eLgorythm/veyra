//! `HTMLMediaElement` / `HTMLAudioElement` / `HTMLVideoElement`
//! surface — Tier 1 (M147). NO decoding, NO timeline, NO
//! network: the element exists, its IDL surface reads honestly,
//! and `play()` rejects `NotSupportedError` (there is nothing
//! to play through). A named follow-up covers a real timeline
//! + decode; this module is the honest floor, not a fake.
//!
//! Pinned values (the gate asserts each one):
//! - `networkState`: `NETWORK_EMPTY` (0) with no (or empty)
//!   `src`; `NETWORK_NO_SOURCE` (3) with a `src` — present
//!   but unloadable, since nothing ever loads. (Plan §1.5 had
//!   the names swapped; the HTML Standard mapping above is
//!   the correct one.)
//! - `readyState`: `HAVE_NOTHING` (0); `duration`: NaN;
//!   `paused`: true; `ended`: false; `currentTime`: 0
//!   (the setter is a no-op); `error`: null.
//! - `volume` / `playbackRate` / `defaultPlaybackRate`:
//!   per-element state in `SharedDocState.media_state` (the
//!   `input_state` precedent), defaults 1 / 1 / 1. `volume`
//!   clamps to [0, 1] (plan-pinned; a NaN write is ignored
//!   — the spec would throw `IndexSizeError` for an
//!   out-of-range value, a deliberate deviation recorded
//!   here so the surface never throws for a plain set).
//! - `muted` / `loop` / `autoplay` / `controls`: reflect
//!   boolean attributes; `preload`: reflects the attribute
//!   (`""` when absent); `src`: reflects the attribute (the
//!   setter writes the attribute only — no fetch, the `img`
//!   precedent); `currentSrc`: the `src` resolved against
//!   the document URL (`""` with no `src`).
//! - `play()`: a Promise rejected with `NotSupportedError`;
//!   `pause()` / `load()`: no-ops; `canPlayType()`: `""`
//!   for every input (no codecs exist to answer with).
//! - Video extras: `width` / `height` / `videoWidth` /
//!   `videoHeight` = 0; `poster` reflects the attribute.
//! - Constants on the prototype AND the constructor (the
//!   XHR precedent): `NETWORK_*` 0–3, `HAVE_*` 0–4.
//!
//! No statics, no `OnceLock` (M41/M42 isolation). The video /
//! audio prototypes chain through the media prototype (the
//! constructor loop builds the media proto first), so
//! `video instanceof HTMLMediaElement` holds.
//!
//! M257 media batch: `TimeRanges` (buffered/seekable/played,
//! zero ranges — nothing loads), `seeking` false, `fastSeek`
//! no-op, `crossOrigin` reflection (no media fetch to wire
//! CORS into), `defaultMuted` reflects the attribute while
//! `muted` is IDL state seeded from it, volume/rate/muted
//! changes queue `volumechange`/`ratechange`, text tracks
//! via `addTextTrack` (+ `addtrack` event, `VTTCue` cues),
//! audio/video track lists honestly empty, `sinkId` "" with
//! `setSinkId` rejecting, `remote` RemotePlayback
//! disconnected, `srcObject` null-only, video
//! `playsInline`/`disablePictureInPicture` reflect and
//! `requestPictureInPicture` rejects. `MediaError` type +
//! constants exist; `error` stays null. No `MediaStream`,
//! no `getUserMedia` — absent, never faked.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{js_string, Context, JsData, JsObject, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_dom::NodeRef;

use crate::bindings::{
    arg_string, define_accessor, define_data, get_from_refs, js_bool, js_str, make_native,
    mark_mutated, named_error, native_fn, promise_reject, promise_resolve, resolve_url_input,
    set_method, store_in_refs, this_is_constructed, this_node, throw_named, type_error, wrap_node,
};
use crate::runtime::{boa_error_to_js, HostState, JsError, MediaState, TextCueState};

/// The media constants: `NETWORK_*` 0–3, `HAVE_*` 0–4.
pub(crate) const MEDIA_CONSTANTS: [(&str, u8); 9] = [
    ("NETWORK_EMPTY", 0),
    ("NETWORK_IDLE", 1),
    ("NETWORK_LOADING", 2),
    ("NETWORK_NO_SOURCE", 3),
    ("HAVE_NOTHING", 0),
    ("HAVE_METADATA", 1),
    ("HAVE_CURRENT_DATA", 2),
    ("HAVE_FUTURE_DATA", 3),
    ("HAVE_ENOUGH_DATA", 4),
];

/// Per-element media state (the `ensure_input_state`
/// precedent): lazily created on first access, keyed by node
/// pointer in `SharedDocState.media_state`.
fn ensure_media_state(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> MediaState {
    let key = Rc::as_ptr(node) as usize;
    if let Some(s) = state.borrow().shared.borrow().media_state.get(&key) {
        return s.clone();
    }
    let s = MediaState::default();
    state
        .borrow_mut()
        .shared
        .borrow_mut()
        .media_state
        .insert(key, s.clone());
    s
}

/// Write back a (possibly edited) media state.
fn set_media_state(node: &NodeRef, state: &Rc<RefCell<HostState>>, s: MediaState) {
    let key = Rc::as_ptr(node) as usize;
    state
        .borrow_mut()
        .shared
        .borrow_mut()
        .media_state
        .insert(key, s);
}

/// The element's `src`, resolved to an absolute URL, or
/// `None` when there is no `src` attribute or it is empty
/// (the `img_src_url` precedent in bindings.rs).
fn media_src_url(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> Option<String> {
    let src = node.borrow().get_attribute("src").map(|s| s.to_string())?;
    if src.is_empty() {
        return None;
    }
    Some(
        resolve_url_input(&src, None, state)
            .map(|u| u.to_display())
            .unwrap_or(src),
    )
}

/// Queue a simple media event (`volumechange` /
/// `ratechange`) on the element as a microtask job (M257):
/// the spec queues a task; the microtask vehicle is the
/// recorded deviation, ordering vs script is preserved.
fn queue_media_event(
    node: &NodeRef,
    event_type: &'static str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    let node = node.clone();
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                let global = ctx.global_object();
                if let Ok(ctor) = global.get(js_string!("Event"), ctx) {
                    if let Some(ctor_fn) = ctor.as_object().and_then(JsFunction::from_object) {
                        if let Ok(event) =
                            ctor_fn.construct(&[js_str(event_type)], None, ctx)
                        {
                            let target = wrap_node(&node, ctx, &state2);
                            if let Ok(dispatch) =
                                target.get(js_string!("dispatchEvent"), ctx)
                            {
                                if let Some(f) =
                                    dispatch.as_object().and_then(JsFunction::from_object)
                                {
                                    let _ = f.call(
                                        &BoaValue::from(target),
                                        &[BoaValue::from(event)],
                                        ctx,
                                    );
                                }
                            }
                        }
                    }
                }
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// A string attribute reflected as-is (`""` when absent).
fn attr_or_empty(node: &NodeRef, name: &str) -> String {
    node.borrow()
        .get_attribute(name)
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// Install a boolean-attribute reflector (`muted`, `loop`,
/// `autoplay`, `controls`): presence is `true`; the setter
/// adds (empty value) or removes the attribute.
fn install_bool_attr(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        // Bind first: a `node.borrow()` temporary in the tail
        // expression would outlive `node` itself (E0597).
        let present = node.borrow().get_attribute(name).is_some();
        Ok(js_bool(present))
    });
    let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, _ctx| {
        let node = this_node(this)?;
        let on = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        if on {
            node.borrow_mut().set_attribute(name, "");
        } else {
            node.borrow_mut().remove_attribute(name);
        }
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, name, Some(get), Some(set), ctx)
}

/// Install a string-attribute reflector (`src`, `preload`,
/// `poster`): the getter reads the attribute (`""` when
/// absent); the setter writes it (and marks the DOM mutated).
fn install_string_attr(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&attr_or_empty(&node, name)))
    });
    let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute(name, &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, name, Some(get), Some(set), ctx)
}

/// Install a per-element numeric state member (`volume`,
/// `playbackRate`, `defaultPlaybackRate`): the getter reads
/// `SharedDocState.media_state`; the setter writes it back.
/// `volume` clamps to [0, 1] and ignores NaN (see the module
/// docs); the rates store the converted number as-is.
fn install_number_state(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let s = ensure_media_state(&node, state);
        let value = match name {
            "volume" => s.volume,
            "playbackRate" => s.playback_rate,
            _ => s.default_playback_rate,
        };
        Ok(BoaValue::from(value))
    });
    let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        let Some(arg) = args.first() else {
            return Ok(BoaValue::undefined());
        };
        let num = arg.to_number(ctx)?;
        if num.is_nan() {
            // A NaN write is ignored (never stored).
            return Ok(BoaValue::undefined());
        }
        let mut s = ensure_media_state(&node, state);
        // M257: volumechange / ratechange fire on an actual
        // change (queued, see queue_media_event).
        let event = match name {
            "volume" => {
                let v = num.clamp(0.0, 1.0);
                let changed = v != s.volume;
                s.volume = v;
                changed.then_some("volumechange")
            }
            "playbackRate" => {
                let changed = num != s.playback_rate;
                s.playback_rate = num;
                changed.then_some("ratechange")
            }
            _ => {
                s.default_playback_rate = num;
                None
            }
        };
        set_media_state(&node, state, s);
        if let Some(event_type) = event {
            queue_media_event(&node, event_type, state, ctx);
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, name, Some(get), Some(set), ctx)
}

/// Install the shared `HTMLMediaElement` members on a
/// prototype: the media proto itself, and (through the
/// prototype chain) the audio + video protos.
pub(crate) fn install_media_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    install_string_attr(proto, ctx, state, "src")?;
    // `currentSrc`: the `src` resolved against the document
    // URL (`""` with no `src`); read-only.
    let get = native_fn(ctx, "get currentSrc", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&media_src_url(&node, state).unwrap_or_default()))
    });
    define_accessor(proto, "currentSrc", Some(get), None, ctx)?;
    // `currentTime`: 0, and the setter is a no-op (no
    // timeline to seek in).
    let get = native_fn(ctx, "get currentTime", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::from(0.0))
    });
    let set = native_fn(ctx, "set currentTime", 1, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "currentTime", Some(get), Some(set), ctx)?;
    // `duration`: NaN — no metadata was ever loaded.
    let get = native_fn(ctx, "get duration", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::from(f64::NAN))
    });
    define_accessor(proto, "duration", Some(get), None, ctx)?;
    // `paused`: always true (nothing ever plays).
    let get = native_fn(ctx, "get paused", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(js_bool(true))
    });
    define_accessor(proto, "paused", Some(get), None, ctx)?;
    // `ended`: always false.
    let get = native_fn(ctx, "get ended", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(js_bool(false))
    });
    define_accessor(proto, "ended", Some(get), None, ctx)?;
    // `networkState`: 0 with no `src`, 3 with one.
    let get = native_fn(ctx, "get networkState", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let has_src = media_src_url(&node, state).is_some();
        Ok(BoaValue::from(if has_src { 3.0 } else { 0.0 }))
    });
    define_accessor(proto, "networkState", Some(get), None, ctx)?;
    // `readyState`: HAVE_NOTHING (0).
    let get = native_fn(ctx, "get readyState", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::from(0.0))
    });
    define_accessor(proto, "readyState", Some(get), None, ctx)?;
    // `error`: null — no load was ever attempted, so no error
    // object exists.
    let get = native_fn(ctx, "get error", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::null())
    });
    define_accessor(proto, "error", Some(get), None, ctx)?;
    install_number_state(proto, ctx, state, "volume")?;
    install_number_state(proto, ctx, state, "playbackRate")?;
    install_number_state(proto, ctx, state, "defaultPlaybackRate")?;
    install_bool_attr(proto, ctx, state, "loop")?;
    install_bool_attr(proto, ctx, state, "autoplay")?;
    install_bool_attr(proto, ctx, state, "controls")?;
    install_string_attr(proto, ctx, state, "preload")?;
    // `play()`: a Promise rejected with `NotSupportedError`
    // — there is no decoder, so playback can never start.
    set_method(proto, ctx, state, "play", 0, |_this, _args, state, ctx| {
        // M202: Permissions-Policy autoplay gate (the only
        // media feature with a live surface; there is still
        // no decoder, so allowed playback rejects honestly).
        let (allowed, doc) = {
            let shared = state.borrow().shared.clone();
            let shared = shared.borrow();
            let doc = shared.document_url.clone().unwrap_or_default();
            (shared.policy.allows_permission("autoplay", &doc), doc)
        };
        let _ = doc;
        if !allowed {
            let reason = named_error(
                ctx,
                "NotAllowedError",
                "play() blocked by Permissions-Policy autoplay",
            )?;
            return promise_reject(ctx, reason);
        }
        let reason = named_error(
            ctx,
            "NotSupportedError",
            "HTMLMediaElement.play() is not supported: Veyra has no media decoder",
        )?;
        promise_reject(ctx, reason)
    });
    // `pause()` / `load()`: no-ops (already paused, already
    // in the no-source state).
    set_method(proto, ctx, state, "pause", 0, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "load", 0, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::undefined())
    });
    // `canPlayType()`: `""` for every input — no codecs.
    set_method(
        proto,
        ctx,
        state,
        "canPlayType",
        1,
        |this, _args, _state, _ctx| {
            let _node = this_node(this)?;
            Ok(js_str(""))
        },
    );
    // Constants on the prototype (so `video.NETWORK_EMPTY`
    // works) — and again on the constructor, via
    // `install_media_constants` below.
    for (name, value) in MEDIA_CONSTANTS {
        define_data(
            proto,
            name,
            BoaValue::from(f64::from(value)),
            true,
            true,
            true,
            ctx,
        )?;
    }
    // M257 media batch.
    install_media_batch(proto, ctx, state)?;
    Ok(())
}

/// Install the video-only members on the video prototype:
/// `width` / `height` / `videoWidth` / `videoHeight` are 0
/// (no frame was ever decoded); `poster` reflects the
/// attribute (`""` when absent).
pub(crate) fn install_video_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for name in ["width", "height", "videoWidth", "videoHeight"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, |this, _args, _state, _ctx| {
            let _node = this_node(this)?;
            Ok(BoaValue::from(0.0))
        });
        define_accessor(proto, name, Some(get), None, ctx)?;
    }
    install_string_attr(proto, ctx, state, "poster")?;
    // M257 video extras: playsInline / disablePictureInPicture
    // reflect; requestPictureInPicture rejects honestly (no
    // PiP surface; document.pictureInPictureElement is null).
    install_bool_attr_named(proto, ctx, state, "playsInline", "playsinline")?;
    install_bool_attr_named(
        proto,
        ctx,
        state,
        "disablePictureInPicture",
        "disablepictureinpicture",
    )?;
    set_method(
        proto,
        ctx,
        state,
        "requestPictureInPicture",
        0,
        |this, _args, _state, ctx| {
            let _node = this_node(this)?;
            let reason = named_error(
                ctx,
                "NotSupportedError",
                "requestPictureInPicture() is not supported: no picture-in-picture surface",
            )?;
            promise_reject(ctx, reason)
        },
    );
    Ok(())
}

/// Define the media constants on a constructor object (the
/// XHR precedent — `HTMLMediaElement.NETWORK_EMPTY`). A
/// failed set is ignored: the prototype still carries them.
pub(crate) fn install_media_constants(obj: &JsObject, ctx: &mut Context) {
    for (name, value) in MEDIA_CONSTANTS {
        let _ = define_data(
            obj,
            name,
            BoaValue::from(f64::from(value)),
            true,
            true,
            true,
            ctx,
        );
    }
}

// ---------------------------------------------------------------------------
// M257 media batch: TimeRanges, track lists, TextTrack/VTTCue,
// RemotePlayback, MediaError, crossOrigin/defaultMuted/muted
// state, sinkId/setSinkId, fastSeek, srcObject, PiP honesty.
// Still NO decoder: buffered/seekable/played are real
// TimeRanges objects with zero ranges (nothing ever loads),
// audio/video track lists are empty, seeking is false.
// ---------------------------------------------------------------------------

struct TimeRangesData {
    ranges: Vec<(f64, f64)>,
}
unsafe impl Trace for TimeRangesData {
    custom_trace!(this, _mark, {});
}
impl Finalize for TimeRangesData {}
impl JsData for TimeRangesData {}

struct TrackListData {
    node_key: usize,
    kind: &'static str,
}
unsafe impl Trace for TrackListData {
    custom_trace!(this, _mark, {});
}
impl Finalize for TrackListData {}
impl JsData for TrackListData {}

struct TextTrackData {
    node_key: usize,
    id: u64,
}
unsafe impl Trace for TextTrackData {
    custom_trace!(this, _mark, {});
}
impl Finalize for TextTrackData {}
impl JsData for TextTrackData {}

struct CueListData {
    cues: Vec<TextCueState>,
}
unsafe impl Trace for CueListData {
    custom_trace!(this, _mark, {});
}
impl Finalize for CueListData {}
impl JsData for CueListData {}

#[derive(Clone)]
struct VttCueInner {
    id: String,
    start_time: f64,
    end_time: f64,
    text: String,
    pause_on_exit: bool,
    vertical: String,
    snap_to_lines: bool,
    line: Option<f64>,
    line_align: String,
    position: Option<f64>,
    position_align: String,
    size: f64,
    align: String,
}

struct VttCueData {
    inner: Rc<RefCell<VttCueInner>>,
}
unsafe impl Trace for VttCueData {
    custom_trace!(this, _mark, {});
}
impl Finalize for VttCueData {}
impl JsData for VttCueData {}

struct RemoteData {
    node_key: usize,
}
unsafe impl Trace for RemoteData {
    custom_trace!(this, _mark, {});
}
impl Finalize for RemoteData {}
impl JsData for RemoteData {}

struct MediaErrorData {
    code: u8,
    message: String,
}
unsafe impl Trace for MediaErrorData {
    custom_trace!(this, _mark, {});
}
impl Finalize for MediaErrorData {}
impl JsData for MediaErrorData {}

fn media_state_by_key(state: &Rc<RefCell<HostState>>, key: usize) -> MediaState {
    state
        .borrow()
        .shared
        .borrow()
        .media_state
        .get(&key)
        .cloned()
        .unwrap_or_default()
}

fn set_media_state_by_key(state: &Rc<RefCell<HostState>>, key: usize, s: MediaState) {
    state
        .borrow_mut()
        .shared
        .borrow_mut()
        .media_state
        .insert(key, s);
}

fn proto_from_refs(
    state: &Rc<RefCell<HostState>>,
    key: &str,
    ctx: &mut Context,
) -> Option<JsObject> {
    get_from_refs(state, key, ctx).and_then(|v| v.as_object())
}

/// Minimal EventTarget surface for track lists /
/// RemotePlayback (M257): listeners live in an own
/// `__veyra_listeners` array of [type, callback] pairs;
/// `dispatch_lite` below is the only firer.
fn install_event_target_lite(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    handler_props: &[&'static str],
) {
    set_method(proto, ctx, state, "addEventListener", 2, |this, args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("addEventListener called on a non-object"));
        };
        let event_type = arg_string(args, 0, ctx)?;
        let Some(cb) = args.get(1).filter(|v| v.is_callable()) else {
            return Ok(BoaValue::undefined());
        };
        let list = match obj.get(js_string!("__veyra_listeners"), ctx) {
            Ok(v) if v.is_object() => v,
            _ => {
                let arr = BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx));
                let _ = obj.set(js_string!("__veyra_listeners"), arr.clone(), false, ctx);
                arr
            }
        };
        if let Some(arr) = list.as_object() {
            if let Ok(push) = arr.get(js_string!("push"), ctx) {
                if let Some(f) = push.as_object().and_then(JsFunction::from_object) {
                    let pair = JsArray::from_iter([js_str(&event_type), cb.clone()], ctx);
                    let _ = f.call(&list, &[BoaValue::from(pair)], ctx);
                }
            }
        }
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "removeEventListener", 2, |this, args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("removeEventListener called on a non-object"));
        };
        let event_type = arg_string(args, 0, ctx)?;
        let cb = args.get(1).cloned().unwrap_or_else(BoaValue::undefined);
        if let Ok(list) = obj.get(js_string!("__veyra_listeners"), ctx) {
            if let Some(arr) = list.as_object() {
                let len = arr
                    .get(js_string!("length"), ctx)
                    .ok()
                    .and_then(|v| v.to_number(ctx).ok())
                    .unwrap_or(0.0) as usize;
                let mut kept: Vec<BoaValue> = Vec::new();
                for i in 0..len {
                    if let Ok(pair) = arr.get(js_string!(i.to_string().as_str()), ctx) {
                        let same = pair
                            .as_object()
                            .and_then(|p| {
                                let t = p.get(js_string!("0"), ctx).ok()?;
                                let c = p.get(js_string!("1"), ctx).ok()?;
                                Some(
                                    t.to_string(ctx).ok()?.to_std_string_lossy() == event_type
                                        && c.strict_equals(&cb),
                                )
                            })
                            .unwrap_or(false);
                        if !same {
                            kept.push(pair);
                        }
                    }
                }
                let new_arr = JsArray::from_iter(kept, ctx);
                let _ = obj.set(
                    js_string!("__veyra_listeners"),
                    BoaValue::from(new_arr),
                    false,
                    ctx,
                );
            }
        }
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "dispatchEvent", 1, |this, args, _state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("dispatchEvent called on a non-object"));
        };
        let Some(event) = args.first().cloned() else {
            return Err(type_error("dispatchEvent requires an event"));
        };
        dispatch_lite(&obj, &event, ctx);
        Ok(js_bool(true))
    });
    for name in handler_props {
        let storage = format!("__on_{name}");
        let storage_get = storage.clone();
        let get = native_fn(ctx, &format!("get on{name}"), 0, state, move |this, _args, _state, ctx| {
            let Some(obj) = this.as_object() else {
                return Ok(BoaValue::null());
            };
            match obj.get(js_string!(storage_get.as_str()), ctx) {
                Ok(v) if v.is_callable() => Ok(v),
                _ => Ok(BoaValue::null()),
            }
        });
        let set = native_fn(ctx, &format!("set on{name}"), 1, state, move |this, args, _state, ctx| {
            if let Some(obj) = this.as_object() {
                let value = args.first().cloned().unwrap_or_else(BoaValue::null);
                let _ = obj.set(js_string!(storage.as_str()), value, false, ctx);
            }
            Ok(BoaValue::undefined())
        });
        let _ = define_accessor(proto, &format!("on{name}"), Some(get), Some(set), ctx);
    }
}

/// Fire an event object at a lite EventTarget: matching
/// listeners + the `on<type>` handler property.
fn dispatch_lite(obj: &JsObject, event: &BoaValue, ctx: &mut Context) {
    let Some(event_obj) = event.as_object() else {
        return;
    };
    let _ = define_data(
        &event_obj,
        "target",
        BoaValue::from(obj.clone()),
        true,
        true,
        true,
        ctx,
    );
    let _ = define_data(
        &event_obj,
        "currentTarget",
        BoaValue::from(obj.clone()),
        true,
        true,
        true,
        ctx,
    );
    let event_type = event_obj
        .get(js_string!("type"), ctx)
        .ok()
        .and_then(|v| v.to_string(ctx).ok())
        .map(|s| s.to_std_string_lossy())
        .unwrap_or_default();
    if let Ok(list) = obj.get(js_string!("__veyra_listeners"), ctx) {
        if let Some(arr) = list.as_object() {
            let len = arr
                .get(js_string!("length"), ctx)
                .ok()
                .and_then(|v| v.to_number(ctx).ok())
                .unwrap_or(0.0) as usize;
            for i in 0..len {
                if let Ok(pair) = arr.get(js_string!(i.to_string().as_str()), ctx) {
                    if let Some(p) = pair.as_object() {
                        let matches = p
                            .get(js_string!("0"), ctx)
                            .ok()
                            .and_then(|v| v.to_string(ctx).ok())
                            .map(|s| s.to_std_string_lossy() == event_type)
                            .unwrap_or(false);
                        if matches {
                            if let Ok(cb) = p.get(js_string!("1"), ctx) {
                                if let Some(f) = cb.as_object().and_then(JsFunction::from_object)
                                {
                                    let _ = f.call(
                                        &BoaValue::from(obj.clone()),
                                        &[event.clone()],
                                        ctx,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if let Ok(handler) = obj.get(js_string!(format!("__on_{event_type}").as_str()), ctx) {
        if let Some(f) = handler.as_object().and_then(JsFunction::from_object) {
            let _ = f.call(&BoaValue::from(obj.clone()), &[event.clone()], ctx);
        }
    }
}

fn make_time_ranges(
    ranges: Vec<(f64, f64)>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let proto = proto_from_refs(state, "__time_ranges_proto", ctx)
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    BoaValue::from(
        ObjectInitializer::with_native_data_and_proto(TimeRangesData { ranges }, proto, ctx)
            .build(),
    )
}

fn make_cue_list(
    cues: Vec<TextCueState>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let proto = proto_from_refs(state, "__cue_list_proto", ctx)
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    let obj = ObjectInitializer::with_native_data_and_proto(
        CueListData { cues: cues.clone() },
        proto,
        ctx,
    )
    .build();
    for (i, cue) in cues.iter().enumerate() {
        let _ = define_data(
            &obj,
            &i.to_string(),
            make_vtt_cue_object(
                VttCueInner {
                    id: cue.id.clone(),
                    start_time: cue.start_time,
                    end_time: cue.end_time,
                    text: cue.text.clone(),
                    pause_on_exit: false,
                    vertical: String::new(),
                    snap_to_lines: true,
                    line: None,
                    line_align: "start".to_string(),
                    position: None,
                    position_align: "auto".to_string(),
                    size: 100.0,
                    align: "center".to_string(),
                },
                ctx,
                state,
            ),
            true,
            true,
            true,
            ctx,
        );
    }
    BoaValue::from(obj)
}

fn make_vtt_cue_object(
    inner: VttCueInner,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let proto = proto_from_refs(state, "__vtt_cue_proto", ctx)
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    BoaValue::from(
        ObjectInitializer::with_native_data_and_proto(
            VttCueData {
                inner: Rc::new(RefCell::new(inner)),
            },
            proto,
            ctx,
        )
        .build(),
    )
}

fn make_text_track_object(
    node_key: usize,
    id: u64,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let proto = proto_from_refs(state, "__text_track_proto", ctx)
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    BoaValue::from(
        ObjectInitializer::with_native_data_and_proto(TextTrackData { node_key, id }, proto, ctx)
            .build(),
    )
}

/// Refresh the indexed properties of a cached text-track
/// list after `addTextTrack` (length itself is a live
/// getter over MediaState).
fn refresh_text_track_list(
    list: &JsObject,
    node_key: usize,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let s = media_state_by_key(state, node_key);
    for (i, track) in s.text_tracks.iter().enumerate() {
        let _ = define_data(
            list,
            &i.to_string(),
            make_text_track_object(node_key, track.id, ctx, state),
            true,
            true,
            true,
            ctx,
        );
    }
}

fn cached_media_object(
    node: &NodeRef,
    suffix: &str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    build: impl FnOnce(&mut Context, &Rc<RefCell<HostState>>) -> JsObject,
) -> JsObject {
    let key = format!("__media_{suffix}_{}", Rc::as_ptr(node) as usize);
    if let Some(obj) = proto_from_refs(state, &key, ctx) {
        return obj;
    }
    let obj = build(ctx, state);
    store_in_refs(state, &key, BoaValue::from(obj.clone()), ctx);
    obj
}

/// Build the M257 prototypes once per realm and store them
/// in refs. Called from `install_media_globals`.
fn ensure_media_protos(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    if proto_from_refs(state, "__time_ranges_proto", ctx).is_some() {
        return Ok(());
    }
    // TimeRanges
    let proto = ObjectInitializer::new(ctx).build();
    let get = native_fn(ctx, "get length", 0, state, |this, _args, _state, _ctx| {
        let Some(data) = this.as_object().and_then(|o| {
            o.downcast_ref::<TimeRangesData>().map(|d| d.ranges.len())
        }) else {
            return Err(type_error("getter called on a non-TimeRanges object"));
        };
        Ok(BoaValue::from(data as f64))
    });
    define_accessor(&proto, "length", Some(get), None, ctx)?;
    for (name, is_start) in [("start", true), ("end", false)] {
        set_method(&proto, ctx, state, name, 1, move |this, args, _state, ctx| {
            let Some(ranges) = this.as_object().and_then(|o| {
                o.downcast_ref::<TimeRangesData>().map(|d| d.ranges.clone())
            }) else {
                return Err(type_error("method called on a non-TimeRanges object"));
            };
            let index = args
                .first()
                .map(|v| v.to_number(ctx))
                .transpose()?
                .unwrap_or(0.0);
            if index < 0.0 || index as usize >= ranges.len() {
                return Err(throw_named(
                    ctx,
                    "IndexSizeError",
                    "TimeRanges index out of range",
                ));
            }
            let range = ranges[index as usize];
            Ok(BoaValue::from(if is_start { range.0 } else { range.1 }))
        });
    }
    store_in_refs(state, "__time_ranges_proto", BoaValue::from(proto), ctx);

    // Track lists (text/audio/video share the shape).
    for (kind, key) in [
        ("text", "__text_track_list_proto"),
        ("audio", "__audio_track_list_proto"),
        ("video", "__video_track_list_proto"),
    ] {
        let proto = ObjectInitializer::new(ctx).build();
        let get = native_fn(ctx, "get length", 0, state, move |this, _args, state, _ctx| {
            let Some(data) = this.as_object().and_then(|o| {
                o.downcast_ref::<TrackListData>()
                    .map(|d| (d.node_key, d.kind))
            }) else {
                return Err(type_error("getter called on a non-track-list object"));
            };
            let len = if data.1 == "text" {
                media_state_by_key(state, data.0).text_tracks.len()
            } else {
                0
            };
            Ok(BoaValue::from(len as f64))
        });
        define_accessor(&proto, "length", Some(get), None, ctx)?;
        set_method(&proto, ctx, state, "getTrackById", 1, move |this, args, state, ctx| {
            let Some(data) = this.as_object().and_then(|o| {
                o.downcast_ref::<TrackListData>()
                    .map(|d| (d.node_key, d.kind))
            }) else {
                return Err(type_error("method called on a non-track-list object"));
            };
            let wanted = arg_string(args, 0, ctx)?;
            if data.1 == "text" && wanted.is_empty() {
                // addTextTrack tracks carry id "" (spec).
                let s = media_state_by_key(state, data.0);
                if let Some(track) = s.text_tracks.first() {
                    return Ok(make_text_track_object(data.0, track.id, ctx, state));
                }
            }
            let _ = kind;
            Ok(BoaValue::null())
        });
        install_event_target_lite(&proto, ctx, state, &["change", "addtrack", "removetrack"]);
        store_in_refs(state, key, BoaValue::from(proto), ctx);
    }

    // TextTrack
    let proto = ObjectInitializer::new(ctx).build();
    for name in ["kind", "label", "language", "id", "mode"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, _ctx| {
            let Some(data) = this.as_object().and_then(|o| {
                o.downcast_ref::<TextTrackData>().map(|d| (d.node_key, d.id))
            }) else {
                return Err(type_error("getter called on a non-TextTrack object"));
            };
            let s = media_state_by_key(state, data.0);
            let Some(track) = s.text_tracks.iter().find(|t| t.id == data.1) else {
                return Ok(js_str(""));
            };
            Ok(js_str(match name {
                "kind" => &track.kind,
                "label" => &track.label,
                "language" => &track.language,
                "mode" => &track.mode,
                _ => "",
            }))
        });
        if name == "mode" {
            let set = native_fn(ctx, "set mode", 1, state, |this, args, state, ctx| {
                let Some(data) = this.as_object().and_then(|o| {
                    o.downcast_ref::<TextTrackData>().map(|d| (d.node_key, d.id))
                }) else {
                    return Err(type_error("setter called on a non-TextTrack object"));
                };
                let value = arg_string(args, 0, ctx)?;
                if !matches!(value.as_str(), "disabled" | "hidden" | "showing") {
                    return Err(type_error("TextTrack mode is not a valid enum value"));
                }
                let mut s = media_state_by_key(state, data.0);
                if let Some(track) = s.text_tracks.iter_mut().find(|t| t.id == data.1) {
                    track.mode = value;
                }
                set_media_state_by_key(state, data.0, s);
                Ok(BoaValue::undefined())
            });
            define_accessor(&proto, name, Some(get), Some(set), ctx)?;
        } else {
            define_accessor(&proto, name, Some(get), None, ctx)?;
        }
    }
    for name in ["cues", "activeCues"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, ctx| {
            let Some(data) = this.as_object().and_then(|o| {
                o.downcast_ref::<TextTrackData>().map(|d| (d.node_key, d.id))
            }) else {
                return Err(type_error("getter called on a non-TextTrack object"));
            };
            let s = media_state_by_key(state, data.0);
            let Some(track) = s.text_tracks.iter().find(|t| t.id == data.1) else {
                return Ok(BoaValue::null());
            };
            if track.mode == "disabled" {
                return Ok(BoaValue::null());
            }
            let cues: Vec<TextCueState> = if name == "activeCues" {
                if track.mode != "showing" {
                    Vec::new()
                } else {
                    // No timeline: currentTime is pinned 0.
                    track
                        .cues
                        .iter()
                        .filter(|c| c.start_time <= 0.0 && 0.0 < c.end_time)
                        .cloned()
                        .collect()
                }
            } else {
                track.cues.clone()
            };
            Ok(make_cue_list(cues, ctx, state))
        });
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    set_method(&proto, ctx, state, "addCue", 1, |this, args, state, _ctx| {
        let Some(data) = this.as_object().and_then(|o| {
            o.downcast_ref::<TextTrackData>().map(|d| (d.node_key, d.id))
        }) else {
            return Err(type_error("method called on a non-TextTrack object"));
        };
        let Some(cue) = args.first().and_then(|v| v.as_object()).and_then(|o| {
            o.downcast_ref::<VttCueData>().map(|d| d.inner.borrow().clone())
        }) else {
            return Err(type_error("addCue argument is not a VTTCue"));
        };
        let mut s = media_state_by_key(state, data.0);
        if let Some(track) = s.text_tracks.iter_mut().find(|t| t.id == data.1) {
            track.cues.push(TextCueState {
                id: cue.id,
                start_time: cue.start_time,
                end_time: cue.end_time,
                text: cue.text,
            });
        }
        set_media_state_by_key(state, data.0, s);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "removeCue", 1, |this, args, state, ctx| {
        let Some(data) = this.as_object().and_then(|o| {
            o.downcast_ref::<TextTrackData>().map(|d| (d.node_key, d.id))
        }) else {
            return Err(type_error("method called on a non-TextTrack object"));
        };
        let Some(cue) = args.first().and_then(|v| v.as_object()).and_then(|o| {
            o.downcast_ref::<VttCueData>().map(|d| d.inner.borrow().clone())
        }) else {
            return Err(type_error("removeCue argument is not a VTTCue"));
        };
        let mut s = media_state_by_key(state, data.0);
        let mut removed = false;
        if let Some(track) = s.text_tracks.iter_mut().find(|t| t.id == data.1) {
            if let Some(pos) = track.cues.iter().position(|c| {
                c.id == cue.id
                    && c.start_time == cue.start_time
                    && c.end_time == cue.end_time
                    && c.text == cue.text
            }) {
                track.cues.remove(pos);
                removed = true;
            }
        }
        set_media_state_by_key(state, data.0, s);
        if !removed {
            return Err(throw_named(ctx, "NotFoundError", "cue is not in this track"));
        }
        Ok(BoaValue::undefined())
    });
    install_event_target_lite(&proto, ctx, state, &["cuechange"]);
    store_in_refs(state, "__text_track_proto", BoaValue::from(proto), ctx);

    // AudioTrack / VideoTrack prototypes (no instances can
    // exist — no decoder; the types exist for instanceof).
    for (key, fields) in [
        ("__audio_track_proto", &["id", "kind", "label", "language", "enabled"][..]),
        ("__video_track_proto", &["id", "kind", "label", "language", "selected"][..]),
    ] {
        let proto = ObjectInitializer::new(ctx).build();
        for name in fields {
            let get = native_fn(ctx, &format!("get {name}"), 0, state, move |_this, _args, _state, _ctx| {
                if *name == "enabled" || *name == "selected" {
                    Ok(js_bool(false))
                } else {
                    Ok(js_str(""))
                }
            });
            define_accessor(&proto, name, Some(get), None, ctx)?;
        }
        store_in_refs(state, key, BoaValue::from(proto), ctx);
    }

    // TextTrackCueList
    let proto = ObjectInitializer::new(ctx).build();
    let get = native_fn(ctx, "get length", 0, state, |this, _args, _state, _ctx| {
        let Some(len) = this.as_object().and_then(|o| {
            o.downcast_ref::<CueListData>().map(|d| d.cues.len())
        }) else {
            return Err(type_error("getter called on a non-TextTrackCueList object"));
        };
        Ok(BoaValue::from(len as f64))
    });
    define_accessor(&proto, "length", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "getCueById", 1, |this, args, state, ctx| {
        let Some(cues) = this.as_object().and_then(|o| {
            o.downcast_ref::<CueListData>().map(|d| d.cues.clone())
        }) else {
            return Err(type_error("method called on a non-TextTrackCueList object"));
        };
        let wanted = arg_string(args, 0, ctx)?;
        match cues.iter().find(|c| c.id == wanted) {
            Some(cue) => Ok(make_vtt_cue_object(
                VttCueInner {
                    id: cue.id.clone(),
                    start_time: cue.start_time,
                    end_time: cue.end_time,
                    text: cue.text.clone(),
                    pause_on_exit: false,
                    vertical: String::new(),
                    snap_to_lines: true,
                    line: None,
                    line_align: "start".to_string(),
                    position: None,
                    position_align: "auto".to_string(),
                    size: 100.0,
                    align: "center".to_string(),
                },
                ctx,
                state,
            )),
            None => Ok(BoaValue::null()),
        }
    });
    store_in_refs(state, "__cue_list_proto", BoaValue::from(proto), ctx);

    // VTTCue
    let proto = ObjectInitializer::new(ctx).build();
    for name in [
        "id", "startTime", "endTime", "text", "pauseOnExit", "vertical", "snapToLines", "line",
        "lineAlign", "position", "positionAlign", "size", "align",
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
            let Some(inner) = this.as_object().and_then(|o| {
                o.downcast_ref::<VttCueData>().map(|d| d.inner.borrow().clone())
            }) else {
                return Err(type_error("getter called on a non-VTTCue object"));
            };
            Ok(match name {
                "id" => js_str(&inner.id),
                "startTime" => BoaValue::from(inner.start_time),
                "endTime" => BoaValue::from(inner.end_time),
                "text" => js_str(&inner.text),
                "pauseOnExit" => js_bool(inner.pause_on_exit),
                "vertical" => js_str(&inner.vertical),
                "snapToLines" => js_bool(inner.snap_to_lines),
                "line" => inner.line.map(BoaValue::from).unwrap_or_else(|| js_str("auto")),
                "lineAlign" => js_str(&inner.line_align),
                "position" => inner
                    .position
                    .map(BoaValue::from)
                    .unwrap_or_else(|| js_str("auto")),
                "positionAlign" => js_str(&inner.position_align),
                "size" => BoaValue::from(inner.size),
                _ => js_str(&inner.align),
            })
        });
        let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, _state, ctx| {
            let Some(inner) = this.as_object().and_then(|o| {
                o.downcast_ref::<VttCueData>().map(|d| d.inner.clone())
            }) else {
                return Err(type_error("setter called on a non-VTTCue object"));
            };
            let mut inner = inner.borrow_mut();
            match name {
                "id" => inner.id = arg_string(args, 0, ctx)?,
                "startTime" => inner.start_time = args[0].to_number(ctx)?,
                "endTime" => inner.end_time = args[0].to_number(ctx)?,
                "text" => inner.text = arg_string(args, 0, ctx)?,
                "pauseOnExit" => inner.pause_on_exit = args[0].to_boolean(),
                "vertical" => {
                    let v = arg_string(args, 0, ctx)?;
                    if matches!(v.as_str(), "" | "rl" | "lr") {
                        inner.vertical = v;
                    }
                }
                "snapToLines" => inner.snap_to_lines = args[0].to_boolean(),
                "line" => {
                    inner.line = if args[0].is_number() {
                        Some(args[0].to_number(ctx)?)
                    } else {
                        None
                    }
                }
                "lineAlign" => {
                    let v = arg_string(args, 0, ctx)?;
                    if matches!(v.as_str(), "start" | "center" | "end") {
                        inner.line_align = v;
                    }
                }
                "position" => {
                    inner.position = if args[0].is_number() {
                        Some(args[0].to_number(ctx)?)
                    } else {
                        None
                    }
                }
                "positionAlign" => {
                    let v = arg_string(args, 0, ctx)?;
                    if matches!(v.as_str(), "auto" | "line-left" | "center" | "line-right") {
                        inner.position_align = v;
                    }
                }
                "size" => inner.size = args[0].to_number(ctx)?,
                _ => {
                    let v = arg_string(args, 0, ctx)?;
                    if matches!(v.as_str(), "start" | "center" | "end" | "left" | "right") {
                        inner.align = v;
                    }
                }
            }
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, name, Some(get), Some(set), ctx)?;
    }
    // TextTrackCue base members ride the same proto
    // (recorded simplification: no separate base object).
    install_event_target_lite(&proto, ctx, state, &["enter", "exit"]);
    store_in_refs(state, "__vtt_cue_proto", BoaValue::from(proto), ctx);

    // RemotePlayback
    let proto = ObjectInitializer::new(ctx).build();
    let get = native_fn(ctx, "get state", 0, state, |this, _args, _state, _ctx| {
        let _ = this.as_object().and_then(|o| o.downcast_ref::<RemoteData>().map(|_| ()));
        Ok(js_str("disconnected"))
    });
    define_accessor(&proto, "state", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "watchAvailability", 1, |_this, args, _state, ctx| {
        if !args.first().map(|v| v.is_callable()).unwrap_or(false) {
            return Err(type_error("watchAvailability requires a callback"));
        }
        // No remote devices exist; the callback never fires.
        promise_resolve(ctx, BoaValue::from(1.0))
    });
    set_method(&proto, ctx, state, "cancelWatchAvailability", 1, |_this, _args, _state, ctx| {
        promise_resolve(ctx, BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "prompt", 0, |_this, _args, _state, ctx| {
        let reason = named_error(
            ctx,
            "NotSupportedError",
            "RemotePlayback.prompt() is not supported: no remote playback devices",
        )?;
        promise_reject(ctx, reason)
    });
    install_event_target_lite(&proto, ctx, state, &["connecting", "connect", "disconnect"]);
    store_in_refs(state, "__remote_playback_proto", BoaValue::from(proto), ctx);

    // MediaError
    let proto = ObjectInitializer::new(ctx).build();
    for (name, value) in [
        ("MEDIA_ERR_ABORTED", 1.0),
        ("MEDIA_ERR_NETWORK", 2.0),
        ("MEDIA_ERR_DECODE", 3.0),
        ("MEDIA_ERR_SRC_NOT_SUPPORTED", 4.0),
    ] {
        define_data(&proto, name, BoaValue::from(value), true, true, true, ctx)?;
    }
    let get = native_fn(ctx, "get code", 0, state, |this, _args, _state, _ctx| {
        let Some(code) = this.as_object().and_then(|o| {
            o.downcast_ref::<MediaErrorData>().map(|d| d.code)
        }) else {
            return Err(type_error("getter called on a non-MediaError object"));
        };
        Ok(BoaValue::from(f64::from(code)))
    });
    define_accessor(&proto, "code", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get message", 0, state, |this, _args, _state, _ctx| {
        let Some(message) = this.as_object().and_then(|o| {
            o.downcast_ref::<MediaErrorData>().map(|d| d.message.clone())
        }) else {
            return Err(type_error("getter called on a non-MediaError object"));
        };
        Ok(js_str(&message))
    });
    define_accessor(&proto, "message", Some(get), None, ctx)?;
    store_in_refs(state, "__media_error_proto", BoaValue::from(proto), ctx);
    Ok(())
}

fn install_illegal_ctor(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
    proto_key: &str,
) -> Result<(), JsError> {
    let Some(proto) = proto_from_refs(state, proto_key, ctx) else {
        return Ok(());
    };
    let native = make_native(state, move |_this, _args, _state, _ctx| {
        Err(type_error(format!("Illegal constructor: {name}")))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        if name == "MediaError" {
            for (cname, value) in [
                ("MEDIA_ERR_ABORTED", 1.0),
                ("MEDIA_ERR_NETWORK", 2.0),
                ("MEDIA_ERR_DECODE", 3.0),
                ("MEDIA_ERR_SRC_NOT_SUPPORTED", 4.0),
            ] {
                let _ = define_data(&ctor_obj, cname, BoaValue::from(value), true, true, true, ctx);
            }
        }
    }
    global
        .set(js_string!(name), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// M257 media globals: illegal-constructor interface
/// objects + the real `VTTCue` constructor. Window realm
/// only (media elements do not exist in workers).
pub(crate) fn install_media_globals(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    ensure_media_protos(ctx, state)?;
    for (name, key) in [
        ("TimeRanges", "__time_ranges_proto"),
        ("TextTrackList", "__text_track_list_proto"),
        ("AudioTrackList", "__audio_track_list_proto"),
        ("VideoTrackList", "__video_track_list_proto"),
        ("TextTrack", "__text_track_proto"),
        ("AudioTrack", "__audio_track_proto"),
        ("VideoTrack", "__video_track_proto"),
        ("TextTrackCueList", "__cue_list_proto"),
        ("RemotePlayback", "__remote_playback_proto"),
        ("MediaError", "__media_error_proto"),
    ] {
        install_illegal_ctor(global, ctx, state, name, key)?;
    }
    // VTTCue(startTime, endTime, text) — real constructor.
    if let Some(proto) = proto_from_refs(state, "__vtt_cue_proto", ctx) {
        let native = make_native(state, |this, args, state, ctx| {
            if !this_is_constructed(this) {
                return Err(type_error(
                    "Failed to construct 'VTTCue': Please use the 'new' operator.",
                ));
            }
            if args.len() < 3 {
                return Err(type_error(
                    "Failed to construct 'VTTCue': 3 arguments required.",
                ));
            }
            Ok(make_vtt_cue_object(
                VttCueInner {
                    id: String::new(),
                    start_time: args[0].to_number(ctx)?,
                    end_time: args[1].to_number(ctx)?,
                    text: arg_string(args, 2, ctx)?,
                    pause_on_exit: false,
                    vertical: String::new(),
                    snap_to_lines: true,
                    line: None,
                    line_align: "start".to_string(),
                    position: None,
                    position_align: "auto".to_string(),
                    size: 100.0,
                    align: "center".to_string(),
                },
                ctx,
                state,
            ))
        });
        let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
            .name("VTTCue")
            .length(3)
            .constructor(true)
            .build();
        if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
            let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
            let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        }
        global
            .set(js_string!("VTTCue"), ctor, false, ctx)
            .map_err(|e| boa_error_to_js(&e, None))?;
    }
    Ok(())
}

/// M257 members on the shared media prototype(s).
fn install_media_batch(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    ensure_media_protos(ctx, state)?;
    // buffered / seekable / played: real TimeRanges, zero
    // ranges — nothing ever loads or plays (no decoder).
    for name in ["buffered", "seekable", "played"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, |this, _args, state, ctx| {
            let _node = this_node(this)?;
            Ok(make_time_ranges(Vec::new(), ctx, state))
        });
        define_accessor(proto, name, Some(get), None, ctx)?;
    }
    // seeking: never (no timeline).
    let get = native_fn(ctx, "get seeking", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(js_bool(false))
    });
    define_accessor(proto, "seeking", Some(get), None, ctx)?;
    // fastSeek: no timeline to seek in (currentTime setter
    // precedent — honest no-op, recorded).
    set_method(proto, ctx, state, "fastSeek", 1, |this, args, _state, ctx| {
        let _node = this_node(this)?;
        if let Some(arg) = args.first() {
            let _ = arg.to_number(ctx)?;
        }
        Ok(BoaValue::undefined())
    });
    // crossOrigin: nullable enumerated (img precedent).
    // No media fetch ever happens, so there is no CORS mode
    // to wire — reflection only, recorded.
    let get = native_fn(ctx, "get crossOrigin", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let raw = node
            .borrow()
            .get_attribute("crossorigin")
            .map(|s| s.to_string());
        match raw {
            None => Ok(BoaValue::null()),
            Some(raw) => Ok(js_str(
                if raw.eq_ignore_ascii_case("use-credentials") {
                    "use-credentials"
                } else {
                    "anonymous"
                },
            )),
        }
    });
    let set = native_fn(ctx, "set crossOrigin", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        match args.first() {
            Some(v) if v.is_null() || v.is_undefined() => {
                node.borrow_mut().remove_attribute("crossorigin");
            }
            _ => {
                let value = arg_string(args, 0, ctx)?;
                node.borrow_mut().set_attribute("crossorigin", &value);
            }
        }
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "crossOrigin", Some(get), Some(set), ctx)?;
    // defaultMuted reflects the `muted` content attribute;
    // `muted` itself is IDL state seeded from it (M257 fix:
    // M147 reflected the attribute for both).
    install_bool_attr_named(proto, ctx, state, "defaultMuted", "muted")?;
    let get = native_fn(ctx, "get muted", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let s = ensure_media_state(&node, state);
        Ok(js_bool(
            s.muted
                .unwrap_or_else(|| node.borrow().get_attribute("muted").is_some()),
        ))
    });
    let set = native_fn(ctx, "set muted", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let on = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        let mut s = ensure_media_state(&node, state);
        let before = s
            .muted
            .unwrap_or_else(|| node.borrow().get_attribute("muted").is_some());
        s.muted = Some(on);
        set_media_state(&node, state, s);
        if on != before {
            queue_media_event(&node, "volumechange", state, ctx);
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "muted", Some(get), Some(set), ctx)?;
    install_bool_attr_named(
        proto,
        ctx,
        state,
        "disableRemotePlayback",
        "disableremoteplayback",
    )?;
    // sinkId / setSinkId: no output-device routing exists.
    let get = native_fn(ctx, "get sinkId", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&ensure_media_state(&node, state).sink_id))
    });
    define_accessor(proto, "sinkId", Some(get), None, ctx)?;
    set_method(proto, ctx, state, "setSinkId", 1, |this, _args, _state, ctx| {
        let _node = this_node(this)?;
        let reason = named_error(
            ctx,
            "NotSupportedError",
            "setSinkId() is not supported: no audio output device routing",
        )?;
        promise_reject(ctx, reason)
    });
    // remote: per-element RemotePlayback, disconnected.
    let get = native_fn(ctx, "get remote", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let node_key = Rc::as_ptr(&node) as usize;
        let obj = cached_media_object(&node, "remote", ctx, state, |ctx, state| {
            let proto = proto_from_refs(state, "__remote_playback_proto", ctx)
                .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
            ObjectInitializer::with_native_data_and_proto(RemoteData { node_key }, proto, ctx)
                .build()
        });
        Ok(BoaValue::from(obj))
    });
    define_accessor(proto, "remote", Some(get), None, ctx)?;
    // Track lists: text (addTextTrack-populated), audio /
    // video honestly empty.
    for (name, kind, proto_key) in [
        ("textTracks", "text", "__text_track_list_proto"),
        ("audioTracks", "audio", "__audio_track_list_proto"),
        ("videoTracks", "video", "__video_track_list_proto"),
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, ctx| {
            let node = this_node(this)?;
            let node_key = Rc::as_ptr(&node) as usize;
            let obj = cached_media_object(&node, name, ctx, state, |ctx, state| {
                let proto = proto_from_refs(state, proto_key, ctx)
                    .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
                ObjectInitializer::with_native_data_and_proto(
                    TrackListData { node_key, kind },
                    proto,
                    ctx,
                )
                .build()
            });
            if kind == "text" {
                refresh_text_track_list(&obj, node_key, ctx, state);
            }
            Ok(BoaValue::from(obj))
        });
        define_accessor(proto, name, Some(get), None, ctx)?;
    }
    // addTextTrack(kind, label?, language?)
    set_method(proto, ctx, state, "addTextTrack", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let kind = arg_string(args, 0, ctx)?;
        if !matches!(
            kind.as_str(),
            "subtitles" | "captions" | "descriptions" | "chapters" | "metadata"
        ) {
            return Err(type_error("addTextTrack kind is not a valid enum value"));
        }
        let label = match args.get(1) {
            Some(v) if !v.is_undefined() => arg_string(args, 1, ctx)?,
            _ => String::new(),
        };
        let language = match args.get(2) {
            Some(v) if !v.is_undefined() => arg_string(args, 2, ctx)?,
            _ => String::new(),
        };
        let node_key = Rc::as_ptr(&node) as usize;
        let mut s = ensure_media_state(&node, state);
        let id = s.next_track_id;
        s.next_track_id += 1;
        s.text_tracks.push(crate::runtime::TextTrackState {
            id,
            kind,
            label,
            language,
            mode: "hidden".to_string(),
            cues: Vec::new(),
        });
        set_media_state(&node, state, s);
        let track = make_text_track_object(node_key, id, ctx, state);
        // Fire addtrack on the (cached) list if it exists.
        if let Some(list) = proto_from_refs(
            state,
            &format!("__media_textTracks_{node_key}"),
            ctx,
        ) {
            refresh_text_track_list(&list, node_key, ctx, state);
            let global = ctx.global_object();
            if let Ok(ctor) = global.get(js_string!("Event"), ctx) {
                if let Some(ctor_fn) = ctor.as_object().and_then(JsFunction::from_object) {
                    if let Ok(event) = ctor_fn.construct(&[js_str("addtrack")], None, ctx) {
                        if let Some(event_obj) = BoaValue::from(event.clone()).as_object() {
                            let _ = define_data(
                                &event_obj,
                                "track",
                                track.clone(),
                                true,
                                true,
                                true,
                                ctx,
                            );
                        }
                        dispatch_lite(&list, &BoaValue::from(event), ctx);
                    }
                }
            }
        }
        Ok(track)
    });
    // srcObject: always null; only null may be assigned
    // (no MediaStream exists to assign).
    let get = native_fn(ctx, "get srcObject", 0, state, |this, _args, _state, _ctx| {
        let _node = this_node(this)?;
        Ok(BoaValue::null())
    });
    let set = native_fn(ctx, "set srcObject", 1, state, |this, args, _state, _ctx| {
        let _node = this_node(this)?;
        match args.first() {
            Some(v) if v.is_null() || v.is_undefined() => Ok(BoaValue::undefined()),
            _ => Err(type_error(
                "srcObject only accepts null: MediaStream is not supported",
            )),
        }
    });
    define_accessor(proto, "srcObject", Some(get), Some(set), ctx)?;
    Ok(())
}

/// Boolean-attribute reflector with a distinct IDL name
/// (`defaultMuted` → `muted` attribute, etc.).
fn install_bool_attr_named(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
    attr: &'static str,
) -> Result<(), JsError> {
    let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let present = node.borrow().get_attribute(attr).is_some();
        Ok(js_bool(present))
    });
    let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, _ctx| {
        let node = this_node(this)?;
        let on = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        if on {
            node.borrow_mut().set_attribute(attr, "");
        } else {
            node.borrow_mut().remove_attribute(attr);
        }
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, name, Some(get), Some(set), ctx)
}
