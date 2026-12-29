//! WAAPI — Web Animations API Tier 1 (M258).
//!
//! `element.animate()` / `Animation` / `KeyframeEffect` /
//! `document.getAnimations()` / `element.getAnimations()`
//! with a real timing model driven by the document timeline
//! clock (the same origin as `performance.now()` /
//! `document.timeline`, M188) and the existing rAF seam: an
//! internal frame callback samples every running animation,
//! pushes declarations into the `veyra-style` animation
//! overlay, and bumps the style generation so computed
//! style, layout and paint all see animated values — the
//! `style` attribute is never touched and no
//! MutationObserver records fire for animation frames.
//!
//! M265: CSS Animations + Transitions Tier 1 unify here —
//! `@keyframes` + `animation-*` create `CSSAnimation`
//! objects, before/after-change style diffs create
//! `CSSTransition` objects, both sampled by the same frame
//! loop into the style overlay (transitions at the
//! transition cascade origin). The synchronizer diffs on
//! the DOM-change generation (see `sync_css_animations`).
//!
//! Honest remainders (recorded, never faked):
//! - `animation-composition`, `animation-timeline` /
//!   scroll-driven animations, `@starting-style`,
//!   `transition-behavior: allow-discrete`, `linear()`
//!   easing and pseudo-element animations are absent
//!   (labelled, not claimed).
//! - `composite: add/accumulate` is stored and reported but
//!   applied as `replace` (labelled); `iterationComposite`
//!   likewise stored, applied as replace.
//! - `pseudoElement` is stored/reported; the effect applies
//!   to the element itself (no pseudo style computation).
//! - `pending` play state is not exposed: `ready` resolves
//!   on the next frame tick and `playState` reads `running`
//!   immediately (the pending window is one tick).
//! - Interpolation is real for numbers, px lengths, colors
//!   and matching transform function lists; everything else
//!   is discrete at 50% (the spec fallback shape).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{js_string, Context, JsData, JsObject, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_dom::NodeRef;

use crate::bindings::{
    arg_string, define_accessor, define_data, deferred_promise, delete_from_refs, get_from_refs,
    js_bool, js_str, make_native, mark_overlay_changed, native_fn, next_ref_id,
    reject_deferred, resolve_deferred, set_method, set_to_string_tag, store_in_refs,
    this_is_constructed, this_node, throw_dom_exception, type_error, wrap_node,
};
use crate::runtime::{boa_error_to_js, HostState, JsError};

// ---------------------------------------------------------------------------
// Timing model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct Timing {
    pub delay: f64,
    pub end_delay: f64,
    pub duration: f64,
    pub iterations: f64,
    pub iteration_start: f64,
    pub direction: String,
    pub fill: String,
    pub easing: String,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            delay: 0.0,
            end_delay: 0.0,
            duration: 0.0,
            iterations: 1.0,
            iteration_start: 0.0,
            direction: "normal".to_string(),
            fill: "none".to_string(),
            easing: "linear".to_string(),
        }
    }
}

impl Timing {
    /// delay + active duration + endDelay (Infinity when
    /// iterations is Infinity and duration > 0).
    fn end_time(&self) -> f64 {
        self.delay + self.active_duration() + self.end_delay
    }
    fn active_duration(&self) -> f64 {
        if self.duration == 0.0 || self.iterations == 0.0 {
            0.0
        } else {
            self.duration * self.iterations
        }
    }
}

/// One keyframe: computed offset in [0,1], per-keyframe
/// easing/composite, and (camel, kebab, value) properties.
#[derive(Debug, Clone)]
pub(crate) struct Keyframe {
    pub offset: f64,
    pub easing: Option<String>,
    pub composite: Option<String>,
    pub props: Vec<(String, String, String)>,
}

#[derive(Debug, Clone)]
pub(crate) struct EffectInner {
    pub target: Option<NodeRef>,
    pub pseudo: Option<String>,
    pub composite: String,
    pub iteration_composite: String,
    pub keyframes: Vec<Keyframe>,
    pub timing: Timing,
    /// Last sampled local time (getComputedTiming source).
    pub computed_local: Option<f64>,
}

pub(crate) struct EffectData {
    pub inner: Rc<RefCell<EffectInner>>,
}
unsafe impl Trace for EffectData {
    custom_trace!(this, _mark, {});
}
impl Finalize for EffectData {}
impl JsData for EffectData {}

/// M265: what created an animation object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AnimKind {
    Waapi,
    CssAnimation {
        /// Index in the element's animation list + name:
        /// the sync identity.
        index: usize,
        name: String,
        /// Serialized spec (timing + play-state + keyframes
        /// fingerprint) for change detection.
        spec_key: String,
    },
    CssTransition {
        property: String,
        from: String,
        to: String,
        /// Reversing-adjusted start value (basic shortening
        /// model): the value a reversal returns to.
        reversing_from: String,
    },
}

pub(crate) struct AnimInner {
    pub id: u64,
    pub name: String,
    pub effect: Option<Rc<RefCell<EffectInner>>>,
    pub start_time: Option<f64>,
    pub hold_time: Option<f64>,
    pub playback_rate: f64,
    /// Explicit finished latch (finish() or natural end).
    pub finished: bool,
    pub replace_state: String,
    pub finished_deferred: Option<u64>,
    pub ready_deferred: Option<u64>,
    pub onfinish: Option<u64>,
    pub oncancel: Option<u64>,
    pub onremove: Option<u64>,
    pub listeners: Vec<(String, u64, bool)>,
    /// Node the overlay currently holds declarations for.
    pub applied_target: Option<NodeRef>,
    /// Underlying values captured before first application
    /// (keyframe endpoint synthesis must not read back the
    /// animation's own overlay).
    pub base_cache: std::collections::HashMap<String, String>,
    /// M265: WAAPI vs CSS animation vs CSS transition.
    pub kind: AnimKind,
    /// M265: script took over playback (pause/seek/cancel/
    /// play/finish/reverse) — the synchronizer leaves the
    /// object alone until the CSS spec itself changes.
    pub script_override: bool,
    /// M265: CSS event bookkeeping.
    pub start_event_fired: bool,
    pub end_event_fired: bool,
    pub last_iteration: f64,
}

pub(crate) struct AnimData {
    pub inner: Rc<RefCell<AnimInner>>,
}
unsafe impl Trace for AnimData {
    custom_trace!(this, _mark, {});
}
impl Finalize for AnimData {}
impl JsData for AnimData {}

fn now_ms(state: &Rc<RefCell<HostState>>) -> f64 {
    let borrowed = state.borrow();
    let shared = borrowed.shared.borrow();
    (borrowed.now - shared.time_origin).as_secs_f64() * 1000.0
}

/// Animation current time (local time), or None when idle.
fn current_time(anim: &AnimInner, state: &Rc<RefCell<HostState>>) -> Option<f64> {
    if let Some(hold) = anim.hold_time {
        return Some(hold);
    }
    anim.start_time
        .map(|start| (now_ms(state) - start) * anim.playback_rate)
}

fn effect_end(anim: &AnimInner) -> f64 {
    anim.effect
        .as_ref()
        .map(|e| e.borrow().timing.end_time())
        .unwrap_or(0.0)
}

fn play_state(anim: &AnimInner, state: &Rc<RefCell<HostState>>) -> &'static str {
    if anim.start_time.is_none() && anim.hold_time.is_none() {
        return "idle";
    }
    if anim.finished {
        return "finished";
    }
    if anim.hold_time.is_some() {
        // Held at an endpoint counts as finished when the
        // effect is over in the playback direction.
        let hold = anim.hold_time.unwrap();
        let end = effect_end(anim);
        if (anim.playback_rate >= 0.0 && hold >= end && end.is_finite())
            || (anim.playback_rate < 0.0 && hold <= 0.0)
        {
            // Only when it arrived there by finishing; a
            // paused seek to the end is still paused in
            // Chrome until play/finish. The finished latch
            // above carries that distinction.
            return "paused";
        }
        return "paused";
    }
    // Running: check natural end.
    if let Some(ct) = current_time(anim, state) {
        let end = effect_end(anim);
        if anim.playback_rate > 0.0 && end.is_finite() && ct >= end {
            return "finished";
        }
        if anim.playback_rate < 0.0 && ct <= 0.0 {
            return "finished";
        }
    }
    "running"
}

/// Directed progress for a local time: (in-effect, progress
/// 0..1 within the current iteration, current iteration).
/// Fill modes decide in-effect outside the active interval.
fn directed_progress(timing: &Timing, local: f64) -> (bool, f64, f64) {
    let active = timing.active_duration();
    let before = local < timing.delay;
    let after = local >= timing.delay + active;
    let fill_back = matches!(timing.fill.as_str(), "backwards" | "both");
    let fill_fwd = matches!(timing.fill.as_str(), "forwards" | "both");
    if before && !fill_back {
        return (false, 0.0, 0.0);
    }
    if after && !fill_fwd {
        return (false, 1.0, timing.iterations);
    }
    let mut iteration_time = if before {
        0.0
    } else if after {
        active
    } else {
        local - timing.delay
    };
    if timing.duration == 0.0 {
        // Zero-duration: progress is the end state once the
        // delay has passed.
        let p = if before { 0.0 } else { 1.0 };
        return (true, apply_direction(timing, p, 0.0), 0.0);
    }
    iteration_time += timing.iteration_start * timing.duration;
    let mut iteration = (iteration_time / timing.duration).floor();
    let mut frac = (iteration_time / timing.duration) - iteration;
    // Exact end of a finite animation: last iteration at
    // progress 1, not a fresh iteration at 0.
    if after && frac == 0.0 && iteration > 0.0 {
        iteration -= 1.0;
        frac = 1.0;
    }
    if iteration >= timing.iterations && timing.iterations.is_finite() {
        iteration = (timing.iterations.ceil() - 1.0).max(0.0);
    }
    (true, apply_direction(timing, frac, iteration), iteration)
}

fn apply_direction(timing: &Timing, frac: f64, iteration: f64) -> f64 {
    let odd = (iteration as i64) % 2 != 0;
    match timing.direction.as_str() {
        "reverse" => 1.0 - frac,
        "alternate" => {
            if odd {
                1.0 - frac
            } else {
                frac
            }
        }
        "alternate-reverse" => {
            if odd {
                frac
            } else {
                1.0 - frac
            }
        }
        _ => frac,
    }
}

// ---------------------------------------------------------------------------
// Easing
// ---------------------------------------------------------------------------

fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    // Solve the parametric curve for t given x (Newton with
    // bisection fallback), then read y.
    let sample = |t: f64, a: f64, b: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let mut lo = 0.0;
    let mut hi = 1.0;
    let mut t = x;
    for _ in 0..32 {
        let cx = sample(t, x1, x2);
        if (cx - x).abs() < 1e-7 {
            break;
        }
        if cx < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    sample(t, y1, y2)
}

