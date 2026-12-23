//! BiDi input state + `input.performActions` / `input.releaseActions`
//! (M67, W3C WD 2026-06-22 §7.9.3.1–2).
//!
//! The wire shapes come from the spec; the VALUES come from
//! Puppeteer-core 25.16.0 (`bidi/Input.js`): special keys arrive
//! as WebDriver private-use code points (`\u{E007}` = Enter,
//! `\u{E003}` = Backspace, ...), printable chars arrive literally
//! (`"a"`, `"A"`), mouse buttons are 0–4 (Left/Middle/Right/Back/
//! Forward), and `mouse.move` with `steps > 0` sends FLOAT x/y.
//! There is NO `code` field on a key action — `key` / `code` /
//! `text` / `vk_code` / `location` are all derived here from the
//! `value` alone.
//!
//! The engine owns NO input state: `Engine::dispatch_mouse_event`
//! takes `button` / `buttons` / `click_count` from the caller,
//! `Engine::dispatch_touch_event` tracks active touches by point
//! id, and `Engine::dispatch_key_event` takes `modifiers` from
//! the caller. The per-(session, context) state lives in
//! `Session.input_states` (the `request_methods` pattern) and
//! dies with the session.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use veyra_engine_api::{KeyEventKind, MouseEventKind, TouchEventKind, TouchPointInput};

use crate::protocol::{error_code, BidiError};
use crate::server::ServerState;

/// Double-click window (M67 deviation (h)): Chrome uses the OS
/// double-click interval; Veyra has no OS setting to read, so the
/// constant is server-side and documented.
const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(500);

/// CDP `buttons` bitmask bits (the engine takes the bitmask from
/// the caller). Back/Forward (buttons 3/4) have no CDP bit.
fn button_bit(button: u32) -> u32 {
    match button {
        0 => 1, // left
        1 => 4, // middle
        2 => 2, // right
        _ => 0,
    }
}

/// One pointer input source's live state (per context).
#[derive(Debug)]
pub struct PointerState {
    /// Last position (CSS px, floats arrive — the engine takes
    /// f64, so nothing is rounded away here).
    pub x: f64,
    pub y: f64,
    /// Whether any `pointerMove` has positioned this source yet
    /// (a `pointer`-origin move before that is `invalid
    /// argument` — see the preflight in `perform_actions`).
    pub positioned: bool,
    /// CDP `buttons` bitmask of the buttons currently held.
    pub buttons: u32,
    /// Buttons currently held, in down order (for the
    /// `releaseActions` undo).
    pub down_buttons: Vec<u32>,
    /// `click_count` of the last `pointerDown` (the matching
    /// `pointerUp` reports it; 0 when no down ever happened).
    pub click_count: i32,
    /// The last `pointerDown`, for the click-count rule
    /// (internal — the record type is module-private).
    pub(crate) last_down: Option<DownRecord>,
    /// Stable engine point id for a touch source (allocated on
    /// down, freed on up).
    pub touch_point_id: Option<i64>,
}

impl PointerState {
    fn new() -> Self {
        PointerState {
            x: 0.0,
            y: 0.0,
            positioned: false,
            buttons: 0,
            down_buttons: Vec::new(),
            click_count: 0,
            last_down: None,
            touch_point_id: None,
        }
    }
}

/// One `pointerDown`, for the click-count rule.
#[derive(Debug, Clone)]
pub(crate) struct DownRecord {
    button: u32,
    x: f64,
    y: f64,
    at: Instant,
    count: i32,
}

/// Pointer kinds. `"pen"` is treated as mouse (deviation: Veyra
/// has no `PointerEvent`, so no engine distinction exists).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerType {
    Mouse,
    Pen,
    Touch,
}

/// One (session, context) input state — the spec's "input state
/// with session and top-level traversable". Survives navigation
/// (same target id), dies with the session.
#[derive(Debug, Default)]
pub struct InputState {
    /// Pointer source id → state.
    pub pointers: HashMap<String, PointerState>,
    /// Modifier key names currently held, in down order
    /// (`"Shift"`, `"Control"`, `"Alt"`, `"Meta"` — the undo
    /// runs them in reverse).
    pub held_modifiers: Vec<String>,
    /// Next engine point id to hand to a touch source.
    pub next_touch_id: i64,
}

impl InputState {
    /// CDP `modifiers` bitmask from the held modifiers
    /// (alt 1, ctrl 2, meta 4, shift 8).
    pub fn modifiers(&self) -> u32 {
        let mut m = 0u32;
        for k in &self.held_modifiers {
            match k.as_str() {
                "Alt" => m |= 1,
                "Control" => m |= 2,
                "Meta" => m |= 4,
                "Shift" => m |= 8,
                _ => {}
            }
        }
        m
    }

    fn pointer(&mut self, id: &str) -> &mut PointerState {
        self.pointers
            .entry(id.to_string())
            .or_insert_with(PointerState::new)
    }
}

// ----------------------------------------------------------------
// Key mapping
// ----------------------------------------------------------------

/// What the engine needs for one key action, derived from the
/// BiDi `value` alone.
#[derive(Debug, Clone)]
pub struct KeyMapping {
    pub key: String,
    pub code: String,
    pub vk_code: i32,
    pub location: i32,
    /// Whether `value` was a single printable char (its `text`
    /// on KeyDown is the char itself; PUA keys insert nothing).
    pub printable: bool,
}

/// PUA code point → key name (Puppeteer's `getBidiKeyValue`,
/// `bidi/Input.js:27` — the reverse table). `None` = no row.
fn pua_key_name(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{E001}' => "Cancel",
        '\u{E002}' => "Help",
        '\u{E003}' => "Backspace",
        '\u{E004}' => "Tab",
        '\u{E005}' => "Clear",
        // M98 §7 (F2): Puppeteer 25.18 encodes Enter as
        // U+E006 (Return); 25.16 sent U+E007, which this
        // table already maps to "Enter". E007 stays mapped
        // to "Enter" (the classic table says Numpad Enter,
        // but `mapping_for_name` has no "NumpadEnter" arm).
        '\u{E006}' => "Enter",
        '\u{E007}' => "Enter",
        '\u{E008}' => "Shift",
        '\u{E009}' => "Control",
        '\u{E00A}' => "Alt",
        '\u{E00B}' => "Pause",
        '\u{E00C}' => "Escape",
        '\u{E00E}' => "PageUp",
        '\u{E00F}' => "PageDown",
        '\u{E010}' => "End",
        '\u{E011}' => "Home",
        '\u{E012}' => "ArrowLeft",
        '\u{E013}' => "ArrowUp",
        '\u{E014}' => "ArrowRight",
        '\u{E015}' => "ArrowDown",
        '\u{E016}' => "Insert",
        '\u{E017}' => "Delete",
        '\u{E019}' => "NumpadEqual",
        '\u{E01A}' => "Numpad0",
        '\u{E01B}' => "Numpad1",
        '\u{E01C}' => "Numpad2",
        '\u{E01D}' => "Numpad3",
        '\u{E01E}' => "Numpad4",
        '\u{E01F}' => "Numpad5",
        '\u{E020}' => "Numpad6",
        '\u{E021}' => "Numpad7",
        '\u{E022}' => "Numpad8",
        '\u{E023}' => "Numpad9",
        '\u{E024}' => "NumpadMultiply",
        '\u{E025}' => "NumpadAdd",
        '\u{E027}' => "NumpadSubtract",
        '\u{E028}' => "NumpadDecimal",
        '\u{E029}' => "NumpadDivide",
        '\u{E031}' => "F1",
        '\u{E032}' => "F2",
        '\u{E033}' => "F3",
        '\u{E034}' => "F4",
        '\u{E035}' => "F5",
        '\u{E036}' => "F6",
        '\u{E037}' => "F7",
        '\u{E038}' => "F8",
        '\u{E039}' => "F9",
        '\u{E03A}' => "F10",
        '\u{E03B}' => "F11",
        '\u{E03C}' => "F12",
        '\u{E03D}' => "Meta",
        '\u{E050}' => "ShiftRight",
        '\u{E051}' => "ControlRight",
        '\u{E052}' => "AltRight",
        '\u{E053}' => "MetaRight",
        _ => return None,
    })
}

