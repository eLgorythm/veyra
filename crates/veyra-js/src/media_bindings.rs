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

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{Context, JsObject, JsValue as BoaValue};
use veyra_dom::NodeRef;

use crate::bindings::{
    arg_string, define_accessor, define_data, js_bool, js_str, mark_mutated, named_error,
    native_fn, promise_reject, resolve_url_input, set_method, this_node,
};
use crate::runtime::{HostState, JsError, MediaState};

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
        match name {
            "volume" => s.volume = num.clamp(0.0, 1.0),
            "playbackRate" => s.playback_rate = num,
            _ => s.default_playback_rate = num,
        }
        set_media_state(&node, state, s);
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
    install_bool_attr(proto, ctx, state, "muted")?;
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