pub(crate) fn apply_easing(easing: &str, x: f64) -> f64 {
    let e = easing.trim().to_ascii_lowercase();
    let x = x.clamp(0.0, 1.0);
    match e.as_str() {
        "linear" => x,
        "ease" => cubic_bezier(0.25, 0.1, 0.25, 1.0, x),
        "ease-in" => cubic_bezier(0.42, 0.0, 1.0, 1.0, x),
        "ease-out" => cubic_bezier(0.0, 0.0, 0.58, 1.0, x),
        "ease-in-out" => cubic_bezier(0.42, 0.0, 0.58, 1.0, x),
        "step-start" => {
            if x > 0.0 {
                1.0
            } else {
                0.0
            }
        }
        "step-end" => {
            if x >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        _ => {
            if let Some(inner) = e
                .strip_prefix("cubic-bezier(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let nums: Vec<f64> = inner
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
                if nums.len() == 4 {
                    return cubic_bezier(nums[0], nums[1], nums[2], nums[3], x);
                }
                return x;
            }
            if let Some(inner) = e.strip_prefix("steps(").and_then(|s| s.strip_suffix(')')) {
                let mut parts = inner.split(',');
                let n: f64 = parts
                    .next()
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(1.0);
                let pos = parts.next().map(|s| s.trim()).unwrap_or("end");
                if n < 1.0 {
                    return x;
                }
                return match pos {
                    "start" | "jump-start" => ((x * n).floor() + 1.0).min(n) / n,
                    "jump-none" => {
                        if n < 2.0 {
                            x
                        } else {
                            (x * n).floor().min(n - 1.0) / (n - 1.0)
                        }
                    }
                    "jump-both" => ((x * n).floor() + 1.0) / (n + 1.0),
                    _ => (x * n).floor() / n,
                };
            }
            x
        }
    }
}

fn valid_easing(easing: &str) -> bool {
    let e = easing.trim().to_ascii_lowercase();
    matches!(
        e.as_str(),
        "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end"
    ) || (e.starts_with("cubic-bezier(") && e.ends_with(')'))
        || (e.starts_with("steps(") && e.ends_with(')'))
}

// ---------------------------------------------------------------------------
// Value interpolation
// ---------------------------------------------------------------------------

fn parse_number_unit(s: &str) -> Option<(f64, String)> {
    let s = s.trim();
    let mut end = 0;
    for (i, c) in s.char_indices() {
        if c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E') {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let (num, unit) = s.split_at(end);
    // Reject a bare sign/dot.
    let value: f64 = num.parse().ok()?;
    Some((value, unit.trim().to_string()))
}

fn parse_color(s: &str) -> Option<(f64, f64, f64, f64)> {
    let s = s.trim().to_ascii_lowercase();
    let named: Option<(f64, f64, f64)> = match s.as_str() {
        "black" => Some((0.0, 0.0, 0.0)),
        "white" => Some((255.0, 255.0, 255.0)),
        "red" => Some((255.0, 0.0, 0.0)),
        "green" => Some((0.0, 128.0, 0.0)),
        "blue" => Some((0.0, 0.0, 255.0)),
        "yellow" => Some((255.0, 255.0, 0.0)),
        "cyan" | "aqua" => Some((0.0, 255.0, 255.0)),
        "magenta" | "fuchsia" => Some((255.0, 0.0, 255.0)),
        "gray" | "grey" => Some((128.0, 128.0, 128.0)),
        "orange" => Some((255.0, 165.0, 0.0)),
        "purple" => Some((128.0, 0.0, 128.0)),
        "pink" => Some((255.0, 192.0, 203.0)),
        "brown" => Some((165.0, 42.0, 42.0)),
        "transparent" => return Some((0.0, 0.0, 0.0, 0.0)),
        _ => None,
    };
    if let Some((r, g, b)) = named {
        return Some((r, g, b, 1.0));
    }
    if let Some(hex) = s.strip_prefix('#') {
        let h = |a: &str| u8::from_str_radix(a, 16).ok().map(|v| v as f64);
        return match hex.len() {
            3 => Some((
                h(&hex[0..1].repeat(2))?,
                h(&hex[1..2].repeat(2))?,
                h(&hex[2..3].repeat(2))?,
                1.0,
            )),
            6 => Some((h(&hex[0..2])?, h(&hex[2..4])?, h(&hex[4..6])?, 1.0)),
            8 => Some((
                h(&hex[0..2])?,
                h(&hex[2..4])?,
                h(&hex[4..6])?,
                h(&hex[6..8])? / 255.0,
            )),
            _ => None,
        };
    }
    for prefix in ["rgba(", "rgb("] {
        if let Some(inner) = s.strip_prefix(prefix).and_then(|v| v.strip_suffix(')')) {
            let parts: Vec<&str> = inner
                .split(|c| c == ',' || c == '/')
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
                .collect();
            if parts.len() >= 3 {
                let chan = |p: &str| -> Option<f64> {
                    if let Some(pct) = p.strip_suffix('%') {
                        pct.parse::<f64>().ok().map(|v| v * 255.0 / 100.0)
                    } else {
                        p.parse().ok()
                    }
                };
                let alpha = if parts.len() >= 4 {
                    let p = parts[3];
                    if let Some(pct) = p.strip_suffix('%') {
                        pct.parse::<f64>().ok().map(|v| v / 100.0)?
                    } else {
                        p.parse().ok()?
                    }
                } else {
                    1.0
                };
                return Some((chan(parts[0])?, chan(parts[1])?, chan(parts[2])?, alpha));
            }
        }
    }
    None
}

fn fmt_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Interpolate two serialized values at `t`; discrete
/// fallback (t < 0.5 → from, else to) when no real
/// interpolation applies.
fn interpolate(from: &str, to: &str, t: f64) -> String {
    if from == to {
        return from.to_string();
    }
    if let (Some((a, ua)), Some((b, ub))) = (parse_number_unit(from), parse_number_unit(to)) {
        if ua == ub {
            return format!("{}{}", fmt_num(a + (b - a) * t), ua);
        }
        // Unitless zero adopts the other unit.
        if a == 0.0 && ua.is_empty() {
            return format!("{}{}", fmt_num(b * t), ub);
        }
        if b == 0.0 && ub.is_empty() {
            return format!("{}{}", fmt_num(a + (0.0 - a) * t), ua);
        }
    }
    if let (Some((r1, g1, b1, a1)), Some((r2, g2, b2, a2))) =
        (parse_color(from), parse_color(to))
    {
        let mix = |x: f64, y: f64| x + (y - x) * t;
        let (r, g, b, a) = (mix(r1, r2), mix(g1, g2), mix(b1, b2), mix(a1, a2));
        if a >= 0.999 {
            return format!(
                "rgb({}, {}, {})",
                r.round() as i64,
                g.round() as i64,
                b.round() as i64
            );
        }
        return format!(
            "rgba({}, {}, {}, {})",
            r.round() as i64,
            g.round() as i64,
            b.round() as i64,
            fmt_num(a)
        );
    }
    if let Some(v) = interpolate_transform(from, to, t) {
        return v;
    }
    if t < 0.5 {
        from.to_string()
    } else {
        to.to_string()
    }
}

fn parse_transform(s: &str) -> Option<Vec<(String, Vec<String>)>> {
    let s = s.trim();
    if s == "none" || s.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.trim().is_empty() {
        let open = rest.find('(')?;
        let name = rest[..open].trim().to_string();
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        let close = rest[open..].find(')')? + open;
        let args: Vec<String> = rest[open + 1..close]
            .split(|c| c == ',' || c == ' ')
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();
        out.push((name, args));
        rest = &rest[close + 1..];
    }
    Some(out)
}

fn interpolate_transform(from: &str, to: &str, t: f64) -> Option<String> {
    let a = parse_transform(from)?;
    let b = parse_transform(to)?;
    // `none` expands to identity functions matching the
    // other side for the common subset.
    let identity = |name: &str, args: &[String]| -> Vec<String> {
        args.iter()
            .map(|arg| {
                if name.starts_with("scale") {
                    "1".to_string()
                } else if let Some((_, unit)) = parse_number_unit(arg) {
                    format!("0{unit}")
                } else {
                    "0".to_string()
                }
            })
            .collect()
    };
    let (a, b) = if a.is_empty() && !b.is_empty() {
        (
            b.iter()
                .map(|(n, args)| (n.clone(), identity(n, args)))
                .collect::<Vec<_>>(),
            b,
        )
    } else if b.is_empty() && !a.is_empty() {
        let bb = a
            .iter()
            .map(|(n, args)| (n.clone(), identity(n, args)))
            .collect::<Vec<_>>();
        (a, bb)
    } else {
        (a, b)
    };
    if a.len() != b.len() {
        return None;
    }
    let mut parts = Vec::new();
    for ((na, aa), (nb, ab)) in a.iter().zip(b.iter()) {
        if !na.eq_ignore_ascii_case(nb) || aa.len() != ab.len() {
            return None;
        }
        let args: Vec<String> = aa
            .iter()
            .zip(ab.iter())
            .map(|(x, y)| interpolate(x, y, t))
            .collect();
        parts.push(format!("{na}({})", args.join(", ")));
    }
    Some(parts.join(" "))
}

// ---------------------------------------------------------------------------
// Keyframe / options parsing
// ---------------------------------------------------------------------------

fn camel_to_kebab(camel: &str) -> String {
    if camel == "cssFloat" {
        return "float".to_string();
    }
    let mut out = String::new();
    for c in camel.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn value_to_css_string(v: &BoaValue, ctx: &mut Context) -> Option<String> {
    if v.is_null() || v.is_undefined() {
        return None;
    }
    if let Some(n) = v.as_number() {
        return Some(fmt_num(n));
    }
    v.to_string(ctx).ok().map(|s| s.to_std_string_lossy())
}

fn own_keys(obj: &JsObject, ctx: &mut Context) -> Vec<String> {
    let Ok(keys) = obj.own_property_keys(ctx) else {
        return Vec::new();
    };
    keys.iter()
        .filter_map(|k| match k {
            boa_engine::property::PropertyKey::String(s) => Some(s.to_std_string_lossy()),
            boa_engine::property::PropertyKey::Index(i) => Some(i.get().to_string()),
            boa_engine::property::PropertyKey::Symbol(_) => None,
        })
        .collect()
}

fn distribute_offsets(frames: &mut [Option<f64>]) {
    let n = frames.len();
    if n == 0 {
        return;
    }
    if n == 1 {
        if frames[0].is_none() {
            frames[0] = Some(1.0);
        }
        return;
    }
    if frames[0].is_none() {
        frames[0] = Some(0.0);
    }
    if frames[n - 1].is_none() {
        frames[n - 1] = Some(1.0);
    }
    let mut i = 0;
    while i < n {
        if frames[i].is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let mut end = i;
        while frames[end].is_none() {
            end += 1;
        }
        let (a, b) = (frames[start].unwrap(), frames[end].unwrap());
        for (j, slot) in frames.iter_mut().enumerate().take(end).skip(i) {
            *slot = Some(a + (b - a) * ((j - start) as f64) / ((end - start) as f64));
        }
        i = end;
    }
}

/// Parse the keyframes argument (array form or
/// property-indexed form; null/undefined → empty).
fn parse_keyframes(
    arg: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<Vec<Keyframe>, boa_engine::JsError> {
    let Some(arg) = arg else {
        return Ok(Vec::new());
    };
    if arg.is_null() || arg.is_undefined() {
        return Ok(Vec::new());
    }
    let Some(obj) = arg.as_object() else {
        return Err(type_error("keyframes must be an object or null"));
    };
    if obj.is_array() {
        let len = obj
            .get(js_string!("length"), ctx)
            .ok()
            .and_then(|v| v.as_number())
            .unwrap_or(0.0)
            .max(0.0) as usize;
        let mut frames: Vec<Keyframe> = Vec::new();
        let mut offsets: Vec<Option<f64>> = Vec::new();
        for i in 0..len {
            let item = obj
                .get(js_string!(i.to_string()), ctx)
                .unwrap_or_else(|_| BoaValue::undefined());
            if item.is_null() || item.is_undefined() {
                continue;
            }
            let Some(item_obj) = item.as_object() else {
                return Err(type_error("keyframe must be an object"));
            };
            let mut frame = Keyframe {
                offset: 0.0,
                easing: None,
                composite: None,
                props: Vec::new(),
            };
            let mut offset = None;
            for key in own_keys(&item_obj, ctx) {
                let v = item_obj
                    .get(js_string!(key.clone()), ctx)
                    .unwrap_or_else(|_| BoaValue::undefined());
                match key.as_str() {
                    "offset" => {
                        if !v.is_null() && !v.is_undefined() {
                            let n = v.to_number(ctx)?;
                            if !(0.0..=1.0).contains(&n) {
                                return Err(type_error(
                                    "keyframe offset must be between 0 and 1",
                                ));
                            }
                            offset = Some(n);
                        }
                    }
                    "easing" => {
                        let s = value_to_css_string(&v, ctx).unwrap_or_default();
                        if !valid_easing(&s) {
                            return Err(type_error(format!("invalid easing '{s}'")));
                        }
                        frame.easing = Some(s);
                    }
                    "composite" => {
                        frame.composite = value_to_css_string(&v, ctx);
                    }
                    _ => {
                        if let Some(value) = value_to_css_string(&v, ctx) {
                            let kebab = if key.starts_with("--") {
                                key.clone()
                            } else {
                                camel_to_kebab(&key)
                            };
                            frame.props.push((key, kebab, value));
                        }
                    }
                }
            }
            frames.push(frame);
            offsets.push(offset);
        }
        distribute_offsets(&mut offsets);
        for (frame, offset) in frames.iter_mut().zip(offsets) {
            frame.offset = offset.unwrap_or(0.0);
        }
        frames.sort_by(|a, b| a.offset.partial_cmp(&b.offset).unwrap());
        return Ok(frames);
    }
    // Property-indexed form: { opacity: [0, 1], offset: [...] }
    let mut prop_lists: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut offsets: Vec<Option<f64>> = Vec::new();
    let mut easings: Vec<Option<String>> = Vec::new();
    let mut composites: Vec<Option<String>> = Vec::new();
    let mut count = 0usize;
    for key in own_keys(&obj, ctx) {
        let v = obj
            .get(js_string!(key.clone()), ctx)
            .unwrap_or_else(|_| BoaValue::undefined());
        let values: Vec<BoaValue> = match v.as_object().filter(|o| o.is_array()) {
            Some(arr) => {
                let len = arr
                    .get(js_string!("length"), ctx)
                    .ok()
                    .and_then(|x| x.as_number())
                    .unwrap_or(0.0)
                    .max(0.0) as usize;
                (0..len)
                    .map(|i| {
                        arr.get(js_string!(i.to_string()), ctx)
                            .unwrap_or_else(|_| BoaValue::undefined())
                    })
                    .collect()
            }
            None => vec![v],
        };
        match key.as_str() {
            "offset" => {
                offsets = values
                    .iter()
                    .map(|v| {
                        if v.is_null() || v.is_undefined() {
                            None
                        } else {
                            v.to_number(ctx).ok()
                        }
                    })
                    .collect();
                count = count.max(offsets.len());
            }
            "easing" => {
                easings = values
                    .iter()
                    .map(|v| value_to_css_string(v, ctx))
                    .collect();
                count = count.max(easings.len());
            }
            "composite" => {
                composites = values
                    .iter()
                    .map(|v| value_to_css_string(v, ctx))
                    .collect();
                count = count.max(composites.len());
            }
            _ => {
                let strs: Vec<String> = values
                    .iter()
                    .filter_map(|v| value_to_css_string(v, ctx))
                    .collect();
                count = count.max(strs.len());
                let kebab = if key.starts_with("--") {
                    key.clone()
                } else {
                    camel_to_kebab(&key)
                };
                prop_lists.push((key, kebab, strs));
            }
        }
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    if offsets.len() < count {
        offsets.resize(count, None);
    }
    distribute_offsets(&mut offsets);
    let mut frames = Vec::new();
    for i in 0..count {
        let mut frame = Keyframe {
            offset: offsets[i].unwrap_or(0.0),
            easing: easings.get(i).cloned().flatten(),
            composite: composites.get(i).cloned().flatten(),
            props: Vec::new(),
        };
        for (camel, kebab, values) in &prop_lists {
            if let Some(value) = values.get(i) {
                frame
                    .props
                    .push((camel.clone(), kebab.clone(), value.clone()));
            }
        }
        frames.push(frame);
    }
    frames.sort_by(|a, b| a.offset.partial_cmp(&b.offset).unwrap());
    Ok(frames)
}

struct ParsedOptions {
    timing: Timing,
    id: String,
    pseudo: Option<String>,
    composite: String,
    iteration_composite: String,
}

fn parse_options(
    arg: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<ParsedOptions, boa_engine::JsError> {
    let mut out = ParsedOptions {
        timing: Timing::default(),
        id: String::new(),
        pseudo: None,
        composite: "replace".to_string(),
        iteration_composite: "replace".to_string(),
    };
    let Some(arg) = arg else { return Ok(out) };
    if arg.is_null() || arg.is_undefined() {
        return Ok(out);
    }
    if let Some(n) = arg.as_number() {
        if n < 0.0 || n.is_nan() {
            return Err(type_error("duration must be non-negative"));
        }
        out.timing.duration = n;
        return Ok(out);
    }
    let Some(obj) = arg.as_object() else {
        return Err(type_error("options must be a number or object"));
    };
    let get_num = |name: &str, ctx: &mut Context| -> Option<f64> {
        obj.get(js_string!(name), ctx)
            .ok()
            .filter(|v| !v.is_undefined())
            .and_then(|v| v.to_number(ctx).ok())
    };
    let get_str = |name: &str, ctx: &mut Context| -> Option<String> {
        obj.get(js_string!(name), ctx)
            .ok()
            .filter(|v| !v.is_undefined() && !v.is_null())
            .and_then(|v| value_to_css_string(&v, ctx))
    };
    if let Some(v) = get_num("duration", ctx) {
        if v < 0.0 || v.is_nan() {
            return Err(type_error("duration must be non-negative"));
        }
        out.timing.duration = v;
    }
    if let Some(v) = get_num("delay", ctx) {
        out.timing.delay = v;
    }
    if let Some(v) = get_num("endDelay", ctx) {
        out.timing.end_delay = v;
    }
    if let Some(v) = get_num("iterations", ctx) {
        if v < 0.0 || v.is_nan() {
            return Err(type_error("iterations must be non-negative"));
        }
        out.timing.iterations = v;
    }
    if let Some(v) = get_num("iterationStart", ctx) {
        if v < 0.0 || v.is_nan() {
            return Err(type_error("iterationStart must be non-negative"));
        }
        out.timing.iteration_start = v;
    }
    if let Some(v) = get_str("direction", ctx) {
        if !matches!(
            v.as_str(),
            "normal" | "reverse" | "alternate" | "alternate-reverse"
        ) {
            return Err(type_error(format!("invalid direction '{v}'")));
        }
        out.timing.direction = v;
    }
    if let Some(v) = get_str("fill", ctx) {
        let v = if v == "auto" { "none".to_string() } else { v };
        if !matches!(v.as_str(), "none" | "forwards" | "backwards" | "both") {
            return Err(type_error(format!("invalid fill '{v}'")));
        }
        out.timing.fill = v;
    }
    if let Some(v) = get_str("easing", ctx) {
        if !valid_easing(&v) {
            return Err(type_error(format!("invalid easing '{v}'")));
        }
        out.timing.easing = v;
    }
    if let Some(v) = get_str("id", ctx) {
        out.id = v;
    }
    out.pseudo = get_str("pseudoElement", ctx);
    if let Some(v) = get_str("composite", ctx) {
        out.composite = v;
    }
    if let Some(v) = get_str("iterationComposite", ctx) {
        out.iteration_composite = v;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Sampling + application
// ---------------------------------------------------------------------------

/// Sample the effect at a local time into declarations.
/// `base` resolves the underlying computed value for
/// properties whose keyframes do not cover offset 0/1.
fn sample_effect(
    effect: &EffectInner,
    local: f64,
    base: &dyn Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    let (in_effect, progress, _iteration) = directed_progress(&effect.timing, local);
    if !in_effect || effect.keyframes.is_empty() {
        return Vec::new();
    }
    // Property set in first-appearance order.
    let mut props: Vec<String> = Vec::new();
    for frame in &effect.keyframes {
        for (_, kebab, _) in &frame.props {
            if !props.contains(kebab) {
                props.push(kebab.clone());
            }
        }
    }
    let mut out = Vec::new();
    for prop in props {
        // Keyframes carrying this property, offset-sorted.
        let mut points: Vec<(f64, String, Option<String>)> = effect
            .keyframes
            .iter()
            .filter_map(|f| {
                f.props
                    .iter()
                    .find(|(_, k, _)| *k == prop)
                    .map(|(_, _, v)| (f.offset, v.clone(), f.easing.clone()))
            })
            .collect();
        if points.is_empty() {
            continue;
        }
        if points[0].0 > 0.0 {
            if let Some(b) = base(&prop) {
                points.insert(0, (0.0, b, None));
            }
        }
        if points[points.len() - 1].0 < 1.0 {
            if let Some(b) = base(&prop) {
                points.push((1.0, b, None));
            }
        }
        let value = if progress <= points[0].0 {
            points[0].1.clone()
        } else if progress >= points[points.len() - 1].0 {
            points[points.len() - 1].1.clone()
        } else {
            let mut v = points[points.len() - 1].1.clone();
            for w in points.windows(2) {
                let (o1, v1, easing) = &w[0];
                let (o2, v2, _) = &w[1];
                if progress >= *o1 && progress <= *o2 {
                    let span = o2 - o1;
                    let local_t = if span > 0.0 {
                        (progress - o1) / span
                    } else {
                        1.0
                    };
                    // Per-keyframe easing applies to the
                    // interval starting at that keyframe;
                    // the effect easing applies to the whole
                    // iteration progress first (spec order:
                    // effect easing transforms progress, then
                    // keyframe easing transforms the interval).
                    let eased = match easing {
                        Some(e) => apply_easing(e, local_t),
                        None => local_t,
                    };
                    v = interpolate(v1, v2, eased);
                    break;
                }
            }
            v
        };
        out.push((prop, value));
    }
    out
}

/// Sample with the effect-level easing applied to progress.
/// `sample_effect` receives the already-directed progress;
/// this wrapper folds the effect easing in by remapping the
/// local time is wrong, so instead the easing is applied
/// inside via a progress override — implemented by sampling
/// at a synthetic local time is fragile. The direct path:
/// compute progress, ease it, then interpolate keyframes at
/// the eased progress.
fn sample_animation(
    anim: &mut AnimInner,
    state: &Rc<RefCell<HostState>>,
) -> Vec<(String, String)> {
    let Some(effect_rc) = &anim.effect else {
        return Vec::new();
    };
    let Some(local) = current_time(anim, state) else {
        return Vec::new();
    };
    let effect = effect_rc.borrow();
    let (in_effect, progress, _) = directed_progress(&effect.timing, local);
    if !in_effect {
        return Vec::new();
    }
    let eased_progress = apply_easing(&effect.timing.easing, progress);
    // Reuse sample_effect by constructing a timing whose
    // directed progress is exactly eased_progress: a
    // 1ms linear normal effect sampled at eased_progress.
    let mut synthetic = effect.clone();
    synthetic.timing = Timing {
        duration: 1.0,
        fill: "both".to_string(),
        ..Timing::default()
    };
    let target = effect.target.clone();
    drop(effect);
    if let Some(effect_rc) = &anim.effect {
        effect_rc.borrow_mut().computed_local = Some(local);
    }
    // Capture underlying values once, before this
    // animation's overlay can feed back into them.
    if anim.base_cache.is_empty() {
        if let Some(node) = &target {
            if let Some(hook) = state.borrow().shared.borrow().style_hook.clone() {
                let style = hook(node);
                for frame in &synthetic.keyframes {
                    for (_, kebab, _) in &frame.props {
                        if !anim.base_cache.contains_key(kebab) {
                            let v = crate::inner_text::computed_prop_string(
                                style.as_deref(),
                                kebab,
                            );
                            if !v.is_empty() {
                                anim.base_cache.insert(kebab.clone(), v);
                            }
                        }
                    }
                }
            }
        }
    }
    let base_cache = anim.base_cache.clone();
    let base = |prop: &str| -> Option<String> { base_cache.get(prop).cloned() };
    sample_effect(&synthetic, eased_progress, &base)
}

/// Push the animation's current sampled declarations into
/// the style overlay (or clear them), bumping the style
/// generation when anything changed.
fn apply_animation(
    anim_rc: &Rc<RefCell<AnimInner>>,
    state: &Rc<RefCell<HostState>>,
) {
    let decls = {
        let mut anim = anim_rc.borrow_mut();
        sample_animation(&mut anim, state)
    };
    let mut anim = anim_rc.borrow_mut();
    let target = anim
        .effect
        .as_ref()
        .and_then(|e| e.borrow().target.clone());
    let overlay_kind = match anim.kind {
        AnimKind::CssTransition { .. } => veyra_style::animation::OverlayKind::Transition,
        _ => veyra_style::animation::OverlayKind::Animation,
    };
    let mut changed = false;
    if let Some(old) = &anim.applied_target {
        if target.as_ref().map(|t| !Rc::ptr_eq(t, old)).unwrap_or(true) {
            changed |= veyra_style::animation::set_animated(old, anim.id, Vec::new());
            anim.applied_target = None;
        }
    }
    if let Some(node) = &target {
        changed |= veyra_style::animation::set_animated_kind(
            node,
            anim.id,
            overlay_kind,
            decls.clone(),
        );
        if !decls.is_empty() {
            anim.applied_target = Some(node.clone());
        } else if anim.applied_target.is_some() {
            anim.applied_target = None;
        }
    }
    drop(anim);
    if changed {
        mark_overlay_changed(state);
    }
}

fn clear_animation(anim_rc: &Rc<RefCell<AnimInner>>, state: &Rc<RefCell<HostState>>) {
    let mut anim = anim_rc.borrow_mut();
    if let Some(old) = anim.applied_target.take() {
        if veyra_style::animation::set_animated(&old, anim.id, Vec::new()) {
            drop(anim);
            mark_overlay_changed(state);
        }
    }
}

// ---------------------------------------------------------------------------
// Registry + frame loop
// ---------------------------------------------------------------------------

fn registry_objects(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Vec<JsObject> {
    let Some(arr) = get_from_refs(state, "__animations", ctx).and_then(|v| v.as_object())
    else {
        return Vec::new();
    };
    let len = arr
        .get(js_string!("length"), ctx)
        .ok()
        .and_then(|v| v.as_number())
        .unwrap_or(0.0)
        .max(0.0) as usize;
    (0..len)
        .filter_map(|i| {
            arr.get(js_string!(i.to_string()), ctx)
                .ok()
                .and_then(|v| v.as_object())
        })
        .collect()
}

fn register_animation(
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let mut objects = registry_objects(ctx, state);
    if objects.iter().any(|o| JsObject::equals(o, obj)) {
        return;
    }
    objects.push(obj.clone());
    let arr = JsArray::from_iter(objects.into_iter().map(BoaValue::from), ctx);
    store_in_refs(state, "__animations", BoaValue::from(arr), ctx);
}

fn unregister_animation(
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let objects: Vec<JsObject> = registry_objects(ctx, state)
        .into_iter()
        .filter(|o| !JsObject::equals(o, obj))
        .collect();
    let arr = JsArray::from_iter(objects.into_iter().map(BoaValue::from), ctx);
    store_in_refs(state, "__animations", BoaValue::from(arr), ctx);
}

fn this_animation(
    this: &BoaValue,
) -> Result<(JsObject, Rc<RefCell<AnimInner>>), boa_engine::JsError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Animation object"));
    };
    let inner = obj.downcast_ref::<AnimData>().map(|d| d.inner.clone());
    match inner {
        Some(inner) => Ok((obj, inner)),
        None => Err(type_error("method called on a non-Animation object")),
    }
}

fn this_effect(
    this: &BoaValue,
) -> Result<(JsObject, Rc<RefCell<EffectInner>>), boa_engine::JsError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-KeyframeEffect object",
        ));
    };
    let inner = obj.downcast_ref::<EffectData>().map(|d| d.inner.clone());
    match inner {
        Some(inner) => Ok((obj, inner)),
        None => Err(type_error(
            "method called on a non-KeyframeEffect object",
        )),
    }
}

// ---------------------------------------------------------------------------
// Promises + events
// ---------------------------------------------------------------------------

fn ensure_finished_promise(
    anim_rc: &Rc<RefCell<AnimInner>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let id = anim_rc.borrow().id;
    let key = format!("__anim_finished_{id}");
    if let Some(existing) = get_from_refs(state, &key, ctx).filter(|v| !v.is_undefined()) {
        return existing;
    }
    let (promise, deferred) = match deferred_promise(ctx, state) {
        Ok(pair) => pair,
        Err(_) => return BoaValue::undefined(),
    };
    anim_rc.borrow_mut().finished_deferred = Some(deferred);
    store_in_refs(state, &key, promise.clone(), ctx);
    promise
}

fn ensure_ready_promise(
    anim_rc: &Rc<RefCell<AnimInner>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let id = anim_rc.borrow().id;
    let key = format!("__anim_ready_{id}");
    if let Some(existing) = get_from_refs(state, &key, ctx).filter(|v| !v.is_undefined()) {
        return existing;
    }
    let (promise, deferred) = match deferred_promise(ctx, state) {
        Ok(pair) => pair,
        Err(_) => return BoaValue::undefined(),
    };
    anim_rc.borrow_mut().ready_deferred = Some(deferred);
    store_in_refs(state, &key, promise.clone(), ctx);
    promise
}

/// Reset finished/ready promises for a fresh play cycle
/// (spec: playing again after finish/cancel mints new
/// promises).
fn reset_promises(
    anim_rc: &Rc<RefCell<AnimInner>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let id = anim_rc.borrow().id;
    delete_from_refs(state, &format!("__anim_finished_{id}"), ctx);
    delete_from_refs(state, &format!("__anim_ready_{id}"), ctx);
    let mut anim = anim_rc.borrow_mut();
    anim.finished_deferred = None;
    anim.ready_deferred = None;
}

fn resolve_ready(
    anim_rc: &Rc<RefCell<AnimInner>>,
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let _ = ensure_ready_promise(anim_rc, ctx, state);
    if let Some(deferred) = anim_rc.borrow_mut().ready_deferred.take() {
        resolve_deferred(ctx, state, deferred, BoaValue::from(obj.clone()));
    }
}

fn fire_animation_event(
    anim_rc: &Rc<RefCell<AnimInner>>,
    obj: &JsObject,
    event_type: &str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    // Build an AnimationPlaybackEvent (falls back to Event).
    let global = ctx.global_object();
    let ctor = global
        .get(js_string!("AnimationPlaybackEvent"), ctx)
        .ok()
        .and_then(|v| v.as_object())
        .and_then(JsFunction::from_object)
        .or_else(|| {
            global
                .get(js_string!("Event"), ctx)
                .ok()
                .and_then(|v| v.as_object())
                .and_then(JsFunction::from_object)
        });
    let Some(ctor) = ctor else { return };
    let (ct, timeline_time) = {
        let anim = anim_rc.borrow();
        (current_time(&anim, state), now_ms(state))
    };
    let init = ObjectInitializer::new(ctx)
        .property(
            js_string!("currentTime"),
            ct.map(BoaValue::from).unwrap_or_else(BoaValue::null),
            boa_engine::property::Attribute::all(),
        )
        .property(
            js_string!("timelineTime"),
            BoaValue::from(timeline_time),
            boa_engine::property::Attribute::all(),
        )
        .build();
    let Ok(event) = ctor.construct(&[js_str(event_type), BoaValue::from(init)], None, ctx)
    else {
        return;
    };
    let _ = define_data(
        &event,
        "target",
        BoaValue::from(obj.clone()),
        true,
        true,
        true,
        ctx,
    );
    let _ = define_data(
        &event,
        "currentTarget",
        BoaValue::from(obj.clone()),
        true,
        true,
        true,
        ctx,
    );
    let event_value = BoaValue::from(event);
    // Handler property first, then listeners (registration
    // order between the two is not observable in tier 1).
    let (handler, listeners) = {
        let anim = anim_rc.borrow();
        let handler = match event_type {
            "finish" => anim.onfinish,
            "cancel" => anim.oncancel,
            "remove" => anim.onremove,
            _ => None,
        };
        let listeners: Vec<(u64, bool)> = anim
            .listeners
            .iter()
            .filter(|(t, _, _)| t == event_type)
            .map(|(_, id, once)| (*id, *once))
            .collect();
        (handler, listeners)
    };
    let mut call = |ref_id: u64| {
        if let Some(cb) = get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
            .and_then(|v| v.as_object())
            .and_then(JsFunction::from_object)
        {
            let _ = cb.call(&BoaValue::from(obj.clone()), &[event_value.clone()], ctx);
        }
    };
    if let Some(ref_id) = handler {
        call(ref_id);
    }
    let mut once_fired = Vec::new();
    for (ref_id, once) in listeners {
        call(ref_id);
        if once {
            once_fired.push(ref_id);
        }
    }
    if !once_fired.is_empty() {
        anim_rc
            .borrow_mut()
            .listeners
            .retain(|(_, id, _)| !once_fired.contains(id));
        for ref_id in once_fired {
            delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
        }
    }
}

/// Transition a running animation that reached its end into
/// the finished state: hold at the endpoint, apply the fill
/// sample, resolve `finished`, fire `finish`.
fn finish_animation(
    anim_rc: &Rc<RefCell<AnimInner>>,
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    {
        let mut anim = anim_rc.borrow_mut();
        if anim.finished {
            return;
        }
        let end = effect_end(&anim);
        anim.hold_time = Some(if anim.playback_rate < 0.0 {
            0.0
        } else if end.is_finite() {
            end
        } else {
            current_time(&anim, state).unwrap_or(0.0)
        });
        anim.start_time = None;
        anim.finished = true;
    }
    apply_animation(anim_rc, state);
    let _ = ensure_finished_promise(anim_rc, ctx, state);
    if let Some(deferred) = anim_rc.borrow_mut().finished_deferred.take() {
        resolve_deferred(ctx, state, deferred, BoaValue::from(obj.clone()));
    }
    resolve_ready(anim_rc, obj, ctx, state);
    fire_animation_event(anim_rc, obj, "finish", ctx, state);
    // M265: CSS end events + registry cleanup. A finished
    // transition always leaves getAnimations; a finished
    // CSS animation leaves unless it fills forwards.
    let (kind, target, timing) = {
        let anim = anim_rc.borrow();
        (
            anim.kind.clone(),
            anim.effect
                .as_ref()
                .and_then(|e| e.borrow().target.clone()),
            anim.effect.as_ref().map(|e| e.borrow().timing.clone()),
        )
    };
    if !matches!(kind, AnimKind::Waapi) && !anim_rc.borrow().end_event_fired {
        anim_rc.borrow_mut().end_event_fired = true;
        if let (Some(node), Some(timing)) = (&target, &timing) {
            match &kind {
                AnimKind::CssAnimation { name, .. } => {
                    if !anim_rc.borrow().start_event_fired {
                        anim_rc.borrow_mut().start_event_fired = true;
                        dispatch_css_event(
                            ctx,
                            state,
                            node,
                            "animationstart",
                            name,
                            (-timing.delay).max(0.0) / 1000.0,
                        );
                    }
                    dispatch_css_event(
                        ctx,
                        state,
                        node,
                        "animationend",
                        name,
                        timing.active_duration() / 1000.0,
                    );
                }
                AnimKind::CssTransition { property, .. } => {
                    if !anim_rc.borrow().start_event_fired {
                        anim_rc.borrow_mut().start_event_fired = true;
                        dispatch_css_event(
                            ctx,
                            state,
                            node,
                            "transitionstart",
                            property,
                            (-timing.delay).max(0.0) / 1000.0,
                        );
                    }
                    dispatch_css_event(
                        ctx,
                        state,
                        node,
                        "transitionend",
                        property,
                        timing.duration / 1000.0,
                    );
                }
                AnimKind::Waapi => {}
            }
        }
        let keep = match (&kind, &timing) {
            (AnimKind::CssAnimation { .. }, Some(t)) => {
                matches!(t.fill.as_str(), "forwards" | "both")
            }
            _ => false,
        };
        if !keep {
            // Clear the overlay (fill none/backwards shows
            // the underlying value) and leave the registry.
            clear_animation(anim_rc, state);
            unregister_animation(obj, ctx, state);
        }
    }
}

/// M265: dispatch an AnimationEvent/TransitionEvent at the
/// target element (bubbling, not cancelable) — the
/// `dispatch_toggle_event` construction pattern.
fn dispatch_css_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    event_type: &str,
    name: &str,
    elapsed_s: f64,
) {
    let ctor_name = if event_type.starts_with("transition") {
        "TransitionEvent"
    } else {
        "AnimationEvent"
    };
    let global = ctx.global_object();
    let Ok(ctor) = global.get(js_string!(ctor_name), ctx) else {
        return;
    };
    let Some(ctor_fn) = ctor.as_object().and_then(JsFunction::from_object) else {
        return;
    };
    let name_key = if ctor_name == "TransitionEvent" {
        "propertyName"
    } else {
        "animationName"
    };
    let init = ObjectInitializer::new(ctx)
        .property(js_string!("bubbles"), BoaValue::from(true), boa_engine::property::Attribute::all())
        .property(js_string!(name_key), js_str(name), boa_engine::property::Attribute::all())
        .property(
            js_string!("elapsedTime"),
            BoaValue::from(elapsed_s),
            boa_engine::property::Attribute::all(),
        )
        .property(js_string!("pseudoElement"), js_str(""), boa_engine::property::Attribute::all())
        .build();
    let Ok(event) = ctor_fn.construct(&[js_str(event_type), BoaValue::from(init)], None, ctx)
    else {
        return;
    };
    let target = wrap_node(node, ctx, state);
    if let Ok(dispatch) = target.get(js_string!("dispatchEvent"), ctx) {
        if let Some(dispatch_fn) = dispatch.as_object().and_then(JsFunction::from_object) {
            let _ = dispatch_fn.call(&BoaValue::from(target), &[BoaValue::from(event)], ctx);
        }
    }
}

/// M265: per-frame CSS event checks (start / iteration).
/// End events ride `finish_animation`.
fn css_frame_events(
    anim_rc: &Rc<RefCell<AnimInner>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let (kind, target, timing, local, start_fired, last_iteration) = {
        let anim = anim_rc.borrow();
        (
            anim.kind.clone(),
            anim.effect
                .as_ref()
                .and_then(|e| e.borrow().target.clone()),
            anim.effect.as_ref().map(|e| e.borrow().timing.clone()),
            current_time(&anim, state),
            anim.start_event_fired,
            anim.last_iteration,
        )
    };
    let (Some(node), Some(timing), Some(local)) = (target, timing, local) else {
        return;
    };
    match &kind {
        AnimKind::CssAnimation { name, .. } => {
            if !start_fired && local >= timing.delay {
                anim_rc.borrow_mut().start_event_fired = true;
                dispatch_css_event(
                    ctx,
                    state,
                    &node,
                    "animationstart",
                    name,
                    (-timing.delay).max(0.0) / 1000.0,
                );
            }
            if timing.duration > 0.0
                && local >= timing.delay
                && local < timing.delay + timing.active_duration()
            {
                let iteration = ((local - timing.delay) / timing.duration).floor();
                if iteration > last_iteration && iteration >= 1.0 {
                    anim_rc.borrow_mut().last_iteration = iteration;
                    dispatch_css_event(
                        ctx,
                        state,
                        &node,
                        "animationiteration",
                        name,
                        iteration * timing.duration / 1000.0,
                    );
                }
            }
        }
        AnimKind::CssTransition { property, .. } => {
            if !start_fired && local >= timing.delay {
                anim_rc.borrow_mut().start_event_fired = true;
                dispatch_css_event(
                    ctx,
                    state,
                    &node,
                    "transitionstart",
                    property,
                    (-timing.delay).max(0.0) / 1000.0,
                );
            }
        }
        AnimKind::Waapi => {}
    }
}

/// One frame tick: sample every registered animation,
/// finish the ones that ended, resolve ready promises,
/// and re-schedule while anything is running.
fn frame_tick(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    delete_from_refs(state, "__anim_frame_pending", ctx);
    // M265: pick up CSS animation/transition changes made
    // since the last frame before sampling.
    sync_css_animations(ctx, state);
    let objects = registry_objects(ctx, state);
    let mut any_running = false;
    for obj in &objects {
        let Some(anim_rc) = obj
            .downcast_ref::<AnimData>()
            .map(|d| d.inner.clone())
        else {
            continue;
        };
        let ps = play_state(&anim_rc.borrow(), state);
        match ps {
            "running" => {
                any_running = true;
                apply_animation(&anim_rc, state);
                resolve_ready(&anim_rc, obj, ctx, state);
                css_frame_events(&anim_rc, ctx, state);
            }
            "paused" => {
                css_frame_events(&anim_rc, ctx, state);
            }
            "finished" => {
                if !anim_rc.borrow().finished {
                    finish_animation(&anim_rc, obj, ctx, state);
                }
            }
            _ => {}
        }
    }
    if any_running {
        schedule_frame(ctx, state);
    }
}

fn schedule_frame(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    if get_from_refs(state, "__anim_frame_pending", ctx)
        .is_some_and(|v| v.to_boolean())
    {
        return;
    }
    store_in_refs(state, "__anim_frame_pending", BoaValue::from(true), ctx);
    let ref_id = next_ref_id(state);
    let callback = FunctionObjectBuilder::new(
        ctx.realm(),
        make_native(state, |_this, _args, state, ctx| {
            frame_tick(ctx, state);
            Ok(BoaValue::undefined())
        }),
    )
    .name("")
    .length(1)
    .build();
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(callback),
        ctx,
    );
    let mut borrowed = state.borrow_mut();
    let id = borrowed.next_raf_id;
    borrowed.next_raf_id += 1;
    borrowed.raf_callbacks.insert(id, ref_id);
}

// ---------------------------------------------------------------------------
// Playback control
// ---------------------------------------------------------------------------

fn play_animation(
    anim_rc: &Rc<RefCell<AnimInner>>,
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let now = now_ms(state);
    {
        let mut anim = anim_rc.borrow_mut();
        let end = effect_end(&anim);
        let ct = current_time(&anim, state);
        let was_finished = anim.finished;
        if was_finished {
            anim.finished = false;
        }
        let mut current = ct.unwrap_or(0.0);
        if anim.playback_rate > 0.0
            && (ct.is_none() || (end.is_finite() && current >= end))
        {
            current = 0.0;
        }
        if anim.playback_rate < 0.0 && (ct.is_none() || current <= 0.0) {
            current = if end.is_finite() { end } else { 0.0 };
        }
        if was_finished || ct.is_none() {
            drop(anim);
            reset_promises(anim_rc, ctx, state);
            anim = anim_rc.borrow_mut();
        }
        if anim.playback_rate == 0.0 {
            anim.hold_time = Some(current);
            anim.start_time = None;
        } else {
            anim.hold_time = None;
            anim.start_time = Some(now - current / anim.playback_rate);
        }
    }
    register_animation(obj, ctx, state);
    apply_animation(anim_rc, state);
    // Zero-duration / already-ended animations finish on
    // the next frame tick, like Chrome.
    schedule_frame(ctx, state);
}

fn pause_animation(
    anim_rc: &Rc<RefCell<AnimInner>>,
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    {
        let mut anim = anim_rc.borrow_mut();
        if anim.start_time.is_none() && anim.hold_time.is_none() {
            // Pausing an idle animation holds it at 0
            // (spec: pending pause task, currentTime 0).
            anim.hold_time = Some(0.0);
        } else if anim.hold_time.is_none() {
            let ct = current_time(&anim, state).unwrap_or(0.0);
            anim.hold_time = Some(ct);
            anim.start_time = None;
        }
    }
    register_animation(obj, ctx, state);
    apply_animation(anim_rc, state);
    resolve_ready(anim_rc, obj, ctx, state);
}

fn cancel_animation(
    anim_rc: &Rc<RefCell<AnimInner>>,
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let was_idle = {
        let anim = anim_rc.borrow();
        anim.start_time.is_none() && anim.hold_time.is_none()
    };
    if was_idle {
        return;
    }
    clear_animation(anim_rc, state);
    {
        let mut anim = anim_rc.borrow_mut();
        anim.start_time = None;
        anim.hold_time = None;
        anim.finished = false;
    }
    let _ = ensure_finished_promise(anim_rc, ctx, state);
    if let Some(deferred) = anim_rc.borrow_mut().finished_deferred.take() {
        let reason = crate::bindings::named_error(
            ctx,
            "AbortError",
            "The animation was canceled.",
        )
        .unwrap_or_else(|_| js_str("AbortError"));
        reject_deferred(ctx, state, deferred, reason);
    }
    unregister_animation(obj, ctx, state);
    fire_animation_event(anim_rc, obj, "cancel", ctx, state);
    // M265: CSS animations/transitions fire their cancel
    // event at the target element (style-change removal and
    // script cancel() alike).
    let (kind, target) = {
        let anim = anim_rc.borrow();
        (
            anim.kind.clone(),
            anim.effect
                .as_ref()
                .and_then(|e| e.borrow().target.clone()),
        )
    };
    if let Some(node) = target {
        match &kind {
            AnimKind::CssAnimation { name, .. } => {
                dispatch_css_event(ctx, state, &node, "animationcancel", name, 0.0);
            }
            AnimKind::CssTransition { property, .. } => {
                dispatch_css_event(ctx, state, &node, "transitioncancel", property, 0.0);
            }
            AnimKind::Waapi => {}
        }
    }
}

/// M265: script playback control on a CSS animation /
/// transition takes over from the stylesheet until the
/// spec changes again.
fn mark_script_override(inner: &Rc<RefCell<AnimInner>>) {
    let mut anim = inner.borrow_mut();
    if !matches!(anim.kind, AnimKind::Waapi) {
        anim.script_override = true;
    }
}

// ---------------------------------------------------------------------------
// Object construction
// ---------------------------------------------------------------------------

fn proto_from_refs(
    state: &Rc<RefCell<HostState>>,
    key: &str,
    ctx: &mut Context,
) -> Option<JsObject> {
    get_from_refs(state, key, ctx).and_then(|v| v.as_object())
}

fn make_effect_object(
    inner: Rc<RefCell<EffectInner>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    ensure_protos(ctx, state);
    let proto = proto_from_refs(state, "__keyframe_effect_proto", ctx)
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    BoaValue::from(
        ObjectInitializer::with_native_data_and_proto(EffectData { inner }, proto, ctx)
            .build(),
    )
}

fn make_animation_object(
    inner: Rc<RefCell<AnimInner>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    ensure_protos(ctx, state);
    let proto_key = match inner.borrow().kind {
        AnimKind::CssAnimation { .. } => "__css_animation_proto",
        AnimKind::CssTransition { .. } => "__css_transition_proto",
        AnimKind::Waapi => "__animation_proto",
    };
    let proto = proto_from_refs(state, proto_key, ctx)
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    ObjectInitializer::with_native_data_and_proto(AnimData { inner }, proto, ctx).build()
}

fn new_anim_inner(
    state: &Rc<RefCell<HostState>>,
    effect: Option<Rc<RefCell<EffectInner>>>,
    name: String,
) -> Rc<RefCell<AnimInner>> {
    Rc::new(RefCell::new(AnimInner {
        id: next_ref_id(state),
        name,
        effect,
        start_time: None,
        hold_time: None,
        playback_rate: 1.0,
        finished: false,
        replace_state: "active".to_string(),
        finished_deferred: None,
        ready_deferred: None,
        onfinish: None,
        oncancel: None,
        onremove: None,
        listeners: Vec::new(),
        applied_target: None,
        base_cache: std::collections::HashMap::new(),
        kind: AnimKind::Waapi,
        script_override: false,
        start_event_fired: false,
        end_event_fired: false,
        last_iteration: 0.0,
    }))
}

fn timing_object(timing: &Timing, ctx: &mut Context) -> BoaValue {
    let obj = ObjectInitializer::new(ctx)
        .property(js_string!("delay"), BoaValue::from(timing.delay), boa_engine::property::Attribute::all())
        .property(js_string!("endDelay"), BoaValue::from(timing.end_delay), boa_engine::property::Attribute::all())
        .property(js_string!("fill"), js_str(&timing.fill), boa_engine::property::Attribute::all())
        .property(js_string!("iterationStart"), BoaValue::from(timing.iteration_start), boa_engine::property::Attribute::all())
        .property(js_string!("iterations"), BoaValue::from(timing.iterations), boa_engine::property::Attribute::all())
        .property(js_string!("duration"), BoaValue::from(timing.duration), boa_engine::property::Attribute::all())
        .property(js_string!("direction"), js_str(&timing.direction), boa_engine::property::Attribute::all())
        .property(js_string!("easing"), js_str(&timing.easing), boa_engine::property::Attribute::all())
        .build();
    BoaValue::from(obj)
}

// ---------------------------------------------------------------------------
// Prototypes
// ---------------------------------------------------------------------------

fn ensure_protos(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    if proto_from_refs(state, "__animation_proto", ctx).is_some() {
        return;
    }
    let object_proto = ctx.intrinsics().constructors().object().prototype();
    let event_target_proto = proto_from_refs(state, "__event_target_proto", ctx)
        .unwrap_or_else(|| object_proto.clone());

    // AnimationTimeline → DocumentTimeline.
    let timeline_proto =
        JsObject::from_proto_and_data(Some(event_target_proto.clone()), ());
    set_to_string_tag(&timeline_proto, "AnimationTimeline", ctx);
    {
        let get = native_fn(ctx, "get currentTime", 0, state, |_this, _a, state, _c| {
            Ok(BoaValue::from(now_ms(state)))
        });
        let _ = define_accessor(&timeline_proto, "currentTime", Some(get), None, ctx);
    }
    store_in_refs(
        state,
        "__animation_timeline_proto",
        BoaValue::from(timeline_proto.clone()),
        ctx,
    );
    let document_timeline_proto =
        JsObject::from_proto_and_data(Some(timeline_proto), ());
    set_to_string_tag(&document_timeline_proto, "DocumentTimeline", ctx);
    {
        let get = native_fn(ctx, "get originTime", 0, state, |_this, _a, _s, _c| {
            Ok(BoaValue::from(0.0))
        });
        let _ = define_accessor(&document_timeline_proto, "originTime", Some(get), None, ctx);
    }
    store_in_refs(
        state,
        "__document_timeline_proto",
        BoaValue::from(document_timeline_proto),
        ctx,
    );

    // AnimationEffect → KeyframeEffect.
    let effect_proto = JsObject::from_proto_and_data(Some(object_proto.clone()), ());
    set_to_string_tag(&effect_proto, "AnimationEffect", ctx);
    store_in_refs(
        state,
        "__animation_effect_proto",
        BoaValue::from(effect_proto.clone()),
        ctx,
    );
    let keyframe_proto = JsObject::from_proto_and_data(Some(effect_proto), ());
    set_to_string_tag(&keyframe_proto, "KeyframeEffect", ctx);
    install_keyframe_effect_members(&keyframe_proto, ctx, state);
    store_in_refs(
        state,
        "__keyframe_effect_proto",
        BoaValue::from(keyframe_proto),
        ctx,
    );

    // Animation (EventTarget subclass).
    let animation_proto =
        JsObject::from_proto_and_data(Some(event_target_proto), ());
    set_to_string_tag(&animation_proto, "Animation", ctx);
    install_animation_members(&animation_proto, ctx, state);
    store_in_refs(
        state,
        "__animation_proto",
        BoaValue::from(animation_proto.clone()),
        ctx,
    );

    // M265: CSSAnimation / CSSTransition subclass Animation.
    let css_animation_proto =
        JsObject::from_proto_and_data(Some(animation_proto.clone()), ());
    set_to_string_tag(&css_animation_proto, "CSSAnimation", ctx);
    {
        let get = native_fn(ctx, "get animationName", 0, state, |this, _a, _s, _c| {
            let (_, inner) = this_animation(this)?;
            let name = match &inner.borrow().kind {
                AnimKind::CssAnimation { name, .. } => name.clone(),
                _ => String::new(),
            };
            Ok(js_str(&name))
        });
        let _ = define_accessor(&css_animation_proto, "animationName", Some(get), None, ctx);
    }
    store_in_refs(
        state,
        "__css_animation_proto",
        BoaValue::from(css_animation_proto),
        ctx,
    );
    let css_transition_proto =
        JsObject::from_proto_and_data(Some(animation_proto), ());
    set_to_string_tag(&css_transition_proto, "CSSTransition", ctx);
    {
        let get = native_fn(ctx, "get transitionProperty", 0, state, |this, _a, _s, _c| {
            let (_, inner) = this_animation(this)?;
            let prop = match &inner.borrow().kind {
                AnimKind::CssTransition { property, .. } => property.clone(),
                _ => String::new(),
            };
            Ok(js_str(&prop))
        });
        let _ = define_accessor(
            &css_transition_proto,
            "transitionProperty",
            Some(get),
            None,
            ctx,
        );
    }
    store_in_refs(
        state,
        "__css_transition_proto",
        BoaValue::from(css_transition_proto),
        ctx,
    );
}

fn install_keyframe_effect_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    let get = native_fn(ctx, "get target", 0, state, |this, _a, state, ctx| {
        let (_, inner) = this_effect(this)?;
        let target = inner.borrow().target.clone();
        match &target {
            Some(node) => Ok(BoaValue::from(wrap_node(node, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set target", 1, state, |this, args, _s, _c| {
        let (_, inner) = this_effect(this)?;
        let node = match args.first() {
            Some(v) if !v.is_null() && !v.is_undefined() => Some(this_node(v)?),
            _ => None,
        };
        inner.borrow_mut().target = node;
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(proto, "target", Some(get), Some(set), ctx);

    let get = native_fn(ctx, "get pseudoElement", 0, state, |this, _a, _s, _c| {
        let (_, inner) = this_effect(this)?;
        let pseudo = inner.borrow().pseudo.clone();
        match &pseudo {
            Some(p) => Ok(js_str(p)),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set pseudoElement", 1, state, |this, args, _s, ctx| {
        let (_, inner) = this_effect(this)?;
        inner.borrow_mut().pseudo = match args.first() {
            Some(v) if !v.is_null() && !v.is_undefined() => {
                Some(arg_string(args, 0, ctx)?)
            }
            _ => None,
        };
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(proto, "pseudoElement", Some(get), Some(set), ctx);

    for name in ["composite", "iterationComposite"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _a, _s, _c| {
            let (_, inner) = this_effect(this)?;
            let inner = inner.borrow();
            Ok(js_str(if name == "composite" {
                &inner.composite
            } else {
                &inner.iteration_composite
            }))
        });
        let _ = define_accessor(proto, name, Some(get), None, ctx);
    }

    set_method(proto, ctx, state, "getKeyframes", 0, |this, _a, _s, ctx| {
        let (_, inner) = this_effect(this)?;
        let inner = inner.borrow();
        let mut frames = Vec::new();
        for frame in &inner.keyframes {
            let obj = ObjectInitializer::new(ctx).build();
            let _ = define_data(&obj, "offset", BoaValue::from(frame.offset), true, true, true, ctx);
            let _ = define_data(
                &obj,
                "computedOffset",
                BoaValue::from(frame.offset),
                true,
                true,
                true,
                ctx,
            );
            let _ = define_data(
                &obj,
                "easing",
                js_str(frame.easing.as_deref().unwrap_or("linear")),
                true,
                true,
                true,
                ctx,
            );
            let _ = define_data(
                &obj,
                "composite",
                js_str(frame.composite.as_deref().unwrap_or("auto")),
                true,
                true,
                true,
                ctx,
            );
            for (camel, _kebab, value) in &frame.props {
                let _ = define_data(&obj, camel, js_str(value), true, true, true, ctx);
            }
            frames.push(BoaValue::from(obj));
        }
        Ok(BoaValue::from(JsArray::from_iter(frames.into_iter(), ctx)))
    });
    set_method(proto, ctx, state, "setKeyframes", 1, |this, args, _s, ctx| {
        let (_, inner) = this_effect(this)?;
        let frames = parse_keyframes(args.first(), ctx)?;
        inner.borrow_mut().keyframes = frames;
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "getTiming", 0, |this, _a, _s, ctx| {
        let (_, inner) = this_effect(this)?;
        let timing = inner.borrow().timing.clone();
        Ok(timing_object(&timing, ctx))
    });
    set_method(proto, ctx, state, "updateTiming", 1, |this, args, _s, ctx| {
        let (_, inner) = this_effect(this)?;
        let parsed = parse_options(args.first(), ctx)?;
        // Merge: only fields present in the argument move.
        // parse_options defaults cannot distinguish absent,
        // so re-read presence from the raw object.
        let Some(obj) = args.first().and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        let mut has = |name: &str| {
            obj.get(js_string!(name), ctx)
                .is_ok_and(|v| !v.is_undefined())
        };
        let mut inner = inner.borrow_mut();
        if has("delay") {
            inner.timing.delay = parsed.timing.delay;
        }
        if has("endDelay") {
            inner.timing.end_delay = parsed.timing.end_delay;
        }
        if has("duration") {
            inner.timing.duration = parsed.timing.duration;
        }
        if has("iterations") {
            inner.timing.iterations = parsed.timing.iterations;
        }
        if has("iterationStart") {
            inner.timing.iteration_start = parsed.timing.iteration_start;
        }
        if has("direction") {
            inner.timing.direction = parsed.timing.direction;
        }
        if has("fill") {
            inner.timing.fill = parsed.timing.fill;
        }
        if has("easing") {
            inner.timing.easing = parsed.timing.easing;
        }
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "getComputedTiming", 0, |this, _a, _s, ctx| {
        let (_, inner) = this_effect(this)?;
        let inner = inner.borrow();
        let timing = &inner.timing;
        let (computed_progress, computed_iteration) = match inner.computed_local {
            Some(local) => {
                let (in_effect, progress, iteration) = directed_progress(timing, local);
                if in_effect {
                    (BoaValue::from(progress), BoaValue::from(iteration))
                } else {
                    (BoaValue::null(), BoaValue::null())
                }
            }
            None => (BoaValue::null(), BoaValue::null()),
        };
        let obj = ObjectInitializer::new(ctx)
            .property(js_string!("delay"), BoaValue::from(timing.delay), boa_engine::property::Attribute::all())
            .property(js_string!("endDelay"), BoaValue::from(timing.end_delay), boa_engine::property::Attribute::all())
            .property(js_string!("fill"), js_str(&timing.fill), boa_engine::property::Attribute::all())
            .property(js_string!("iterationStart"), BoaValue::from(timing.iteration_start), boa_engine::property::Attribute::all())
            .property(js_string!("iterations"), BoaValue::from(timing.iterations), boa_engine::property::Attribute::all())
            .property(js_string!("duration"), BoaValue::from(timing.duration), boa_engine::property::Attribute::all())
            .property(js_string!("direction"), js_str(&timing.direction), boa_engine::property::Attribute::all())
            .property(js_string!("easing"), js_str(&timing.easing), boa_engine::property::Attribute::all())
            .property(js_string!("endTime"), BoaValue::from(timing.end_time()), boa_engine::property::Attribute::all())
            .property(js_string!("activeDuration"), BoaValue::from(timing.active_duration()), boa_engine::property::Attribute::all())
            .property(js_string!("localTime"), inner.computed_local.map(BoaValue::from).unwrap_or_else(BoaValue::null), boa_engine::property::Attribute::all())
            .property(js_string!("progress"), computed_progress, boa_engine::property::Attribute::all())
            .property(js_string!("currentIteration"), computed_iteration, boa_engine::property::Attribute::all())
            .build();
        Ok(BoaValue::from(obj))
    });
}

fn install_animation_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    // id
    let get = native_fn(ctx, "get id", 0, state, |this, _a, _s, _c| {
        let (_, inner) = this_animation(this)?;
        let name = inner.borrow().name.clone();
        Ok(js_str(&name))
    });
    let set = native_fn(ctx, "set id", 1, state, |this, args, _s, ctx| {
        let (_, inner) = this_animation(this)?;
        inner.borrow_mut().name = arg_string(args, 0, ctx)?;
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(proto, "id", Some(get), Some(set), ctx);

    // effect
    let get = native_fn(ctx, "get effect", 0, state, |this, _a, state, ctx| {
        let (_, inner) = this_animation(this)?;
        let id = inner.borrow().id;
        if inner.borrow().effect.is_none() {
            return Ok(BoaValue::null());
        }
        match get_from_refs(state, &format!("__anim_effect_{id}"), ctx) {
            Some(v) if !v.is_undefined() => Ok(v),
            _ => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set effect", 1, state, |this, args, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        clear_animation(&inner, state);
        let id = inner.borrow().id;
        match args.first() {
            Some(v) if !v.is_null() && !v.is_undefined() => {
                let (_, effect_inner) = this_effect(v)?;
                inner.borrow_mut().effect = Some(effect_inner);
                store_in_refs(state, &format!("__anim_effect_{id}"), v.clone(), ctx);
            }
            _ => {
                inner.borrow_mut().effect = None;
                delete_from_refs(state, &format!("__anim_effect_{id}"), ctx);
            }
        }
        apply_animation(&inner, state);
        let _ = obj;
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(proto, "effect", Some(get), Some(set), ctx);

    // timeline
    let get = native_fn(ctx, "get timeline", 0, state, |this, _a, state, ctx| {
        let _ = this_animation(this)?;
        if let Some(v) = get_from_refs(state, "__timeline", ctx).filter(|v| !v.is_undefined()) {
            return Ok(v);
        }
        // Materialize document.timeline through the document.
        let global = ctx.global_object();
        if let Ok(doc) = global.get(js_string!("document"), ctx) {
            if let Some(doc_obj) = doc.as_object() {
                if let Ok(tl) = doc_obj.get(js_string!("timeline"), ctx) {
                    return Ok(tl);
                }
            }
        }
        Ok(BoaValue::null())
    });
    let _ = define_accessor(proto, "timeline", Some(get), None, ctx);

    // startTime
    let get = native_fn(ctx, "get startTime", 0, state, |this, _a, _s, _c| {
        let (_, inner) = this_animation(this)?;
        let start_time = inner.borrow().start_time;
        match start_time {
            Some(v) => Ok(BoaValue::from(v)),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set startTime", 1, state, |this, args, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        mark_script_override(&inner);
        match args.first() {
            Some(v) if !v.is_null() && !v.is_undefined() => {
                let start = v.to_number(ctx)?;
                {
                    let mut anim = inner.borrow_mut();
                    anim.start_time = Some(start);
                    anim.hold_time = None;
                    anim.finished = false;
                }
                register_animation(&obj, ctx, state);
                apply_animation(&inner, state);
                schedule_frame(ctx, state);
            }
            _ => {
                let mut anim = inner.borrow_mut();
                if anim.hold_time.is_none() {
                    anim.hold_time = current_time(&anim, state);
                }
                anim.start_time = None;
            }
        }
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(proto, "startTime", Some(get), Some(set), ctx);

    // currentTime
    let get = native_fn(ctx, "get currentTime", 0, state, |this, _a, state, _c| {
        let (_, inner) = this_animation(this)?;
        let ct = current_time(&inner.borrow(), state);
        match ct {
            Some(v) => Ok(BoaValue::from(v)),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set currentTime", 1, state, |this, args, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        mark_script_override(&inner);
        match args.first() {
            Some(v) if !v.is_null() && !v.is_undefined() => {
                let seek = v.to_number(ctx)?;
                {
                    let mut anim = inner.borrow_mut();
                    if anim.finished {
                        anim.finished = false;
                        drop(anim);
                        reset_promises(&inner, ctx, state);
                        anim = inner.borrow_mut();
                    }
                    if anim.start_time.is_some() && anim.playback_rate != 0.0 {
                        anim.start_time =
                            Some(now_ms(state) - seek / anim.playback_rate);
                        anim.hold_time = None;
                    } else {
                        anim.hold_time = Some(seek);
                        anim.start_time = None;
                    }
                }
                register_animation(&obj, ctx, state);
                apply_animation(&inner, state);
                schedule_frame(ctx, state);
            }
            _ => {
                clear_animation(&inner, state);
                let mut anim = inner.borrow_mut();
                anim.start_time = None;
                anim.hold_time = None;
                anim.finished = false;
            }
        }
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(proto, "currentTime", Some(get), Some(set), ctx);

    // playbackRate
    let get = native_fn(ctx, "get playbackRate", 0, state, |this, _a, _s, _c| {
        let (_, inner) = this_animation(this)?;
        let rate = inner.borrow().playback_rate;
        Ok(BoaValue::from(rate))
    });
    let set = native_fn(ctx, "set playbackRate", 1, state, |this, args, state, ctx| {
        let (_, inner) = this_animation(this)?;
        let rate = args
            .first()
            .map(|v| v.to_number(ctx))
            .transpose()?
            .unwrap_or(1.0);
        set_playback_rate(&inner, rate, state);
        Ok(BoaValue::undefined())
    });
    let _ = define_accessor(proto, "playbackRate", Some(get), Some(set), ctx);

    // playState / pending / replaceState
    let get = native_fn(ctx, "get playState", 0, state, |this, _a, state, _c| {
        let (_, inner) = this_animation(this)?;
        let ps = play_state(&inner.borrow(), state);
        Ok(js_str(ps))
    });
    let _ = define_accessor(proto, "playState", Some(get), None, ctx);
    let get = native_fn(ctx, "get pending", 0, state, |this, _a, _s, _c| {
        let _ = this_animation(this)?;
        Ok(js_bool(false))
    });
    let _ = define_accessor(proto, "pending", Some(get), None, ctx);
    let get = native_fn(ctx, "get replaceState", 0, state, |this, _a, _s, _c| {
        let (_, inner) = this_animation(this)?;
        let rs = inner.borrow().replace_state.clone();
        Ok(js_str(&rs))
    });
    let _ = define_accessor(proto, "replaceState", Some(get), None, ctx);

    // finished / ready
    let get = native_fn(ctx, "get finished", 0, state, |this, _a, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        let promise = ensure_finished_promise(&inner, ctx, state);
        if play_state(&inner.borrow(), state) == "finished"
            && inner.borrow().finished_deferred.is_some()
        {
            finish_animation(&inner, &obj, ctx, state);
        }
        Ok(promise)
    });
    let _ = define_accessor(proto, "finished", Some(get), None, ctx);
    let get = native_fn(ctx, "get ready", 0, state, |this, _a, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        let promise = ensure_ready_promise(&inner, ctx, state);
        if play_state(&inner.borrow(), state) != "running" {
            resolve_ready(&inner, &obj, ctx, state);
        }
        Ok(promise)
    });
    let _ = define_accessor(proto, "ready", Some(get), None, ctx);

    // onfinish / oncancel / onremove
    for name in ["onfinish", "oncancel", "onremove"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _a, state, ctx| {
            let (_, inner) = this_animation(this)?;
            let anim = inner.borrow();
            let handler = match name {
                "onfinish" => anim.onfinish,
                "oncancel" => anim.oncancel,
                _ => anim.onremove,
            };
            match handler {
                Some(ref_id) => Ok(
                    get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                        .unwrap_or_else(BoaValue::null),
                ),
                None => Ok(BoaValue::null()),
            }
        });
        let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, _c| {
            let (_, inner) = this_animation(this)?;
            let mut anim = inner.borrow_mut();
            let slot = match name {
                "onfinish" => &mut anim.onfinish,
                "oncancel" => &mut anim.oncancel,
                _ => &mut anim.onremove,
            };
            if let Some(old) = slot.take() {
                delete_from_refs(state, &format!("__cb_{old}"), _c);
            }
            if let Some(cb) = args.first().and_then(|v| v.as_object()) {
                if JsFunction::from_object(cb.clone()).is_some() {
                    let ref_id = next_ref_id(state);
                    store_in_refs(
                        state,
                        &format!("__cb_{ref_id}"),
                        BoaValue::from(cb),
                        _c,
                    );
                    *slot = Some(ref_id);
                }
            }
            Ok(BoaValue::undefined())
        });
        let _ = define_accessor(proto, name, Some(get), Some(set), ctx);
    }

    // EventTarget surface (own listeners; the generic
    // EventTarget proto brand-checks EventTargetData).
    set_method(proto, ctx, state, "addEventListener", 2, |this, args, state, ctx| {
        let (_, inner) = this_animation(this)?;
        let event_type = arg_string(args, 0, ctx)?;
        let Some(cb) = args.get(1).and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        let once = args
            .get(2)
            .and_then(|v| v.as_object())
            .and_then(|o| o.get(js_string!("once"), ctx).ok())
            .is_some_and(|v| v.to_boolean());
        let ref_id = next_ref_id(state);
        store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(cb), ctx);
        inner
            .borrow_mut()
            .listeners
            .push((event_type, ref_id, once));
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "removeEventListener", 2, |this, args, state, ctx| {
        let (_, inner) = this_animation(this)?;
        let event_type = arg_string(args, 0, ctx)?;
        let Some(cb) = args.get(1).and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        let mut removed = Vec::new();
        inner.borrow_mut().listeners.retain(|(t, ref_id, _)| {
            if t != &event_type {
                return true;
            }
            let same = get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                .and_then(|v| v.as_object())
                .is_some_and(|stored| JsObject::equals(&stored, &cb));
            if same {
                removed.push(*ref_id);
            }
            !same
        });
        for ref_id in removed {
            delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
        }
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "dispatchEvent", 1, |this, args, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        let Some(event) = args.first().cloned() else {
            return Err(type_error("dispatchEvent requires an Event argument"));
        };
        let event_type = event
            .as_object()
            .and_then(|o| o.get(js_string!("type"), ctx).ok())
            .and_then(|v| value_to_css_string(&v, ctx))
            .unwrap_or_default();
        let listeners: Vec<u64> = inner
            .borrow()
            .listeners
            .iter()
            .filter(|(t, _, _)| t == &event_type)
            .map(|(_, id, _)| *id)
            .collect();
        for ref_id in listeners {
            if let Some(cb) = get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                .and_then(|v| v.as_object())
                .and_then(JsFunction::from_object)
            {
                let _ = cb.call(&BoaValue::from(obj.clone()), &[event.clone()], ctx);
            }
        }
        Ok(js_bool(true))
    });

    // Playback methods.
    set_method(proto, ctx, state, "play", 0, |this, _a, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        mark_script_override(&inner);
        play_animation(&inner, &obj, ctx, state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "pause", 0, |this, _a, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        mark_script_override(&inner);
        pause_animation(&inner, &obj, ctx, state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "cancel", 0, |this, _a, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        mark_script_override(&inner);
        cancel_animation(&inner, &obj, ctx, state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "finish", 0, |this, _a, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        mark_script_override(&inner);
        {
            let anim = inner.borrow();
            if anim.start_time.is_none() && anim.hold_time.is_none() {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidStateError",
                    "Cannot finish an idle animation.",
                ));
            }
            let end = effect_end(&anim);
            if anim.playback_rate > 0.0 && !end.is_finite() {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidStateError",
                    "Cannot finish an animation with infinite duration.",
                ));
            }
            if anim.playback_rate == 0.0 {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidStateError",
                    "Cannot finish an animation with playbackRate 0.",
                ));
            }
        }
        finish_animation(&inner, &obj, ctx, state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "reverse", 0, |this, _a, state, ctx| {
        let (obj, inner) = this_animation(this)?;
        mark_script_override(&inner);
        {
            let mut anim = inner.borrow_mut();
            anim.playback_rate = if anim.playback_rate == 0.0 {
                -1.0
            } else {
                -anim.playback_rate
            };
            if anim.finished {
                anim.finished = false;
                // Re-anchor at the endpoint we finished at.
                let end = effect_end(&anim);
                anim.hold_time = Some(if anim.playback_rate < 0.0 {
                    if end.is_finite() { end } else { 0.0 }
                } else {
                    0.0
                });
                anim.start_time = None;
            }
        }
        play_animation(&inner, &obj, ctx, state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "updatePlaybackRate", 1, |this, args, state, ctx| {
        let (_, inner) = this_animation(this)?;
        let rate = args
            .first()
            .map(|v| v.to_number(ctx))
            .transpose()?
            .unwrap_or(1.0);
        set_playback_rate(&inner, rate, state);
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "commitStyles", 0, |this, _a, state, ctx| {
        let (_, inner) = this_animation(this)?;
        let decls = sample_animation(&mut inner.borrow_mut(), state);
        let target = inner
            .borrow()
            .effect
            .as_ref()
            .and_then(|e| e.borrow().target.clone());
        if let Some(node) = target {
            for (kebab, value) in decls {
                crate::style_bindings::set_inline_property(state, &node, ctx, &kebab, &value);
            }
        }
        Ok(BoaValue::undefined())
    });
    set_method(proto, ctx, state, "persist", 0, |this, _a, _s, _c| {
        let (_, inner) = this_animation(this)?;
        inner.borrow_mut().replace_state = "persisted".to_string();
        Ok(BoaValue::undefined())
    });
}

fn set_playback_rate(
    inner: &Rc<RefCell<AnimInner>>,
    rate: f64,
    state: &Rc<RefCell<HostState>>,
) {
    let mut anim = inner.borrow_mut();
    let ct = current_time(&anim, state);
    anim.playback_rate = rate;
    if anim.start_time.is_some() {
        if rate == 0.0 {
            anim.hold_time = ct;
            anim.start_time = None;
        } else if let Some(ct) = ct {
            anim.start_time = Some(now_ms(state) - ct / rate);
        }
    }
}

// ---------------------------------------------------------------------------
// M265: CSS Animations + Transitions synchronizer
// ---------------------------------------------------------------------------

/// Per-realm sync state: the DOM-change generation last
/// diffed, and each element's last underlying (overlay-free)
/// values for transition before/after-change comparison.
struct CssSyncState {
    last_generation: Option<u64>,
    syncing: bool,
    last_values: std::collections::HashMap<usize, std::collections::HashMap<String, String>>,
}

thread_local! {
    static CSS_SYNC: RefCell<std::collections::HashMap<usize, CssSyncState>> =
        RefCell::new(std::collections::HashMap::new());
}

fn split_commas(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in raw.chars() {
        match c {
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => {
                out.push(cur.trim().to_string());
                cur = String::new();
            }
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// Coordinated list access: shorter lists repeat.
fn list_at(list: &[String], index: usize, fallback: &str) -> String {
    if list.is_empty() {
        return fallback.to_string();
    }
    list[index % list.len()].clone()
}

fn parse_time_ms(raw: &str) -> f64 {
    let lower = raw.trim().to_ascii_lowercase();
    if let Some(ms) = lower.strip_suffix("ms") {
        ms.trim().parse().unwrap_or(0.0)
    } else if let Some(s) = lower.strip_suffix('s') {
        s.trim().parse::<f64>().unwrap_or(0.0) * 1000.0
    } else {
        lower.parse().unwrap_or(0.0)
    }
}

#[derive(Debug, Clone)]
struct CssAnimSpec {
    name: String,
    duration: f64,
    delay: f64,
    timing: String,
    iterations: f64,
    direction: String,
    fill: String,
    play_state: String,
}

#[derive(Debug, Clone)]
struct CssTransSpec {
    property: String,
    duration: f64,
    delay: f64,
    timing: String,
}

fn computed_string(
    style: Option<&veyra_style::ComputedStyle>,
    prop: &str,
) -> String {
    crate::inner_text::computed_prop_string(style, prop)
}

/// Collect `@keyframes` from every sheet that feeds the
/// cascade (style/link live sheet state + adopted sheets),
/// later rules winning by name. Nested grouping rules are
/// walked; media/supports conditions are not re-evaluated
/// here (the animation-name computed value already reflects
/// them — a keyframes rule inside a non-matching @media
/// being visible is a recorded tier-1 remainder).
fn collect_keyframes(
    root: &NodeRef,
) -> std::collections::HashMap<String, Vec<Keyframe>> {
    fn walk(
        rules: &[veyra_css::CssRule],
        out: &mut std::collections::HashMap<String, Vec<Keyframe>>,
    ) {
        for rule in rules {
            match rule {
                veyra_css::CssRule::Keyframes { name, frames } => {
                    out.insert(name.clone(), convert_keyframes(frames));
                }
                veyra_css::CssRule::Media { rules, .. }
                | veyra_css::CssRule::Supports { rules, .. }
                | veyra_css::CssRule::Layer { rules, .. }
                | veyra_css::CssRule::Container { rules, .. } => walk(rules, out),
                _ => {}
            }
        }
    }
    let mut out = std::collections::HashMap::new();
    for node in veyra_dom::descendants_inclusive(root) {
        let tag = node
            .borrow()
            .tag_name()
            .map(|t| t.to_ascii_lowercase())
            .unwrap_or_default();
        let sheet = match tag.as_str() {
            "style" => Some(veyra_style::style_element_sheet(&node)),
            "link" => veyra_style::sheet_state_of(&node),
            _ => None,
        };
        if let Some(sheet) = sheet {
            if let Some(materialized) = veyra_style::materialize_for_cascade(&sheet) {
                walk(&materialized.rules, &mut out);
            }
        }
    }
    for sheet in veyra_style::adopted_sheets_of(root) {
        if let Some(materialized) = veyra_style::materialize_for_cascade(&sheet) {
            walk(&materialized.rules, &mut out);
        }
    }
    out
}

/// Convert parsed keyframe blocks to WAAPI keyframes:
/// duplicate offsets merge (later block wins per property),
/// `animation-timing-function` becomes the segment easing,
/// shorthand declarations expand to longhands.
fn convert_keyframes(frames: &[veyra_css::KeyframeRule]) -> Vec<Keyframe> {
    let mut by_offset: Vec<Keyframe> = Vec::new();
    for frame in frames {
        for &offset in &frame.offsets {
            let mut easing = None;
            let mut props: Vec<(String, String, String)> = Vec::new();
            for decl in &frame.declarations.declarations {
                if decl.property.eq_ignore_ascii_case("animation-timing-function") {
                    easing = Some(decl.raw_value.trim().to_ascii_lowercase());
                    continue;
                }
                for expanded in veyra_style::expand_shorthand(decl) {
                    let prop = veyra_style::PropertyId::from_name(&expanded.property);
                    if matches!(prop, veyra_style::PropertyId::Unknown(_)) {
                        continue;
                    }
                    if !veyra_style::validate_value(&prop, &expanded.value) {
                        continue;
                    }
                    let kebab = prop.name().to_string();
                    props.retain(|(_, k, _)| *k != kebab);
                    props.push((kebab.clone(), kebab, expanded.value.to_css()));
                }
            }
            match by_offset.iter_mut().find(|f| f.offset == offset) {
                Some(existing) => {
                    for (camel, kebab, value) in props {
                        existing.props.retain(|(_, k, _)| *k != kebab);
                        existing.props.push((camel, kebab, value));
                    }
                    if easing.is_some() {
                        existing.easing = easing;
                    }
                }
                None => by_offset.push(Keyframe {
                    offset,
                    easing,
                    composite: None,
                    props,
                }),
            }
        }
    }
    by_offset.sort_by(|a, b| a.offset.partial_cmp(&b.offset).unwrap());
    by_offset
}

fn keyframes_fingerprint(frames: &[Keyframe]) -> String {
    let mut out = String::new();
    for f in frames {
        out.push_str(&format!("{}|{:?}|", f.offset, f.easing));
        for (_, k, v) in &f.props {
            out.push_str(&format!("{k}:{v};"));
        }
    }
    out
}

/// The element's CSS animation list from computed style.
fn animation_specs(style: Option<&veyra_style::ComputedStyle>) -> Vec<CssAnimSpec> {
    let names = split_commas(&computed_string(style, "animation-name"));
    if names.iter().all(|n| n.is_empty() || n == "none") {
        return Vec::new();
    }
    let durations = split_commas(&computed_string(style, "animation-duration"));
    let timings = split_commas(&computed_string(style, "animation-timing-function"));
    let delays = split_commas(&computed_string(style, "animation-delay"));
    let iterations = split_commas(&computed_string(style, "animation-iteration-count"));
    let directions = split_commas(&computed_string(style, "animation-direction"));
    let fills = split_commas(&computed_string(style, "animation-fill-mode"));
    let states = split_commas(&computed_string(style, "animation-play-state"));
    names
        .iter()
        .enumerate()
        .map(|(i, name)| CssAnimSpec {
            name: name.trim_matches(|c| c == '"' || c == '\'').to_string(),
            duration: parse_time_ms(&list_at(&durations, i, "0s")).max(0.0),
            delay: parse_time_ms(&list_at(&delays, i, "0s")),
            timing: list_at(&timings, i, "ease").to_ascii_lowercase(),
            iterations: {
                let raw = list_at(&iterations, i, "1").to_ascii_lowercase();
                if raw == "infinite" {
                    f64::INFINITY
                } else {
                    raw.parse::<f64>().unwrap_or(1.0).max(0.0)
                }
            },
            direction: list_at(&directions, i, "normal").to_ascii_lowercase(),
            fill: list_at(&fills, i, "none").to_ascii_lowercase(),
            play_state: list_at(&states, i, "running").to_ascii_lowercase(),
        })
        .collect()
}

fn transition_specs(style: Option<&veyra_style::ComputedStyle>) -> Vec<CssTransSpec> {
    let props = split_commas(&computed_string(style, "transition-property"));
    let durations = split_commas(&computed_string(style, "transition-duration"));
    let timings = split_commas(&computed_string(style, "transition-timing-function"));
    let delays = split_commas(&computed_string(style, "transition-delay"));
    props
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.is_empty() && p.to_ascii_lowercase() != "none")
        .map(|(i, property)| CssTransSpec {
            property: property.to_ascii_lowercase(),
            duration: parse_time_ms(&list_at(&durations, i, "0s")).max(0.0),
            delay: parse_time_ms(&list_at(&delays, i, "0s")),
            timing: list_at(&timings, i, "ease").to_ascii_lowercase(),
        })
        .collect()
}

/// Properties a transition can run on in tier 1: every
/// modeled property except the animation/transition
/// longhands themselves and `display` (discrete,
/// allow-discrete is parked).
fn transitionable_props() -> Vec<String> {
    veyra_style::PropertyId::all_known()
        .iter()
        .map(|p| p.name().to_string())
        .filter(|n| {
            !n.starts_with("animation-")
                && !n.starts_with("transition-")
                && !n.starts_with("container-")
                && n != "display"
        })
        .collect()
}

fn registry_css(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
) -> Vec<(JsObject, Rc<RefCell<AnimInner>>)> {
    registry_objects(ctx, state)
        .into_iter()
        .filter_map(|obj| {
            let inner = obj.downcast_ref::<AnimData>().map(|d| d.inner.clone())?;
            let target = inner
                .borrow()
                .effect
                .as_ref()
                .and_then(|e| e.borrow().target.clone());
            match target {
                Some(t) if Rc::ptr_eq(&t, node) => Some((obj, inner)),
                _ => None,
            }
        })
        .collect()
}

/// Synchronize CSS animations/transitions with the current
/// computed styles. Cheap no-op when the DOM-change
/// generation has not moved since the last sync.
pub(crate) fn sync_css_animations(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    if !state.borrow().is_document_realm {
        return;
    }
    let generation = state
        .borrow()
        .shared
        .borrow()
        .dom_change_generation
        .get();
    let realm_key = Rc::as_ptr(state) as usize;
    let should_run = CSS_SYNC.with(|map| {
        let mut map = map.borrow_mut();
        let entry = map.entry(realm_key).or_insert_with(|| CssSyncState {
            last_generation: None,
            syncing: false,
            last_values: std::collections::HashMap::new(),
        });
        if entry.syncing || entry.last_generation == Some(generation) {
            false
        } else {
            entry.syncing = true;
            true
        }
    });
    if !should_run {
        return;
    }
    sync_css_inner(ctx, state, realm_key);
    // Only record the generation when nothing mutated
    // during the sync (event handlers may have).
    let now_generation = state
        .borrow()
        .shared
        .borrow()
        .dom_change_generation
        .get();
    CSS_SYNC.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(&realm_key) {
            entry.syncing = false;
            if now_generation == generation {
                entry.last_generation = Some(generation);
            }
        }
    });
}

fn sync_css_inner(ctx: &mut Context, state: &Rc<RefCell<HostState>>, realm_key: usize) {
    let root = state.borrow().shared.borrow().document_root.clone();
    let hook = state.borrow().shared.borrow().style_hook.clone();
    let Some(hook) = hook else { return };
    let keyframes = collect_keyframes(&root);
    let transitionable = transitionable_props();
    // Walk with ancestor display:none tracking.
    let mut stack: Vec<(NodeRef, bool)> = vec![(root.clone(), false)];
    let mut elements: Vec<(NodeRef, bool)> = Vec::new();
    while let Some((node, ancestor_hidden)) = stack.pop() {
        let children: Vec<NodeRef> = node.borrow().children.clone();
        let mut hidden = ancestor_hidden;
        if node.borrow().is_element() {
            if let Some(style) = hook(&node) {
                if computed_string(Some(&style), "display") == "none" {
                    hidden = true;
                }
            }
            elements.push((node.clone(), hidden));
        }
        for child in children.into_iter().rev() {
            stack.push((child, hidden));
        }
    }
    for (node, hidden) in &elements {
        sync_element_animations(ctx, state, node, *hidden, &hook, &keyframes);
        sync_element_transitions(ctx, state, realm_key, node, *hidden, &hook, &transitionable);
    }
    // Prune last-values for detached elements.
    let live: std::collections::HashSet<usize> = elements
        .iter()
        .map(|(n, _)| Rc::as_ptr(n) as usize)
        .collect();
    CSS_SYNC.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(&realm_key) {
            entry.last_values.retain(|ptr, _| live.contains(ptr));
        }
    });
    // Keep the frame loop alive while anything runs.
    let any_running = registry_objects(ctx, state).iter().any(|obj| {
        obj.downcast_ref::<AnimData>()
            .is_some_and(|d| play_state(&d.inner.borrow(), state) == "running")
    });
    if any_running {
        schedule_frame(ctx, state);
    }
}

fn spec_key(spec: &CssAnimSpec, frames: &[Keyframe]) -> String {
    // play-state excluded: it is applied separately and must
    // not cancel a script-overridden animation.
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        spec.name,
        spec.duration,
        spec.delay,
        spec.timing,
        spec.iterations,
        spec.direction,
        spec.fill,
        keyframes_fingerprint(frames)
    )
}

fn frames_with_timing(frames: &[Keyframe], timing: &str) -> Vec<Keyframe> {
    frames
        .iter()
        .map(|f| {
            let mut f = f.clone();
            if f.easing.is_none() {
                f.easing = Some(timing.to_string());
            }
            f
        })
        .collect()
}

fn sync_element_animations(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    hidden: bool,
    hook: &crate::runtime::StyleHook,
    keyframes: &std::collections::HashMap<String, Vec<Keyframe>>,
) {
    let style = hook(node);
    let specs = if hidden {
        Vec::new()
    } else {
        animation_specs(style.as_deref())
    };
    let existing: Vec<(JsObject, Rc<RefCell<AnimInner>>)> = registry_css(ctx, state, node)
        .into_iter()
        .filter(|(_, inner)| {
            matches!(inner.borrow().kind, AnimKind::CssAnimation { .. })
        })
        .collect();
    let mut matched: Vec<u64> = Vec::new();
    for (index, spec) in specs.iter().enumerate() {
        if spec.name == "none" || spec.name.is_empty() {
            continue;
        }
        let frames = keyframes.get(&spec.name).cloned().unwrap_or_default();
        let key = spec_key(spec, &frames);
        let found = existing.iter().find(|(_, inner)| {
            matches!(
                &inner.borrow().kind,
                AnimKind::CssAnimation { index: i, name, .. }
                    if *i == index && *name == spec.name
            )
        });
        match found {
            Some((obj, inner)) => {
                matched.push(inner.borrow().id);
                let (old_key, script_override) = match &inner.borrow().kind {
                    AnimKind::CssAnimation { spec_key, .. } => {
                        (spec_key.clone(), inner.borrow().script_override)
                    }
                    _ => unreachable!(),
                };
                if old_key != key && script_override {
                    // The stylesheet changed under a
                    // script-controlled animation: cancel and
                    // recreate from the new spec.
                    matched.retain(|id| *id != inner.borrow().id);
                    cancel_animation(inner, obj, ctx, state);
                    create_css_animation(ctx, state, node, index, spec, &frames, key);
                } else if old_key != key {
                    // Timing/keyframes changed: update in
                    // place, no restart.
                    if let Some(effect) = &inner.borrow().effect {
                        let mut effect = effect.borrow_mut();
                        effect.keyframes = frames_with_timing(&frames, &spec.timing);
                        effect.timing = Timing {
                            delay: spec.delay,
                            duration: spec.duration,
                            iterations: spec.iterations,
                            direction: spec.direction.clone(),
                            fill: spec.fill.clone(),
                            easing: "linear".to_string(),
                            ..Timing::default()
                        };
                    }
                    if let AnimKind::CssAnimation { spec_key, .. } =
                        &mut inner.borrow_mut().kind
                    {
                        *spec_key = key;
                    }
                    inner.borrow_mut().base_cache.clear();
                    apply_play_state(ctx, state, obj, inner, spec);
                    apply_animation(inner, state);
                } else if !script_override {
                    apply_play_state(ctx, state, obj, inner, spec);
                }
            }
            None => {
                create_css_animation(ctx, state, node, index, spec, &frames, key);
            }
        }
    }
    // Animations whose spec vanished are cancelled.
    for (obj, inner) in &existing {
        if !matched.contains(&inner.borrow().id) {
            // It may have been recreated above after a
            // script-override spec change; cancel_animation
            // on an idle animation is a no-op.
            if registry_objects(ctx, state)
                .iter()
                .any(|o| JsObject::equals(o, obj))
            {
                cancel_animation(inner, obj, ctx, state);
            }
        }
    }
}

fn apply_play_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    obj: &JsObject,
    inner: &Rc<RefCell<AnimInner>>,
    spec: &CssAnimSpec,
) {
    let ps = play_state(&inner.borrow(), state);
    if spec.play_state == "paused" && ps == "running" {
        pause_animation(inner, obj, ctx, state);
    } else if spec.play_state != "paused" && ps == "paused" {
        play_animation(inner, obj, ctx, state);
    }
}

fn create_css_animation(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    index: usize,
    spec: &CssAnimSpec,
    frames: &[Keyframe],
    key: String,
) {
    let effect_inner = Rc::new(RefCell::new(EffectInner {
        target: Some(node.clone()),
        pseudo: None,
        composite: "replace".to_string(),
        iteration_composite: "replace".to_string(),
        keyframes: frames_with_timing(frames, &spec.timing),
        timing: Timing {
            delay: spec.delay,
            duration: spec.duration,
            iterations: spec.iterations,
            direction: spec.direction.clone(),
            fill: spec.fill.clone(),
            easing: "linear".to_string(),
            ..Timing::default()
        },
        computed_local: None,
    }));
    let effect_obj = make_effect_object(effect_inner.clone(), ctx, state);
    let inner = new_anim_inner(state, Some(effect_inner), String::new());
    {
        let mut anim = inner.borrow_mut();
        anim.kind = AnimKind::CssAnimation {
            index,
            name: spec.name.clone(),
            spec_key: key,
        };
        if spec.play_state == "paused" {
            anim.hold_time = Some(0.0);
        } else {
            anim.start_time = Some(now_ms(state));
        }
    }
    let id = inner.borrow().id;
    let obj = make_animation_object(inner.clone(), ctx, state);
    store_in_refs(state, &format!("__anim_effect_{id}"), effect_obj, ctx);
    register_animation(&obj, ctx, state);
    apply_animation(&inner, state);
    css_frame_events(&inner, ctx, state);
    schedule_frame(ctx, state);
}

fn sync_element_transitions(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    realm_key: usize,
    node: &NodeRef,
    hidden: bool,
    hook: &crate::runtime::StyleHook,
    transitionable: &[String],
) {
    let node_ptr = Rc::as_ptr(node) as usize;
    let has_last = CSS_SYNC.with(|map| {
        map.borrow()
            .get(&realm_key)
            .is_some_and(|e| e.last_values.contains_key(&node_ptr))
    });
    let style = hook(node);
    let specs = transition_specs(style.as_deref());
    if specs.is_empty() && !has_last {
        return;
    }
    // M265 perf: the default spec (`all 0s`) is not runnable;
    // without a stored baseline there is nothing to diff.
    // Storing ~80 watched values per element per mutation
    // made every getComputedStyle after a class toggle pay
    // a full-document value snapshot (M260 gate). A spec
    // that becomes runnable in the same mutation as the
    // value change therefore baselines instead of running
    // (recorded remainder).
    if !has_last
        && specs
            .iter()
            .all(|s| s.duration <= 0.0 && s.delay <= 0.0)
    {
        return;
    }
    // Read the underlying style: clear this node's overlay
    // first so before/after-change values exclude animation
    // and transition values, then re-apply afterwards.
    let overlay_anims = registry_css(ctx, state, node);
    let had_overlay = veyra_style::animation::has_overlay(node);
    if had_overlay {
        for (_, inner) in &overlay_anims {
            let id = inner.borrow().id;
            veyra_style::animation::set_animated(node, id, Vec::new());
        }
        mark_overlay_changed(state);
    }
    let underlying = hook(node);
    let specs = transition_specs(underlying.as_deref());
    let display = computed_string(underlying.as_deref(), "display");
    // Spec lookup: exact property wins over `all`.
    let spec_for = |prop: &str| -> Option<&CssTransSpec> {
        specs
            .iter()
            .rev()
            .find(|s| s.property == prop)
            .or_else(|| specs.iter().rev().find(|s| s.property == "all"))
    };
    let watched: Vec<String> = if specs.iter().any(|s| s.property == "all") {
        transitionable.to_vec()
    } else {
        let mut props: Vec<String> = specs.iter().map(|s| s.property.clone()).collect();
        props.sort();
        props.dedup();
        props
    };
    let after: std::collections::HashMap<String, String> = watched
        .iter()
        .map(|p| (p.clone(), computed_string(underlying.as_deref(), p)))
        .collect();
    let before = CSS_SYNC.with(|map| {
        map.borrow()
            .get(&realm_key)
            .and_then(|e| e.last_values.get(&node_ptr).cloned())
    });
    // Restore overlay before creating/cancelling transitions
    // (their own apply calls follow).
    if had_overlay {
        for (_, inner) in &overlay_anims {
            apply_animation(inner, state);
        }
    }
    if let Some(before) = &before {
        let suppress = hidden || display == "none";
        for prop in &watched {
            let (Some(old), Some(new)) = (before.get(prop), after.get(prop)) else {
                continue;
            };
            if old == new {
                continue;
            }
            let existing = registry_css(ctx, state, node)
                .into_iter()
                .find(|(_, inner)| {
                    matches!(
                        &inner.borrow().kind,
                        AnimKind::CssTransition { property, .. } if property == prop
                    )
                });
            if let Some((_, inner)) = &existing {
                if let AnimKind::CssTransition { to, .. } = &inner.borrow().kind {
                    if to == new {
                        continue; // already heading there
                    }
                }
            }
            let spec = spec_for(prop);
            let runnable = !suppress
                && spec.is_some_and(|s| s.duration > 0.0 || s.delay > 0.0);
            if !runnable {
                if let Some((obj, inner)) = &existing {
                    cancel_animation(inner, obj, ctx, state);
                }
                continue;
            }
            let spec = spec.unwrap().clone();
            // Start value: the currently displayed value when
            // interrupting, else the before-change value.
            let mut from = old.clone();
            let mut duration = spec.duration;
            let mut delay = spec.delay;
            let mut reversing_from = from.clone();
            if let Some((obj, inner)) = &existing {
                let sampled = sample_animation(&mut inner.borrow_mut(), state);
                if let Some((_, value)) = sampled.iter().find(|(p, _)| p == prop) {
                    from = value.clone();
                }
                if let AnimKind::CssTransition {
                    from: old_from,
                    to: old_to,
                    reversing_from: old_rev,
                    ..
                } = &inner.borrow().kind
                {
                    if new == old_rev {
                        // Reversal: shorten by the fraction of
                        // the value distance already covered
                        // (numeric model; elapsed fraction as
                        // the fallback).
                        let factor = numeric_fraction(old_from, old_to, &from)
                            .unwrap_or_else(|| {
                                let local = current_time(&inner.borrow(), state)
                                    .unwrap_or(0.0);
                                let dur = inner
                                    .borrow()
                                    .effect
                                    .as_ref()
                                    .map(|e| e.borrow().timing.duration)
                                    .unwrap_or(1.0);
                                if dur > 0.0 {
                                    (local / dur).clamp(0.0, 1.0)
                                } else {
                                    1.0
                                }
                            });
                        duration *= factor;
                        if delay < 0.0 {
                            delay *= factor;
                        }
                        reversing_from = old_to.clone();
                    }
                }
                cancel_animation(inner, obj, ctx, state);
            }
            create_css_transition(
                ctx,
                state,
                node,
                prop,
                &from,
                new,
                &reversing_from,
                duration,
                delay,
                &spec.timing,
            );
        }
    }
    CSS_SYNC.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(&realm_key) {
            entry.last_values.insert(node_ptr, after);
        }
    });
}

/// |current-from| / |to-from| for same-unit numeric values.
fn numeric_fraction(from: &str, to: &str, current: &str) -> Option<f64> {
    let (f, fu) = parse_number_unit(from)?;
    let (t, tu) = parse_number_unit(to)?;
    let (c, cu) = parse_number_unit(current)?;
    if fu != tu || fu != cu || (t - f).abs() < f64::EPSILON {
        return None;
    }
    Some(((c - f) / (t - f)).abs().clamp(0.0, 1.0))
}

#[allow(clippy::too_many_arguments)]
fn create_css_transition(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    property: &str,
    from: &str,
    to: &str,
    reversing_from: &str,
    duration: f64,
    delay: f64,
    timing: &str,
) {
    let effect_inner = Rc::new(RefCell::new(EffectInner {
        target: Some(node.clone()),
        pseudo: None,
        composite: "replace".to_string(),
        iteration_composite: "replace".to_string(),
        keyframes: vec![
            Keyframe {
                offset: 0.0,
                easing: None,
                composite: None,
                props: vec![(property.to_string(), property.to_string(), from.to_string())],
            },
            Keyframe {
                offset: 1.0,
                easing: None,
                composite: None,
                props: vec![(property.to_string(), property.to_string(), to.to_string())],
            },
        ],
        timing: Timing {
            delay,
            duration,
            iterations: 1.0,
            direction: "normal".to_string(),
            fill: "backwards".to_string(),
            easing: timing.to_string(),
            ..Timing::default()
        },
        computed_local: None,
    }));
    let effect_obj = make_effect_object(effect_inner.clone(), ctx, state);
    let inner = new_anim_inner(state, Some(effect_inner), String::new());
    {
        let mut anim = inner.borrow_mut();
        anim.kind = AnimKind::CssTransition {
            property: property.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            reversing_from: reversing_from.to_string(),
        };
        anim.start_time = Some(now_ms(state));
    }
    let id = inner.borrow().id;
    let obj = make_animation_object(inner.clone(), ctx, state);
    store_in_refs(state, &format!("__anim_effect_{id}"), effect_obj, ctx);
    register_animation(&obj, ctx, state);
    apply_animation(&inner, state);
    dispatch_css_event(
        ctx,
        state,
        node,
        "transitionrun",
        property,
        (-delay).max(0.0) / 1000.0,
    );
    css_frame_events(&inner, ctx, state);
    schedule_frame(ctx, state);
}

// ---------------------------------------------------------------------------
// Globals + element/document surface
// ---------------------------------------------------------------------------

fn install_ctor(
    global: &JsObject,
    ctx: &mut Context,
    _state: &Rc<RefCell<HostState>>,
    name: &str,
    proto_key: &str,
    length: usize,
    native: boa_engine::NativeFunction,
) -> Result<(), JsError> {
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(length)
        .constructor(true)
        .build();
    if let Some(proto) = proto_from_refs(_state, proto_key, ctx) {
        if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
            let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
            let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        }
    }
    global
        .set(js_string!(name), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

pub(crate) fn install_waapi_globals(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    ensure_protos(ctx, state);

    // Animation(effect?, timeline?) — constructible, idle.
    install_ctor(
        global,
        ctx,
        state,
        "Animation",
        "__animation_proto",
        0,
        make_native(state, |this, args, state, ctx| {
            if !this_is_constructed(this) {
                return Err(type_error(
                    "Failed to construct 'Animation': Please use the 'new' operator.",
                ));
            }
            let mut effect_inner = None;
            let mut effect_obj = None;
            if let Some(v) = args.first() {
                if !v.is_null() && !v.is_undefined() {
                    let (_, inner) = this_effect(v)?;
                    effect_inner = Some(inner);
                    effect_obj = Some(v.clone());
                }
            }
            let inner = new_anim_inner(state, effect_inner, String::new());
            let id = inner.borrow().id;
            let obj = make_animation_object(inner, ctx, state);
            if let Some(effect_obj) = effect_obj {
                store_in_refs(state, &format!("__anim_effect_{id}"), effect_obj, ctx);
            }
            Ok(BoaValue::from(obj))
        }),
    )?;

    // KeyframeEffect(target, keyframes, options?)
    install_ctor(
        global,
        ctx,
        state,
        "KeyframeEffect",
        "__keyframe_effect_proto",
        2,
        make_native(state, |this, args, state, ctx| {
            if !this_is_constructed(this) {
                return Err(type_error(
                    "Failed to construct 'KeyframeEffect': Please use the 'new' operator.",
                ));
            }
            if args.len() < 2 {
                return Err(type_error(
                    "Failed to construct 'KeyframeEffect': 2 arguments required.",
                ));
            }
            let target = match args.first() {
                Some(v) if !v.is_null() && !v.is_undefined() => Some(this_node(v)?),
                _ => None,
            };
            let keyframes = parse_keyframes(args.get(1), ctx)?;
            let options = parse_options(args.get(2), ctx)?;
            let inner = Rc::new(RefCell::new(EffectInner {
                target,
                pseudo: options.pseudo,
                composite: options.composite,
                iteration_composite: options.iteration_composite,
                keyframes,
                timing: options.timing,
                computed_local: None,
            }));
            Ok(make_effect_object(inner, ctx, state))
        }),
    )?;

    // Illegal constructors.
    for (name, key) in [
        ("AnimationEffect", "__animation_effect_proto"),
        ("AnimationTimeline", "__animation_timeline_proto"),
        ("DocumentTimeline", "__document_timeline_proto"),
        ("CSSAnimation", "__css_animation_proto"),
        ("CSSTransition", "__css_transition_proto"),
    ] {
        install_ctor(
            global,
            ctx,
            state,
            name,
            key,
            0,
            make_native(state, move |_this, _args, _state, _ctx| {
                Err(type_error(format!(
                    "Failed to construct '{name}': Illegal constructor"
                )))
            }),
        )?;
    }
    Ok(())
}

/// `Element.animate` + `Element.getAnimations`.
pub(crate) fn install_element_waapi(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(proto, ctx, state, "animate", 2, |this, args, state, ctx| {
        let node = this_node(this)?;
        if args.is_empty() {
            return Err(type_error(
                "Failed to execute 'animate' on 'Element': 1 argument required.",
            ));
        }
        let keyframes = parse_keyframes(args.first(), ctx)?;
        let options = parse_options(args.get(1), ctx)?;
        let effect_inner = Rc::new(RefCell::new(EffectInner {
            target: Some(node),
            pseudo: options.pseudo,
            composite: options.composite,
            iteration_composite: options.iteration_composite,
            keyframes,
            timing: options.timing,
            computed_local: None,
        }));
        let effect_obj = make_effect_object(effect_inner.clone(), ctx, state);
        let inner = new_anim_inner(state, Some(effect_inner), options.id);
        let id = inner.borrow().id;
        let obj = make_animation_object(inner.clone(), ctx, state);
        store_in_refs(state, &format!("__anim_effect_{id}"), effect_obj, ctx);
        play_animation(&inner, &obj, ctx, state);
        Ok(BoaValue::from(obj))
    });
    set_method(proto, ctx, state, "getAnimations", 1, |this, _args, state, ctx| {
        let node = this_node(this)?;
        sync_css_animations(ctx, state);
        let mut out = Vec::new();
        for obj in registry_objects(ctx, state) {
            let Some(inner) = obj.downcast_ref::<AnimData>().map(|d| d.inner.clone())
            else {
                continue;
            };
            let anim = inner.borrow();
            let target_match = anim
                .effect
                .as_ref()
                .and_then(|e| e.borrow().target.clone())
                .is_some_and(|t| Rc::ptr_eq(&t, &node));
            if target_match && play_state(&anim, state) != "idle" {
                out.push(BoaValue::from(obj.clone()));
            }
        }
        Ok(BoaValue::from(JsArray::from_iter(out.into_iter(), ctx)))
    });
}

/// `Document.getAnimations` (subtree option accepted;
/// returns every non-idle animation in the realm — WAAPI
/// plus M265 CSS animations/transitions).
pub(crate) fn install_document_waapi(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    set_method(proto, ctx, state, "getAnimations", 1, |this, _args, state, ctx| {
        let _ = this_node(this)?;
        sync_css_animations(ctx, state);
        let mut out = Vec::new();
        for obj in registry_objects(ctx, state) {
            let Some(inner) = obj.downcast_ref::<AnimData>().map(|d| d.inner.clone())
            else {
                continue;
            };
            if play_state(&inner.borrow(), state) != "idle" {
                out.push(BoaValue::from(obj.clone()));
            }
        }
        Ok(BoaValue::from(JsArray::from_iter(out.into_iter(), ctx)))
    });
}