/// Key name → `(code, vk_code, location)`. One table for both the
/// PUA rows and raw key names (a raw client may send `"Enter"`
/// directly instead of `\u{E007}`).
fn mapping_for_name(name: &str) -> Option<KeyMapping> {
    let (code, vk_code, location) = match name {
        "Cancel" => ("Cancel", 3, 0),
        "Help" => ("Help", 47, 0),
        "Backspace" => ("Backspace", 8, 0),
        "Tab" => ("Tab", 9, 0),
        "Clear" => ("Clear", 12, 0),
        "Enter" => ("Enter", 13, 0),
        "Shift" => ("ShiftLeft", 16, 1),
        "ShiftRight" => ("ShiftRight", 16, 2),
        "Control" => ("ControlLeft", 17, 1),
        "ControlRight" => ("ControlRight", 17, 2),
        "Alt" => ("AltLeft", 18, 1),
        "AltRight" => ("AltRight", 18, 2),
        "Pause" => ("Pause", 19, 0),
        "Escape" => ("Escape", 27, 0),
        "PageUp" => ("PageUp", 33, 0),
        "PageDown" => ("PageDown", 34, 0),
        "End" => ("End", 35, 0),
        "Home" => ("Home", 36, 0),
        "ArrowLeft" => ("ArrowLeft", 37, 0),
        "ArrowUp" => ("ArrowUp", 38, 0),
        "ArrowRight" => ("ArrowRight", 39, 0),
        "ArrowDown" => ("ArrowDown", 40, 0),
        "Insert" => ("Insert", 45, 0),
        "Delete" => ("Delete", 46, 0),
        "NumpadEqual" => ("NumpadEqual", 187, 3),
        "Numpad0" => ("Numpad0", 96, 3),
        "Numpad1" => ("Numpad1", 97, 3),
        "Numpad2" => ("Numpad2", 98, 3),
        "Numpad3" => ("Numpad3", 99, 3),
        "Numpad4" => ("Numpad4", 100, 3),
        "Numpad5" => ("Numpad5", 101, 3),
        "Numpad6" => ("Numpad6", 102, 3),
        "Numpad7" => ("Numpad7", 103, 3),
        "Numpad8" => ("Numpad8", 104, 3),
        "Numpad9" => ("Numpad9", 105, 3),
        "NumpadMultiply" => ("NumpadMultiply", 106, 3),
        "NumpadAdd" => ("NumpadAdd", 107, 3),
        "NumpadSubtract" => ("NumpadSubtract", 109, 3),
        "NumpadDecimal" => ("NumpadDecimal", 110, 3),
        "NumpadDivide" => ("NumpadDivide", 111, 3),
        "F1" => ("F1", 112, 0),
        "F2" => ("F2", 113, 0),
        "F3" => ("F3", 114, 0),
        "F4" => ("F4", 115, 0),
        "F5" => ("F5", 116, 0),
        "F6" => ("F6", 117, 0),
        "F7" => ("F7", 118, 0),
        "F8" => ("F8", 119, 0),
        "F9" => ("F9", 120, 0),
        "F10" => ("F10", 121, 0),
        "F11" => ("F11", 122, 0),
        "F12" => ("F12", 123, 0),
        "Meta" => ("MetaLeft", 91, 1),
        "MetaRight" => ("MetaRight", 92, 2),
        _ => return None,
    };
    // Left/right variants share the `key` name ("Shift"), the
    // physical `code` differs ("ShiftLeft" / "ShiftRight").
    let key = match name {
        "ShiftRight" => "Shift",
        "ControlRight" => "Control",
        "AltRight" => "Alt",
        "MetaRight" => "Meta",
        other => other,
    };
    Some(KeyMapping {
        key: key.to_string(),
        code: code.to_string(),
        vk_code,
        location,
        printable: false,
    })
}

/// US-layout `code` + `vk_code` for one printable char.
fn printable_mapping(c: char) -> KeyMapping {
    let (code, vk_code) = match c {
        'a'..='z' => (
            format!("Key{}", c.to_ascii_uppercase()),
            c.to_ascii_uppercase() as i32,
        ),
        'A'..='Z' => (format!("Key{c}"), c as i32),
        '0'..='9' => (format!("Digit{c}"), c as i32),
        ';' => ("Semicolon".to_string(), ';' as i32),
        '=' => ("Equal".to_string(), '=' as i32),
        ',' => ("Comma".to_string(), ',' as i32),
        '-' => ("Minus".to_string(), '-' as i32),
        '.' => ("Period".to_string(), '.' as i32),
        '/' => ("Slash".to_string(), '/' as i32),
        '`' => ("Backquote".to_string(), '`' as i32),
        '[' => ("BracketLeft".to_string(), '[' as i32),
        '\\' => ("Backslash".to_string(), '\\' as i32),
        ']' => ("BracketRight".to_string(), ']' as i32),
        '\'' => ("Quote".to_string(), '\'' as i32),
        // M67 deviation (d): punctuation outside the US-layout
        // table has no physical code — the char still inserts,
        // only `event.code` is affected.
        _ => (String::new(), c as i32),
    };
    KeyMapping {
        key: c.to_string(),
        code,
        vk_code,
        location: 0,
        printable: true,
    }
}

/// Map one key action `value` to its engine mapping. Unknown
/// PUA / unmappable values are `invalid argument` — never guess
/// a key name.
pub fn map_key_value(value: &str) -> Result<KeyMapping, BidiError> {
    if value.is_empty() {
        return Err(BidiError::invalid_argument(
            "keyDown/keyUp value must not be empty",
        ));
    }
    // One code point: a PUA key, or a printable char.
    let mut chars = value.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if ('\u{E000}'..='\u{E0FF}').contains(&c) {
            return pua_key_name(c)
                .and_then(mapping_for_name)
                .ok_or_else(|| {
                    BidiError::invalid_argument(format!(
                        "unknown key value (private-use code point): {value:?}"
                    ))
                });
        }
        return Ok(printable_mapping(c));
    }
    // Multi-char: only a known key name is accepted.
    mapping_for_name(value).ok_or_else(|| {
        BidiError::invalid_argument(format!("unknown key value: {value:?}"))
    })
}

/// Whether `key` is a modifier (tracked in the held set).
fn is_modifier(key: &str) -> bool {
    matches!(key, "Shift" | "Control" | "Alt" | "Meta")
}

// ----------------------------------------------------------------
// Extraction (validation — the whole call, before any dispatch)
// ----------------------------------------------------------------

/// `pointerMove` origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Viewport,
    Pointer,
}

/// One validated tick action (source-local; the tick index is
/// the position in the source's `actions` list).
#[derive(Debug, Clone)]
pub enum TickAction {
    Pause {
        duration_ms: u64,
    },
    KeyDown {
        mapping: KeyMapping,
    },
    KeyUp {
        mapping: KeyMapping,
    },
    PointerMove {
        x: f64,
        y: f64,
        duration_ms: u64,
        origin: Origin,
        width: f64,
        height: f64,
        pressure: f64,
    },
    PointerDown {
        button: u32,
        width: f64,
        height: f64,
        pressure: f64,
    },
    PointerUp {
        button: u32,
    },
    /// M88: a wheel scroll. `x`/`y` are the point the scroll
    /// is relative to (viewport origin: absolute; pointer
    /// origin: relative to the first positioned pointer's
    /// position, resolved in `compute_call`). `duration_ms`
    /// is accepted and slept like a pointerMove (M67
    /// deviation (e)), then the scroll jumps.
    Wheel {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        duration_ms: u64,
        origin: Origin,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    None,
    Key,
    Pointer,
    Wheel,
}

/// One validated input source.
#[derive(Debug, Clone)]
pub struct SourcePlan {
    pub id: String,
    pub kind: SourceKind,
    pub pointer_type: PointerType,
    pub actions: Vec<TickAction>,
}

fn invalid(message: impl Into<String>) -> BidiError {
    BidiError::invalid_argument(message)
}

fn unsupported(message: impl Into<String>) -> BidiError {
    BidiError::new(error_code::UNSUPPORTED_OPERATION, message)
}

/// Optional js-uint field (`duration`): present must be a
/// non-negative integer; absent is `default`.
fn opt_duration(action: &Value, what: &str) -> Result<u64, BidiError> {
    match action.get("duration") {
        None => Ok(0),
        Some(v) => v.as_u64().ok_or_else(|| {
            invalid(format!("{what} duration must be a non-negative integer"))
        }),
    }
}

/// Pointer common properties (`width` / `height` / `pressure`),
/// each optional. Puppeteer sends `width: 1` (a JSON integer)
/// but the spec types them js-uint / float, so floats are
/// accepted too — anything non-numeric or out of range is
/// `invalid argument`.
fn common_props(action: &Value, what: &str) -> Result<(f64, f64, f64), BidiError> {
    let num = |name: &str, default: f64| -> Result<f64, BidiError> {
        match action.get(name) {
            None => Ok(default),
            Some(v) => v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
                invalid(format!("{what} {name} must be a finite number"))
            }),
        }
    };
    let width = num("width", 1.0)?;
    let height = num("height", 1.0)?;
    let pressure = num("pressure", 1.0)?;
    if width < 0.0 || height < 0.0 {
        return Err(invalid(format!(
            "{what} width/height must not be negative"
        )));
    }
    if !(0.0..=1.0).contains(&pressure) {
        return Err(invalid(format!(
            "{what} pressure must be between 0 and 1"
        )));
    }
    Ok((width, height, pressure))
}

fn button(action: &Value, what: &str) -> Result<u32, BidiError> {
    let b = action.get("button").and_then(|b| b.as_u64()).ok_or_else(|| {
        invalid(format!("{what} button must be a non-negative integer"))
    })?;
    if b > 4 {
        return Err(invalid(format!(
            "{what} button must be 0-4, got {b}"
        )));
    }
    Ok(b as u32)
}

/// Validate the `actions` array of `input.performActions` into
/// per-source plans. Malformed beats unsupported: a wheel source
/// with a missing `deltaX` is `invalid argument`, and only a
/// fully well-formed wheel / element-origin call is refused with
/// `unsupported operation` — after the whole call validated, so
/// there are never partial effects.
pub fn extract_actions(actions: &Value) -> Result<Vec<SourcePlan>, BidiError> {
    let arr = actions.as_array().ok_or_else(|| {
        invalid("input.performActions actions must be an array")
    })?;
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut plans: Vec<SourcePlan> = Vec::new();
    let mut saw_element_origin = false;
    for source in arr {
        let obj = source.as_object().ok_or_else(|| {
            invalid("input.performActions source must be an object")
        })?;
        let ty = obj
            .get("type")
            .and_then(|t| t.as_str())
            .ok_or_else(|| invalid("input.performActions source needs a string type"))?;
        let id = obj
            .get("id")
            .and_then(|i| i.as_str())
            .ok_or_else(|| invalid("input.performActions source needs a string id"))?;
        if !seen_ids.insert(id.to_string()) {
            return Err(invalid(format!(
                "input.performActions duplicate source id: {id:?}"
            )));
        }
        let list = obj
            .get("actions")
            .and_then(|a| a.as_array())
            .ok_or_else(|| {
                invalid(format!(
                    "input.performActions source {id:?} needs an actions array"
                ))
            })?;
        match ty {
            "none" => {
                let mut out = Vec::new();
                for a in list {
                    let t = a.get("type").and_then(|t| t.as_str()).unwrap_or("");
                    if t != "pause" {
                        return Err(invalid(format!(
                            "none source {id:?} only takes pause actions, got {t:?}"
                        )));
                    }
                    out.push(TickAction::Pause {
                        duration_ms: opt_duration(a, "pause")?,
                    });
                }
                plans.push(SourcePlan {
                    id: id.to_string(),
                    kind: SourceKind::None,
                    pointer_type: PointerType::Mouse,
                    actions: out,
                });
            }
            "key" => {
                let mut out = Vec::new();
                for a in list {
                    let t = a.get("type").and_then(|t| t.as_str()).unwrap_or("");
                    match t {
                        "pause" => out.push(TickAction::Pause {
                            duration_ms: opt_duration(a, "pause")?,
                        }),
                        "keyDown" | "keyUp" => {
                            let value = a.get("value").and_then(|v| v.as_str()).ok_or_else(|| {
                                invalid(format!("{t} needs a string value"))
                            })?;
                            let mapping = map_key_value(value)?;
                            if t == "keyDown" {
                                out.push(TickAction::KeyDown { mapping });
                            } else {
                                out.push(TickAction::KeyUp { mapping });
                            }
                        }
                        other => {
                            return Err(invalid(format!(
                                "key source {id:?} takes pause/keyDown/keyUp, got {other:?}"
                            )));
                        }
                    }
                }
                plans.push(SourcePlan {
                    id: id.to_string(),
                    kind: SourceKind::Key,
                    pointer_type: PointerType::Mouse,
                    actions: out,
                });
            }
            "pointer" => {
                let pointer_type = match obj
                    .get("parameters")
                    .and_then(|p| p.get("pointerType"))
                    .and_then(|t| t.as_str())
                {
                    None => PointerType::Mouse,
                    Some("mouse") => PointerType::Mouse,
                    Some("pen") => PointerType::Pen,
                    Some("touch") => PointerType::Touch,
                    Some(other) => {
                        return Err(invalid(format!(
                            "pointer source {id:?} pointerType must be mouse/pen/touch, got {other:?}"
                        )));
                    }
                };
                let mut out = Vec::new();
                for a in list {
                    let t = a.get("type").and_then(|t| t.as_str()).unwrap_or("");
                    match t {
                        "pause" => out.push(TickAction::Pause {
                            duration_ms: opt_duration(a, "pause")?,
                        }),
                        "pointerDown" => {
                            let b = button(a, "pointerDown")?;
                            let (width, height, pressure) =
                                common_props(a, "pointerDown")?;
                            out.push(TickAction::PointerDown {
                                button: b,
                                width,
                                height,
                                pressure,
                            });
                        }
                        "pointerUp" => {
                            let b = button(a, "pointerUp")?;
                            out.push(TickAction::PointerUp { button: b });
                        }
                        "pointerMove" => {
                            let x = a.get("x").and_then(|v| v.as_f64()).ok_or_else(|| {
                                invalid("pointerMove needs a numeric x")
                            })?;
                            let y = a.get("y").and_then(|v| v.as_f64()).ok_or_else(|| {
                                invalid("pointerMove needs a numeric y")
                            })?;
                            if !x.is_finite() || !y.is_finite() {
                                return Err(invalid(
                                    "pointerMove x/y must be finite numbers",
                                ));
                            }
                            let duration_ms = opt_duration(a, "pointerMove")?;
                            let origin = match a.get("origin") {
                                None => Origin::Viewport,
                                Some(Value::String(s)) => match s.as_str() {
                                    "viewport" => Origin::Viewport,
                                    "pointer" => Origin::Pointer,
                                    other => {
                                        return Err(invalid(format!(
                                            "pointerMove origin must be viewport/pointer, got {other:?}"
                                        )));
                                    }
                                },
                                Some(Value::Object(_)) => {
                                    // Element origin — refused, but
                                    // only after the whole call
                                    // validated (see below).
                                    saw_element_origin = true;
                                    Origin::Viewport
                                }
                                Some(_) => {
                                    return Err(invalid(
                                        "pointerMove origin must be a string or an element object",
                                    ));
                                }
                            };
                            let (width, height, pressure) =
                                common_props(a, "pointerMove")?;
                            out.push(TickAction::PointerMove {
                                x,
                                y,
                                duration_ms,
                                origin,
                                width,
                                height,
                                pressure,
                            });
                        }
                        other => {
                            return Err(invalid(format!(
                                "pointer source {id:?} takes pause/pointerDown/pointerUp/pointerMove, got {other:?}"
                            )));
                        }
                    }
                }
                plans.push(SourcePlan {
                    id: id.to_string(),
                    kind: SourceKind::Pointer,
                    pointer_type,
                    actions: out,
                });
            }
            "wheel" => {
                // M88: wheel is real now — validated fully,
                // then built into a plan. A malformed wheel is
                // still `invalid argument`; an element-object
                // origin sets the flag and the whole call is
                // refused AFTER validation (the pointerMove
                // message pattern — element origins need
                // `script.locateNodes` first).
                let mut out = Vec::new();
                for a in list {
                    let t = a.get("type").and_then(|t| t.as_str()).unwrap_or("");
                    match t {
                        "pause" => {
                            let duration_ms = opt_duration(a, "pause")?;
                            out.push(TickAction::Pause { duration_ms });
                        }
                        "scroll" => {
                            let mut ints = [0i64; 4];
                            for (i, f) in ["x", "y", "deltaX", "deltaY"].iter().enumerate() {
                                ints[i] = a.get(f).and_then(|v| v.as_i64()).ok_or_else(|| {
                                    invalid(format!("scroll needs an integer {f}"))
                                })?;
                            }
                            let duration_ms = opt_duration(a, "scroll")?;
                            let mut origin = Origin::Viewport;
                            if let Some(o) = a.get("origin") {
                                if let Some(s) = o.as_str() {
                                    origin = match s {
                                        "viewport" => Origin::Viewport,
                                        "pointer" => Origin::Pointer,
                                        _ => {
                                            return Err(invalid(format!(
                                                "scroll origin must be viewport/pointer, got {s:?}"
                                            )));
                                        }
                                    };
                                } else if o.is_object() {
                                    saw_element_origin = true;
                                } else {
                                    return Err(invalid(
                                        "scroll origin must be a string or an element object",
                                    ));
                                }
                            }
                            out.push(TickAction::Wheel {
                                x: ints[0] as f64,
                                y: ints[1] as f64,
                                delta_x: ints[2] as f64,
                                delta_y: ints[3] as f64,
                                duration_ms,
                                origin,
                            });
                        }
                        other => {
                            return Err(invalid(format!(
                                "wheel source {id:?} takes pause/scroll, got {other:?}"
                            )));
                        }
                    }
                }
                plans.push(SourcePlan {
                    id: id.to_string(),
                    kind: SourceKind::Wheel,
                    // A wheel source has no pointer type; Mouse
                    // is the neutral default (nothing in the
                    // wheel path reads it).
                    pointer_type: PointerType::Mouse,
                    actions: out,
                });
            }
            other => {
                return Err(invalid(format!(
                    "input.performActions unknown source type: {other:?}"
                )));
            }
        }
    }
    if saw_element_origin {
        return Err(unsupported(
            "pointerMove with an element origin is not supported (resolve via script.locateNodes first)",
        ));
    }
    Ok(plans)
}

/// Tick count: the longest source list (a shorter source pauses
/// past its end).
pub fn tick_count(plans: &[SourcePlan]) -> usize {
    plans.iter().map(|p| p.actions.len()).max().unwrap_or(0)
}

// ----------------------------------------------------------------
// Execution
// ----------------------------------------------------------------

/// One engine call, computed from the live state under the
/// session lock (the actor call itself awaits outside the lock).
enum EngineCall {
    Mouse {
        kind: MouseEventKind,
        x: f64,
        y: f64,
        button: i32,
        buttons: i32,
        click_count: i32,
        modifiers: u32,
    },
    Touch {
        kind: TouchEventKind,
        points: Vec<TouchPointInput>,
    },
    Key {
        kind: KeyEventKind,
        key: String,
        code: String,
        text: String,
        vk_code: i32,
        location: i32,
        modifiers: u32,
    },
    /// M88: a wheel scroll — the innermost scrollable
    /// ancestor under `(x, y)` scrolls by
    /// `(delta_x, delta_y)`.
    Wheel {
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    },
}

fn engine_gone() -> BidiError {
    BidiError::new(error_code::UNKNOWN_ERROR, "engine thread is gone")
}

async fn exec_call(
    state: &Arc<ServerState>,
    target_id: u64,
    call: EngineCall,
) -> Result<(), BidiError> {
    let ok = match call {
        EngineCall::Mouse {
            kind,
            x,
            y,
            button,
            buttons,
            click_count,
            modifiers,
        } => {
            state
                .actor
                .dispatch_mouse_event(target_id, kind, x, y, button, buttons, click_count, modifiers)
                .await
        }
        EngineCall::Touch { kind, points } => {
            state
                .actor
                .dispatch_touch_event(target_id, kind, points)
                .await
        }
        EngineCall::Key {
            kind,
            key,
            code,
            text,
            vk_code,
            location,
            modifiers,
        } => {
            state
                .actor
                .dispatch_key_event(target_id, kind, key, code, text, vk_code, location, modifiers)
                .await
        }
        EngineCall::Wheel {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            state
                .actor
                .wheel_scroll(target_id, x, y, delta_x, delta_y)
                .await
        }
    };
    match ok {
        Some(()) => Ok(()),
        None => Err(engine_gone()),
    }
}

/// Click-count rule (pure, for the unit tests): same button +
/// same rounded position + within the window → previous count +
/// 1, else 1.
fn next_click_count(prev: Option<&DownRecord>, button: u32, x: f64, y: f64, now: Instant) -> i32 {
    match prev {
        Some(d)
            if d.button == button
                && d.x.round() == x.round()
                && d.y.round() == y.round()
                && now.duration_since(d.at) < DOUBLE_CLICK_WINDOW =>
        {
            d.count + 1
        }
        _ => 1,
    }
}

/// Compute one tick action's engine call from the live state
/// (runs under the session lock). `None` = no engine call for
/// this action (touch move before down, touch up without down).
fn compute_call(
    input: &mut InputState,
    plan: &SourcePlan,
    action: &TickAction,
) -> Option<EngineCall> {
    // M235: held keyboard modifiers ride pointer events too.
    let held = input.modifiers();
    match action {
        TickAction::Pause { .. } => None,
        TickAction::KeyDown { mapping } => {
            if is_modifier(&mapping.key) && !input.held_modifiers.contains(&mapping.key) {
                input.held_modifiers.push(mapping.key.clone());
            }
            Some(EngineCall::Key {
                kind: KeyEventKind::KeyDown,
                key: mapping.key.clone(),
                code: mapping.code.clone(),
                text: if mapping.printable {
                    mapping.key.clone()
                } else {
                    String::new()
                },
                vk_code: mapping.vk_code,
                location: mapping.location,
                modifiers: input.modifiers(),
            })
        }
        TickAction::KeyUp { mapping } => {
            // The KeyUp itself carries the modifiers as they
            // were BEFORE the release (Chrome reports
            // shiftKey=true on the Shift keyup).
            let call = EngineCall::Key {
                kind: KeyEventKind::KeyUp,
                key: mapping.key.clone(),
                code: mapping.code.clone(),
                text: String::new(),
                vk_code: mapping.vk_code,
                location: mapping.location,
                modifiers: input.modifiers(),
            };
            if is_modifier(&mapping.key) {
                input.held_modifiers.retain(|k| k != &mapping.key);
            }
            Some(call)
        }
        TickAction::PointerMove {
            x,
            y,
            origin,
            width,
            height,
            pressure,
            ..
        } => {
            let state = input.pointer(&plan.id);
            let (nx, ny) = match origin {
                Origin::Viewport => (*x, *y),
                // The preflight guarantees a position exists.
                Origin::Pointer => (state.x + *x, state.y + *y),
            };
            state.x = nx;
            state.y = ny;
            state.positioned = true;
            if plan.pointer_type == PointerType::Touch {
                match state.touch_point_id {
                    Some(pid) => Some(EngineCall::Touch {
                        kind: TouchEventKind::Move,
                        points: vec![TouchPointInput {
                            id: pid,
                            x: nx,
                            y: ny,
                            radius_x: *width,
                            radius_y: *height,
                            rotation_angle: 0.0,
                            force: *pressure,
                        }],
                    }),
                    // Move before any down only positions the
                    // source (the engine creates the touch at
                    // the down position).
                    None => None,
                }
            } else {
                Some(EngineCall::Mouse {
                    kind: MouseEventKind::Moved,
                    x: nx,
                    y: ny,
                    button: 0,
                    buttons: state.buttons as i32,
                    click_count: 0,
                    modifiers: held,
                })
            }
        }
        TickAction::PointerDown {
            button,
            width,
            height,
            pressure,
        } => {
            let (x, y) = {
                let state = input.pointer(&plan.id);
                (state.x, state.y)
            };
            if plan.pointer_type == PointerType::Touch {
                // Allocate the point id BEFORE borrowing the
                // pointer state (it lives on `input` itself).
                let pid = match input
                    .pointers
                    .get(&plan.id)
                    .and_then(|p| p.touch_point_id)
                {
                    Some(pid) => pid,
                    None => {
                        let pid = input.next_touch_id;
                        input.next_touch_id += 1;
                        pid
                    }
                };
                let state = input.pointer(&plan.id);
                state.touch_point_id = Some(pid);
                if !state.down_buttons.contains(button) {
                    state.down_buttons.push(*button);
                }
                Some(EngineCall::Touch {
                    kind: TouchEventKind::Start,
                    points: vec![TouchPointInput {
                        id: pid,
                        x,
                        y,
                        radius_x: *width,
                        radius_y: *height,
                        rotation_angle: 0.0,
                        force: *pressure,
                    }],
                })
            } else {
                let state = input.pointer(&plan.id);
                let count = next_click_count(state.last_down.as_ref(), *button, x, y, Instant::now());
                state.last_down = Some(DownRecord {
                    button: *button,
                    x,
                    y,
                    at: Instant::now(),
                    count,
                });
                state.click_count = count;
                state.buttons |= button_bit(*button);
                if !state.down_buttons.contains(button) {
                    state.down_buttons.push(*button);
                }
                Some(EngineCall::Mouse {
                    kind: MouseEventKind::Pressed,
                    x,
                    y,
                    button: *button as i32,
                    buttons: state.buttons as i32,
                    click_count: count,
                    modifiers: held,
                })
            }
        }
        TickAction::PointerUp { button } => {
            let state = input.pointer(&plan.id);
            let (x, y) = (state.x, state.y);
            if plan.pointer_type == PointerType::Touch {
                let pid = state.touch_point_id.take();
                state.down_buttons.retain(|b| b != button);
                pid.map(|pid| EngineCall::Touch {
                    kind: TouchEventKind::End,
                    points: vec![TouchPointInput {
                        id: pid,
                        x,
                        y,
                        radius_x: 1.0,
                        radius_y: 1.0,
                        rotation_angle: 0.0,
                        force: 1.0,
                    }],
                })
            } else {
                let count = state.click_count;
                state.buttons &= !button_bit(*button);
                state.down_buttons.retain(|b| b != button);
                Some(EngineCall::Mouse {
                    kind: MouseEventKind::Released,
                    x,
                    y,
                    button: *button as i32,
                    buttons: state.buttons as i32,
                    click_count: count,
                    modifiers: held,
                })
            }
        }
        TickAction::Wheel {
            x,
            y,
            delta_x,
            delta_y,
            origin,
            ..
        } => {
            let (nx, ny) = match origin {
                Origin::Viewport => (*x, *y),
                // The preflight guarantees a position exists.
                // "First positioned pointer", by source id for
                // determinism (in practice there is one mouse).
                Origin::Pointer => {
                    let mut ids: Vec<&String> = input.pointers.keys().collect();
                    ids.sort();
                    let (px, py) = ids
                        .iter()
                        .find_map(|id| {
                            let p = &input.pointers[*id];
                            p.positioned.then_some((p.x, p.y))
                        })
                        .unwrap_or((0.0, 0.0));
                    (px + *x, py + *y)
                }
            };
            Some(EngineCall::Wheel {
                x: nx as f32,
                y: ny as f32,
                delta_x: *delta_x as f32,
                delta_y: *delta_y as f32,
            })
        }
    }
}

/// `input.performActions` (§7.9.3.1): validate the whole call,
/// preflight `pointer`-origin moves against the live positions,
/// then dispatch tick by tick in call order. Returns `{}`
/// (EmptyResult) on success.
pub async fn perform_actions(
    state: &Arc<ServerState>,
    session_id: &str,
    target_id: u64,
    plans: Vec<SourcePlan>,
) -> Result<Value, BidiError> {
    // Preflight: a `pointer`-origin move needs a positioned
    // source. Simulate positioned-ness over the plan in tick
    // order, seeded from the live state — so the error surfaces
    // before ANY dispatch (no partial effects).
    let positioned = state
        .sessions
        .with_session(session_id, |s| {
            s.input_states
                .get(&target_id)
                .map(|st| {
                    st.pointers
                        .iter()
                        .map(|(id, p)| (id.clone(), p.positioned))
                        .collect::<HashMap<String, bool>>()
                })
                .unwrap_or_default()
        })
        .ok_or_else(|| BidiError::invalid_session_id())?;
    let mut positioned = positioned;
    for tick in 0..tick_count(&plans) {
        for plan in &plans {
            let Some(action) = plan.actions.get(tick) else {
                continue;
            };
            match action {
                TickAction::PointerMove { origin, .. } if plan.kind == SourceKind::Pointer => {
                    if *origin == Origin::Pointer
                        && !positioned.get(&plan.id).copied().unwrap_or(false)
                    {
                        return Err(invalid(format!(
                            "pointerMove with origin \"pointer\" but source {:?} has no prior position",
                            plan.id
                        )));
                    }
                    positioned.insert(plan.id.clone(), true);
                }
                // M88: a `pointer`-origin wheel needs SOME
                // positioned pointer (any source — the wheel
                // has no pointer of its own). Same shape as
                // the pointerMove preflight: the error surfaces
                // before ANY dispatch.
                TickAction::Wheel { origin, .. } if plan.kind == SourceKind::Wheel => {
                    if *origin == Origin::Pointer && !positioned.values().any(|p| *p) {
                        return Err(invalid(
                            "scroll with origin \"pointer\" but no pointer has a prior position",
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    // Dispatch tick by tick. Each action computes its engine
    // call from the live state under a short lock, then awaits
    // the actor call outside it.
    for tick in 0..tick_count(&plans) {
        for plan in &plans {
            let Some(action) = plan.actions.get(tick) else {
                continue;
            };
            match action {
                TickAction::Pause { duration_ms } => {
                    if *duration_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(*duration_ms)).await;
                    }
                }
                TickAction::PointerMove { duration_ms, .. }
                | TickAction::Wheel { duration_ms, .. } => {
                    if *duration_ms > 0 {
                        // M67 deviation (e): sleep, then jump to
                        // the final position (no interpolation).
                        // A wheel scroll takes the same shape.
                        tokio::time::sleep(Duration::from_millis(*duration_ms)).await;
                    }
                    let call = state
                        .sessions
                        .with_session(session_id, |s| {
                            let input = s.input_states.entry(target_id).or_default();
                            compute_call(input, plan, action)
                        })
                        .ok_or_else(|| BidiError::invalid_session_id())?;
                    if let Some(call) = call {
                        exec_call(state, target_id, call).await?;
                    }
                }
                _ => {
                    let call = state
                        .sessions
                        .with_session(session_id, |s| {
                            let input = s.input_states.entry(target_id).or_default();
                            compute_call(input, plan, action)
                        })
                        .ok_or_else(|| BidiError::invalid_session_id())?;
                    if let Some(call) = call {
                        exec_call(state, target_id, call).await?;
                    }
                }
            }
        }
    }
    Ok(Value::Object(Default::default()))
}

/// `input.releaseActions` (§7.9.3.2): dispatch the undo for
/// everything still held (keys in reverse down order, pointer
/// buttons in reverse down order), then drop the context's
/// input state. Returns `{}`.
pub async fn release_actions(
    state: &Arc<ServerState>,
    session_id: &str,
    target_id: u64,
) -> Result<Value, BidiError> {
    let calls = state
        .sessions
        .with_session(session_id, |s| {
            let Some(mut input) = s.input_states.remove(&target_id) else {
                return Vec::new();
            };
            let mut calls: Vec<EngineCall> = Vec::new();
            // Keys still held, in reverse down order. The
            // modifiers shrink as each key is released, so the
            // KeyUp of a modifier still reports it held.
            let mut held = std::mem::take(&mut input.held_modifiers);
            while let Some(key) = held.pop() {
                let mapping = mapping_for_name(&key).unwrap_or(KeyMapping {
                    key: key.clone(),
                    code: String::new(),
                    vk_code: 0,
                    location: 0,
                    printable: false,
                });
                calls.push(EngineCall::Key {
                    kind: KeyEventKind::KeyUp,
                    key: mapping.key,
                    code: mapping.code,
                    text: String::new(),
                    vk_code: mapping.vk_code,
                    location: mapping.location,
                    modifiers: {
                        let mut m = 0u32;
                        for k in &held {
                            match k.as_str() {
                                "Alt" => m |= 1,
                                "Control" => m |= 2,
                                "Meta" => m |= 4,
                                "Shift" => m |= 8,
                                _ => {}
                            }
                        }
                        // The key being released is still held
                        // for its own KeyUp.
                        match key.as_str() {
                            "Alt" => m |= 1,
                            "Control" => m |= 2,
                            "Meta" => m |= 4,
                            "Shift" => m |= 8,
                            _ => {}
                        }
                        m
                    },
                });
            }
            // Pointer buttons still down, in reverse down order.
            for (id, pointer) in input.pointers.iter_mut() {
                let pointer_type = pointer.pointer_type_for_undo();
                let mut buttons = std::mem::take(&mut pointer.down_buttons);
                while let Some(button) = buttons.pop() {
                    if pointer_type == PointerType::Touch {
                        if let Some(pid) = pointer.touch_point_id.take() {
                            calls.push(EngineCall::Touch {
                                kind: TouchEventKind::End,
                                points: vec![TouchPointInput {
                                    id: pid,
                                    x: pointer.x,
                                    y: pointer.y,
                                    radius_x: 1.0,
                                    radius_y: 1.0,
                                    rotation_angle: 0.0,
                                    force: 1.0,
                                }],
                            });
                        }
                    } else {
                        pointer.buttons &= !button_bit(button);
                        calls.push(EngineCall::Mouse {
                            kind: MouseEventKind::Released,
                            x: pointer.x,
                            y: pointer.y,
                            button: button as i32,
                            buttons: pointer.buttons as i32,
                            click_count: pointer.click_count,
                            modifiers: 0,
                        });
                    }
                }
                let _ = id;
            }
            calls
        })
        .ok_or_else(|| BidiError::invalid_session_id())?;
    for call in calls {
        exec_call(state, target_id, call).await?;
    }
    Ok(Value::Object(Default::default()))
}

impl PointerState {
    /// Pointer kind as last used by this source (a touch source
    /// that never went down has no engine touch to end).
    fn pointer_type_for_undo(&self) -> PointerType {
        if self.touch_point_id.is_some() {
            PointerType::Touch
        } else if self.down_buttons.is_empty() {
            // Nothing held — the kind is irrelevant.
            PointerType::Mouse
        } else {
            // A held mouse/pen button: the touch id would be
            // Some for a touch source, so this is mouse/pen.
            PointerType::Mouse
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pua_table_maps_puppeteer_keys() {
        let cases = [
            ("\u{E007}", "Enter", "Enter", 13, 0),
            ("\u{E003}", "Backspace", "Backspace", 8, 0),
            ("\u{E004}", "Tab", "Tab", 9, 0),
            ("\u{E00C}", "Escape", "Escape", 27, 0),
            ("\u{E012}", "ArrowLeft", "ArrowLeft", 37, 0),
            ("\u{E013}", "ArrowUp", "ArrowUp", 38, 0),
            ("\u{E014}", "ArrowRight", "ArrowRight", 39, 0),
            ("\u{E015}", "ArrowDown", "ArrowDown", 40, 0),
            ("\u{E017}", "Delete", "Delete", 46, 0),
            ("\u{E010}", "End", "End", 35, 0),
            ("\u{E011}", "Home", "Home", 36, 0),
            ("\u{E031}", "F1", "F1", 112, 0),
            ("\u{E03C}", "F12", "F12", 123, 0),
            ("\u{E008}", "Shift", "ShiftLeft", 16, 1),
            ("\u{E009}", "Control", "ControlLeft", 17, 1),
            ("\u{E00A}", "Alt", "AltLeft", 18, 1),
            ("\u{E03D}", "Meta", "MetaLeft", 91, 1),
            ("\u{E050}", "Shift", "ShiftRight", 16, 2),
            ("\u{E01A}", "Numpad0", "Numpad0", 96, 3),
        ];
        for (value, key, code, vk, loc) in cases {
            let m = map_key_value(value).unwrap_or_else(|e| panic!("{value:?}: {e:?}"));
            assert_eq!(m.key, key, "{value:?}");
            assert_eq!(m.code, code, "{value:?}");
            assert_eq!(m.vk_code, vk, "{value:?}");
            assert_eq!(m.location, loc, "{value:?}");
            assert!(!m.printable, "{value:?}");
        }
    }

    #[test]
    fn unknown_pua_is_invalid_argument() {
        let err = map_key_value("\u{E0FF}").unwrap_err();
        assert_eq!(err.code, error_code::INVALID_ARGUMENT);
    }

    #[test]
    fn pua_e006_is_enter() {
        // M98 §7 (F2): Puppeteer 25.18 encodes Enter as
        // U+E006 (Return); 25.16 sent U+E007. The pin:
        // E006 must map to "Enter", not invalid-argument.
        let m = map_key_value("\u{E006}").unwrap();
        assert_eq!(m.key.as_str(), "Enter");
    }

    #[test]
    fn printable_derivation() {
        let m = map_key_value("a").unwrap();
        assert_eq!((m.key.as_str(), m.code.as_str(), m.vk_code), ("a", "KeyA", 65));
        assert!(m.printable);
        let m = map_key_value("A").unwrap();
        assert_eq!((m.key.as_str(), m.code.as_str(), m.vk_code), ("A", "KeyA", 65));
        let m = map_key_value("1").unwrap();
        assert_eq!((m.key.as_str(), m.code.as_str(), m.vk_code), ("1", "Digit1", 49));
        let m = map_key_value(";").unwrap();
        assert_eq!(m.code, "Semicolon");
        // Raw key names are accepted too.
        let m = map_key_value("Enter").unwrap();
        assert_eq!(m.key, "Enter");
        // Multi-char gibberish is not.
        assert!(map_key_value("NotAKey").is_err());
        assert!(map_key_value("").is_err());
    }

    #[test]
    fn click_count_rule() {
        let now = Instant::now();
        let prev = DownRecord {
            button: 0,
            x: 10.0,
            y: 20.0,
            at: now,
            count: 1,
        };
        // Same button + position, inside the window → 2.
        assert_eq!(
            next_click_count(Some(&prev), 0, 10.0, 20.0, now + Duration::from_millis(100)),
            2
        );
        // Different button → 1.
        assert_eq!(
            next_click_count(Some(&prev), 2, 10.0, 20.0, now + Duration::from_millis(100)),
            1
        );
        // Different position → 1.
        assert_eq!(
            next_click_count(Some(&prev), 0, 99.0, 20.0, now + Duration::from_millis(100)),
            1
        );
        // Outside the window → 1.
        assert_eq!(
            next_click_count(Some(&prev), 0, 10.0, 20.0, now + Duration::from_millis(600)),
            1
        );
        // No previous down → 1.
        assert_eq!(next_click_count(None, 0, 10.0, 20.0, now), 1);
    }

    #[test]
    fn extract_validates_everything() {
        // Happy path: key + pointer in one call.
        let plans = extract_actions(&json!([
            {"type": "key", "id": "k", "actions": [
                {"type": "keyDown", "value": "a"},
                {"type": "keyUp", "value": "a"}
            ]},
            {"type": "pointer", "id": "m", "actions": [
                {"type": "pointerMove", "x": 10, "y": 20},
                {"type": "pointerDown", "button": 0},
                {"type": "pointerUp", "button": 0}
            ]}
        ]))
        .unwrap();
        assert_eq!(plans.len(), 2);
        assert_eq!(tick_count(&plans), 3);
        // The shorter source pauses past its end (tick 2 has
        // only the pointer action).
        assert_eq!(plans[0].actions.len(), 2);
        assert_eq!(plans[1].actions.len(), 3);

        // Duplicate source id.
        assert!(extract_actions(&json!([
            {"type": "key", "id": "k", "actions": []},
            {"type": "key", "id": "k", "actions": []}
        ]))
        .is_err());
        // Unknown source type.
        assert!(extract_actions(&json!([
            {"type": "teleport", "id": "t", "actions": []}
        ]))
        .is_err());
        // Unknown action type for the source.
        assert!(extract_actions(&json!([
            {"type": "key", "id": "k", "actions": [{"type": "pointerDown", "button": 0}]}
        ]))
        .is_err());
        // Button out of range.
        assert!(extract_actions(&json!([
            {"type": "pointer", "id": "m", "actions": [{"type": "pointerDown", "button": 5}]}
        ]))
        .is_err());
        // Move without x.
        assert!(extract_actions(&json!([
            {"type": "pointer", "id": "m", "actions": [{"type": "pointerMove", "y": 5}]}
        ]))
        .is_err());
        // keyDown without value.
        assert!(extract_actions(&json!([
            {"type": "key", "id": "k", "actions": [{"type": "keyDown"}]}
        ]))
        .is_err());
        // Unknown PUA.
        assert!(extract_actions(&json!([
            {"type": "key", "id": "k", "actions": [{"type": "keyDown", "value": "\u{E0FF}"}]}
        ]))
        .is_err());
        // Floats are accepted on pointerMove (Puppeteer sends
        // them with steps > 0).
        assert!(extract_actions(&json!([
            {"type": "pointer", "id": "m", "actions": [{"type": "pointerMove", "x": 10.5, "y": 20.25}]}
        ]))
        .is_ok());
        // Bad pointerType.
        assert!(extract_actions(&json!([
            {"type": "pointer", "id": "m", "parameters": {"pointerType": "laser"}, "actions": []}
        ]))
        .is_err());
    }

    #[test]
    fn extract_wheel_is_supported_and_element_origin_is_not() {
        // M88: a viewport-origin wheel builds a plan.
        let plans = extract_actions(&json!([
            {"type": "wheel", "id": "w", "actions": [
                {"type": "scroll", "x": 0, "y": 0, "deltaX": 0, "deltaY": 100}
            ]}
        ]))
        .unwrap();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].kind, SourceKind::Wheel);
        assert_eq!(plans[0].actions.len(), 1);
        assert!(matches!(
            plans[0].actions[0],
            TickAction::Wheel { delta_y: 100.0, origin: Origin::Viewport, .. }
        ));
        // Malformed wheel is still `invalid argument`.
        let err = extract_actions(&json!([
            {"type": "wheel", "id": "w", "actions": [
                {"type": "scroll", "x": 0, "y": 0, "deltaY": 100}
            ]}
        ]))
        .unwrap_err();
        assert_eq!(err.code, error_code::INVALID_ARGUMENT);
        // Wheel with an element origin is refused (whole call,
        // after validation — the pointerMove pattern).
        let err = extract_actions(&json!([
            {"type": "wheel", "id": "w", "actions": [
                {"type": "scroll", "x": 0, "y": 0, "deltaX": 0, "deltaY": 100, "origin": {"type": "element", "element": {"sharedId": "1"}}}
            ]}
        ]))
        .unwrap_err();
        assert_eq!(err.code, error_code::UNSUPPORTED_OPERATION);
        // Element origin on pointerMove, unchanged.
        let err = extract_actions(&json!([
            {"type": "pointer", "id": "m", "actions": [
                {"type": "pointerMove", "x": 1, "y": 2, "origin": {"type": "element", "element": {"sharedId": "1"}}}
            ]}
        ]))
        .unwrap_err();
        assert_eq!(err.code, error_code::UNSUPPORTED_OPERATION);
    }

    #[test]
    fn release_undo_computation() {
        // Held Shift + held left button → undo is keyUp(Shift)
        // + pointerUp(0); the state is dropped by the caller
        // (release_actions), this pins the per-action calls.
        let mut input = InputState::default();
        let key_plan = SourcePlan {
            id: "k".to_string(),
            kind: SourceKind::Key,
            pointer_type: PointerType::Mouse,
            actions: vec![],
        };
        let shift = map_key_value("\u{E008}").unwrap();
        let call = compute_call(
            &mut input,
            &key_plan,
            &TickAction::KeyDown { mapping: shift },
        )
        .unwrap();
        assert!(matches!(call, EngineCall::Key { modifiers: 8, .. }));
        let mouse_plan = SourcePlan {
            id: "m".to_string(),
            kind: SourceKind::Pointer,
            pointer_type: PointerType::Mouse,
            actions: vec![],
        };
        let call = compute_call(
            &mut input,
            &mouse_plan,
            &TickAction::PointerMove {
                x: 30.0,
                y: 40.0,
                duration_ms: 0,
                origin: Origin::Viewport,
                width: 1.0,
                height: 1.0,
                pressure: 1.0,
            },
        )
        .unwrap();
        assert!(matches!(
            call,
            EngineCall::Mouse { kind: MouseEventKind::Moved, x: 30.0, y: 40.0, .. }
        ));
        let call = compute_call(
            &mut input,
            &mouse_plan,
            &TickAction::PointerDown {
                button: 0,
                width: 1.0,
                height: 1.0,
                pressure: 1.0,
            },
        )
        .unwrap();
        assert!(matches!(
            call,
            EngineCall::Mouse { kind: MouseEventKind::Pressed, buttons: 1, click_count: 1, .. }
        ));
        // Modifiers survive across sources (one state).
        assert_eq!(input.modifiers(), 8);
        // KeyUp of Shift still reports shift held.
        let shift = map_key_value("\u{E008}").unwrap();
        let call = compute_call(
            &mut input,
            &key_plan,
            &TickAction::KeyUp { mapping: shift },
        )
        .unwrap();
        assert!(matches!(call, EngineCall::Key { modifiers: 8, .. }));
        assert_eq!(input.modifiers(), 0);
    }
}
