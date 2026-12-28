//! Event constructor batch (M235, audit M231 tier-1 #9):
//! `UIEvent`, `PointerEvent`, `WheelEvent`, `FocusEvent`,
//! `DragEvent`, `ClipboardEvent`, `CompositionEvent`,
//! `HashChangeEvent`, `PopStateEvent`, `StorageEvent`,
//! `CloseEvent`, `AnimationEvent`, `TransitionEvent`,
//! `BeforeUnloadEvent`, `SubmitEvent`, `FormDataEvent`,
//! `ToggleEvent` — all absent before, so a script
//! synthesizing one (`new PointerEvent('pointerdown', …)`)
//! died with `TypeError: … is not a constructor`.
//!
//! Shape: one table, one generic constructor. Each class
//! declares its parent (`Event` / `UIEvent` / `MouseEvent`)
//! and its init fields; field values live in own
//! `__<name>` properties read by prototype accessors (the
//! `ErrorEvent`/`PageTransitionEvent` pattern), so no
//! `EventState` growth per class. Mouse-family classes
//! (`Pointer`/`Wheel`/`Drag`) additionally fill the shared
//! mouse fields (coordinates, button, modifiers, movement,
//! offset/page) exactly like the `MouseEvent` constructor,
//! and UI-family classes fill `detail`/`view`.
//!
//! `MouseEvent`/`KeyboardEvent`/`InputEvent`/`TouchEvent`
//! prototypes are reparented onto `UIEvent.prototype`
//! (their spec parent), so `instanceof UIEvent` holds and
//! `view`/`which` resolve; `MouseEvent.detail` still
//! shadows the UI accessor with the click count.
//!
//! Honest remainders: `getCoalescedEvents` /
//! `getPredictedEvents` return `[]` (no coalescing queue);
//! `DragEvent.dataTransfer` / `ClipboardEvent.clipboardData`
//! default to `null` (the Chrome constructor default —
//! only a real drag/paste dispatch carries one, and the
//! engine dispatches neither yet); `StorageEvent.storageArea`
//! is whatever init carried (no identity check against the
//! realm's storage singletons).

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue};

use crate::bindings::{
    arg_string, define_accessor, define_data, get_from_refs, init_bool, init_number,
    init_string, js_bool, js_str, make_native, native_fn, parse_event_init, set_method,
    store_in_refs, this_event_state, this_is_constructed, throw_dom_exception, type_error,
    value_to_node,
    wrap_event_with_proto, wrap_node, EventState,
};
use crate::runtime::{boa_error_to_js, HostState, JsError};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Num,
    Str,
    Bool,
    /// Any value; absent/`undefined` → `null`.
    AnyNull,
    /// A node wrapper or `null` (non-node init → `null`).
    NodeNull,
    /// String with a writable accessor (`BeforeUnloadEvent.returnValue`).
    WritableStr,
    /// `FormDataEvent.formData`: init value, else a fresh empty `FormData`.
    FormDataNew,
}

#[derive(Clone, Copy)]
struct Field {
    name: &'static str,
    kind: Kind,
    num_default: f64,
}

const fn num(name: &'static str) -> Field {
    Field { name, kind: Kind::Num, num_default: 0.0 }
}
const fn num_d(name: &'static str, d: f64) -> Field {
    Field { name, kind: Kind::Num, num_default: d }
}
const fn string(name: &'static str) -> Field {
    Field { name, kind: Kind::Str, num_default: 0.0 }
}
const fn boolean(name: &'static str) -> Field {
    Field { name, kind: Kind::Bool, num_default: 0.0 }
}
const fn any_null(name: &'static str) -> Field {
    Field { name, kind: Kind::AnyNull, num_default: 0.0 }
}
const fn node_null(name: &'static str) -> Field {
    Field { name, kind: Kind::NodeNull, num_default: 0.0 }
}

#[derive(Clone, Copy, PartialEq)]
enum Parent {
    Event,
    Ui,
    Mouse,
}

struct Class {
    name: &'static str,
    parent: Parent,
    fields: &'static [Field],
}

const CLASSES: &[Class] = &[
    Class {
        name: "UIEvent",
        parent: Parent::Event,
        fields: &[],
    },
    Class {
        name: "PointerEvent",
        parent: Parent::Mouse,
        fields: &[
            num("pointerId"),
            num_d("width", 1.0),
            num_d("height", 1.0),
            num("pressure"),
            num("tangentialPressure"),
            num("tiltX"),
            num("tiltY"),
            num("twist"),
            num("altitudeAngle"),
            num("azimuthAngle"),
            string("pointerType"),
            boolean("isPrimary"),
        ],
    },
    Class {
        name: "WheelEvent",
        parent: Parent::Mouse,
        fields: &[num("deltaX"), num("deltaY"), num("deltaZ"), num("deltaMode")],
    },
    Class {
        name: "DragEvent",
        parent: Parent::Mouse,
        fields: &[any_null("dataTransfer")],
    },
    Class {
        name: "FocusEvent",
        parent: Parent::Ui,
        fields: &[node_null("relatedTarget")],
    },
    Class {
        name: "CompositionEvent",
        parent: Parent::Ui,
        fields: &[string("data")],
    },
    Class {
        name: "ClipboardEvent",
        parent: Parent::Event,
        fields: &[any_null("clipboardData")],
    },
    Class {
        name: "HashChangeEvent",
        parent: Parent::Event,
        fields: &[string("oldURL"), string("newURL")],
    },
    Class {
        name: "PopStateEvent",
        parent: Parent::Event,
        fields: &[any_null("state"), boolean("hasUAVisualTransition")],
    },
    Class {
        name: "StorageEvent",
        parent: Parent::Event,
        fields: &[
            any_null("key"),
            any_null("oldValue"),
            any_null("newValue"),
            string("url"),
            any_null("storageArea"),
        ],
    },
    Class {
        name: "CloseEvent",
        parent: Parent::Event,
        fields: &[boolean("wasClean"), num("code"), string("reason")],
    },
    Class {
        name: "AnimationEvent",
        parent: Parent::Event,
        fields: &[string("animationName"), num("elapsedTime"), string("pseudoElement")],
    },
    Class {
        name: "AnimationPlaybackEvent",
        parent: Parent::Event,
        fields: &[num("currentTime"), num("timelineTime")],
    },
    Class {
        name: "TransitionEvent",
        parent: Parent::Event,
        fields: &[string("propertyName"), num("elapsedTime"), string("pseudoElement")],
    },
    Class {
        name: "BeforeUnloadEvent",
        parent: Parent::Event,
        fields: &[Field { name: "returnValue", kind: Kind::WritableStr, num_default: 0.0 }],
    },
    Class {
        name: "SubmitEvent",
        parent: Parent::Event,
        fields: &[node_null("submitter")],
    },
    Class {
        name: "FormDataEvent",
        parent: Parent::Event,
        fields: &[Field { name: "formData", kind: Kind::FormDataNew, num_default: 0.0 }],
    },
    Class {
        name: "ToggleEvent",
        parent: Parent::Event,
        fields: &[string("oldState"), string("newState")],
    },
];

fn refs_key(name: &str) -> String {
    // UIEvent -> __ui_event_proto, PointerEvent -> __pointer_event_proto…
    let mut out = String::from("__");
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out.push_str("_proto");
    out
}

/// Fill the shared mouse fields from an init dict (the
/// `MouseEvent` constructor's M37+M235 parsing, shared by
/// the mouse-family classes).
fn fill_mouse(event_state: &mut EventState, opts: &JsObject, ctx: &mut Context) {
    let client_x = init_number(opts, "clientX", ctx, 0.0);
    let client_y = init_number(opts, "clientY", ctx, 0.0);
    event_state.mouse_client_x = client_x;
    event_state.mouse_client_y = client_y;
    event_state.mouse_screen_x = init_number(opts, "screenX", ctx, client_x);
    event_state.mouse_screen_y = init_number(opts, "screenY", ctx, client_y);
    event_state.mouse_button = init_number(opts, "button", ctx, 0.0) as i32;
    event_state.mouse_buttons = init_number(opts, "buttons", ctx, 0.0).max(0.0) as u32;
    event_state.mouse_detail = init_number(opts, "detail", ctx, 0.0);
    if let Ok(related) = opts.get(JsString::from("relatedTarget"), ctx) {
        event_state.mouse_related_target = value_to_node(&related);
    }
    event_state.mouse_ctrl = init_bool(opts, "ctrlKey", ctx);
    event_state.mouse_shift = init_bool(opts, "shiftKey", ctx);
    event_state.mouse_alt = init_bool(opts, "altKey", ctx);
    event_state.mouse_meta = init_bool(opts, "metaKey", ctx);
    event_state.mouse_movement_x = init_number(opts, "movementX", ctx, 0.0);
    event_state.mouse_movement_y = init_number(opts, "movementY", ctx, 0.0);
    for (name, slot) in [
        ("offsetX", &mut event_state.mouse_offset_x),
        ("offsetY", &mut event_state.mouse_offset_y),
        ("pageX", &mut event_state.mouse_page_x),
        ("pageY", &mut event_state.mouse_page_y),
    ] {
        if let Ok(v) = opts.get(JsString::from(name), ctx) {
            if !v.is_undefined() && !v.is_null() {
                *slot = v.to_number(ctx).ok();
            }
        }
    }
}

/// One field value out of the init dict, per its kind.
fn field_value(
    field: &Field,
    opts: Option<&JsObject>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<BoaValue, BoaError> {
    let Some(opts) = opts else {
        return Ok(match field.kind {
            Kind::Num => BoaValue::from(field.num_default),
            Kind::Str | Kind::WritableStr => js_str(""),
            Kind::Bool => js_bool(false),
            Kind::AnyNull | Kind::NodeNull => BoaValue::null(),
            Kind::FormDataNew => BoaValue::from(crate::form_data::make_form_data_object(
                Rc::new(RefCell::new(Vec::new())),
                ctx,
                state,
            )?),
        });
    };
    Ok(match field.kind {
        Kind::Num => BoaValue::from(init_number(opts, field.name, ctx, field.num_default)),
        Kind::Str | Kind::WritableStr => js_str(&init_string(opts, field.name, ctx, "")),
        Kind::Bool => js_bool(init_bool(opts, field.name, ctx)),
        Kind::AnyNull => match opts.get(JsString::from(field.name), ctx) {
            Ok(v) if !v.is_undefined() => v,
            _ => BoaValue::null(),
        },
        Kind::NodeNull => match opts.get(JsString::from(field.name), ctx) {
            Ok(v) => match value_to_node(&v) {
                Some(node) => BoaValue::from(wrap_node(&node, ctx, state)),
                None => BoaValue::null(),
            },
            Err(_) => BoaValue::null(),
        },
        Kind::FormDataNew => match opts.get(JsString::from(field.name), ctx) {
            Ok(v) if !v.is_undefined() && !v.is_null() => v,
            _ => BoaValue::from(crate::form_data::make_form_data_object(
                Rc::new(RefCell::new(Vec::new())),
                ctx,
                state,
            )?),
        },
    })
}

fn build_proto(
    class: &'static Class,
    parent_proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(parent_proto.clone()), ());
    if class.name == "UIEvent" {
        // detail / view / sourceCapabilities read own props;
        // `which` derives when no own value was stored.
        for name in ["detail", "view", "sourceCapabilities"] {
            let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, ctx| {
                let _ = this_event_state(this)?;
                let Some(obj) = this.as_object() else {
                    return Err(type_error("getter called on a non-object"));
                };
                let v = obj
                    .get(JsString::from(format!("__{name}")), ctx)
                    .unwrap_or(BoaValue::undefined());
                if v.is_undefined() {
                    return Ok(if name == "detail" {
                        BoaValue::from(0.0)
                    } else {
                        BoaValue::null()
                    });
                }
                Ok(v)
            });
            define_accessor(&proto, name, Some(get), None, ctx)?;
        }
        let get = native_fn(ctx, "get which", 0, state, |this, _args, _state, ctx| {
            let event_state = this_event_state(this)?;
            if let Some(obj) = this.as_object() {
                if let Ok(v) = obj.get(JsString::from("__which"), ctx) {
                    if !v.is_undefined() {
                        return Ok(v);
                    }
                }
            }
            let b = event_state.borrow();
            let value = if b.keyboard_key_code != 0 {
                b.keyboard_key_code as f64
            } else if matches!(
                b.event_type.as_str(),
                "mousedown" | "mouseup" | "click" | "contextmenu" | "auxclick"
            ) {
                (b.mouse_button + 1) as f64
            } else {
                0.0
            };
            Ok(BoaValue::from(value))
        });
        define_accessor(&proto, "which", Some(get), None, ctx)?;
        return Ok(proto);
    }
    for field in class.fields {
        let name = field.name;
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, ctx| {
            let _ = this_event_state(this)?;
            let Some(obj) = this.as_object() else {
                return Err(type_error("getter called on a non-object"));
            };
            Ok(obj
                .get(JsString::from(format!("__{name}")), ctx)
                .unwrap_or(BoaValue::undefined()))
        });
        let set = if field.kind == Kind::WritableStr {
            Some(native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, _state, ctx| {
                let _ = this_event_state(this)?;
                let Some(obj) = this.as_object() else {
                    return Err(type_error("setter called on a non-object"));
                };
                let value = arg_string(args, 0, ctx)?;
                let _ = obj.set(
                    JsString::from(format!("__{name}")),
                    js_str(&value),
                    false,
                    ctx,
                );
                Ok(BoaValue::undefined())
            }))
        } else {
            None
        };
        define_accessor(&proto, name, Some(get), set, ctx)?;
    }
    if class.name == "PointerEvent" {
        for name in ["getCoalescedEvents", "getPredictedEvents"] {
            set_method(&proto, ctx, state, name, 0, |this, _args, _state, ctx| {
                let _ = this_event_state(this)?;
                Ok(BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx)))
            });
        }
    }
    if class.name == "WheelEvent" {
        for (name, value) in [
            ("DOM_DELTA_PIXEL", 0.0),
            ("DOM_DELTA_LINE", 1.0),
            ("DOM_DELTA_PAGE", 2.0),
        ] {
            let _ = define_data(&proto, name, BoaValue::from(value), false, true, false, ctx);
        }
    }
    Ok(proto)
}

fn build_ctor(
    class: &'static Class,
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let name = class.name;
    let native = make_native(state, move |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(format!("{name} constructor requires 'new'")));
        }
        if args.is_empty() {
            return Err(type_error(format!(
                "{name} constructor requires a type argument"
            )));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let opts = args.get(1).and_then(|v| v.as_object());
        let mut event_state = EventState::new(event_type, bubbles, cancelable, composed);
        if class.parent == Parent::Mouse {
            if let Some(opts) = &opts {
                fill_mouse(&mut event_state, opts, ctx);
            }
        }
        let event_state = Rc::new(RefCell::new(event_state));
        let proto = get_from_refs(state, &refs_key(name), ctx)
            .and_then(|v| v.as_object())
            .ok_or_else(|| type_error(format!("{name} prototype not installed")))?;
        let obj = wrap_event_with_proto(event_state, &proto, ctx);
        // UIEventInit members for the UI family (and UIEvent
        // itself): detail / view. Mouse-family detail lives
        // in EventState (the MouseEvent accessor shadows).
        if class.parent != Parent::Event || class.name == "UIEvent" {
            let detail = opts
                .as_ref()
                .map(|o| init_number(o, "detail", ctx, 0.0))
                .unwrap_or(0.0);
            let _ = define_data(&obj, "__detail", BoaValue::from(detail), true, false, true, ctx);
            let view = match opts.as_ref().and_then(|o| o.get(JsString::from("view"), ctx).ok()) {
                Some(v) if !v.is_undefined() => v,
                _ => BoaValue::null(),
            };
            let _ = define_data(&obj, "__view", view, true, false, true, ctx);
        }
        for field in class.fields {
            let value = field_value(field, opts.as_ref(), ctx, state)?;
            let _ = define_data(
                &obj,
                &format!("__{}", field.name),
                value,
                true,
                false,
                true,
                ctx,
            );
        }
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        if name == "WheelEvent" {
            for (cname, value) in [
                ("DOM_DELTA_PIXEL", 0.0),
                ("DOM_DELTA_LINE", 1.0),
                ("DOM_DELTA_PAGE", 2.0),
            ] {
                let _ = define_data(&ctor_obj, cname, BoaValue::from(value), false, true, false, ctx);
            }
        }
    }
    Ok(ctor)
}

/// Install the M235 event constructors on the global object.
/// Called from `install_globals` after the TouchEvent
/// install (the mouse/keyboard/input/touch protos must
/// exist for the UIEvent reparenting).
pub(crate) fn install_event_ctors(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let event_proto = get_from_refs(state, "__event_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| JsError::new("event ctors install: no __event_proto"))?;
    let mouse_proto = get_from_refs(state, "__mouse_event_proto", ctx)
        .and_then(|v| v.as_object())
        .ok_or_else(|| JsError::new("event ctors install: no __mouse_event_proto"))?;

    // UIEvent first: it is the parent of the UI family and
    // the new parent of the pre-existing UI subclasses.
    let ui_class = &CLASSES[0];
    let ui_proto = build_proto(ui_class, &event_proto, ctx, state)?;
    store_in_refs(state, &refs_key("UIEvent"), BoaValue::from(ui_proto.clone()), ctx);
    let ui_ctor = build_ctor(ui_class, &ui_proto, ctx, state)?;
    global
        .set(js_string!("UIEvent"), ui_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    for key in [
        "__mouse_event_proto",
        "__keyboard_event_proto",
        "__input_event_proto",
        "__touch_event_proto",
    ] {
        if let Some(proto) = get_from_refs(state, key, ctx).and_then(|v| v.as_object()) {
            proto.set_prototype(Some(ui_proto.clone()));
        }
    }

    for class in &CLASSES[1..] {
        let parent_proto = match class.parent {
            Parent::Event => event_proto.clone(),
            Parent::Ui => ui_proto.clone(),
            Parent::Mouse => mouse_proto.clone(),
        };
        let proto = build_proto(class, &parent_proto, ctx, state)?;
        store_in_refs(state, &refs_key(class.name), BoaValue::from(proto.clone()), ctx);
        let ctor = build_ctor(class, &proto, ctx, state)?;
        global
            .set(JsString::from(class.name), ctor, false, ctx)
            .map_err(|e| boa_error_to_js(&e, None))?;
    }
    install_legacy_init(ctx, state, &event_proto, &ui_proto, &mouse_proto)?;
    Ok(())
}

/// M248: legacy init* family (audit M246: createEvent
/// products had no initEvent/initMouseEvent). Spec shape:
/// re-initialize type/bubbles/cancelable (+ family fields),
/// no-op while dispatching. Installed on the family protos
/// so constructor-made events carry them too (Chrome does).
fn legacy_base(
    this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<Rc<RefCell<EventState>>, BoaError> {
    let event_state = this_event_state(this)?;
    if event_state.borrow().dispatching {
        return Ok(event_state);
    }
    let ty = arg_string(args, 0, ctx)?;
    let bubbles = args.get(1).is_some_and(|v| v.to_boolean());
    let cancelable = args.get(2).is_some_and(|v| v.to_boolean());
    {
        let mut b = event_state.borrow_mut();
        b.event_type = ty;
        b.bubbles = bubbles;
        b.cancelable = cancelable;
        b.composed = false;
        b.default_prevented = false;
        b.propagation_stopped = false;
        b.immediate_propagation_stopped = false;
    }
    Ok(event_state)
}

fn set_own(this: &BoaValue, name: &str, value: BoaValue, ctx: &mut Context) {
    if let Some(obj) = this.as_object() {
        let _ = define_data(&obj, name, value, true, false, true, ctx);
    }
}

fn install_legacy_init(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
    ui_proto: &JsObject,
    mouse_proto: &JsObject,
) -> Result<(), JsError> {
    set_method(event_proto, ctx, state, "initEvent", 3, |this, args, _state, ctx| {
        legacy_base(this, args, ctx)?;
        Ok(BoaValue::undefined())
    });
    // initUIEvent(type, bubbles, cancelable, view, detail)
    set_method(ui_proto, ctx, state, "initUIEvent", 5, |this, args, _state, ctx| {
        let event_state = legacy_base(this, args, ctx)?;
        if !event_state.borrow().dispatching {
            let view = match args.get(3) {
                Some(v) if !v.is_undefined() => v.clone(),
                _ => BoaValue::null(),
            };
            set_own(this, "__view", view, ctx);
            let detail = args
                .get(4)
                .and_then(|v| v.to_number(ctx).ok())
                .unwrap_or(0.0);
            set_own(this, "__detail", BoaValue::from(detail), ctx);
            event_state.borrow_mut().mouse_detail = detail;
        }
        Ok(BoaValue::undefined())
    });
    // initMouseEvent(type, bubbles, cancelable, view, detail,
    // screenX, screenY, clientX, clientY, ctrl, alt, shift,
    // meta, button, relatedTarget)
    set_method(mouse_proto, ctx, state, "initMouseEvent", 15, |this, args, _state, ctx| {
        let event_state = legacy_base(this, args, ctx)?;
        if !event_state.borrow().dispatching {
            let view = match args.get(3) {
                Some(v) if !v.is_undefined() => v.clone(),
                _ => BoaValue::null(),
            };
            set_own(this, "__view", view, ctx);
            let num = |i: usize, ctx: &mut Context| {
                args.get(i).and_then(|v| v.to_number(ctx).ok()).unwrap_or(0.0)
            };
            let flag = |i: usize| args.get(i).is_some_and(|v| v.to_boolean());
            let mut b = event_state.borrow_mut();
            b.mouse_detail = num(4, ctx);
            b.mouse_screen_x = num(5, ctx);
            b.mouse_screen_y = num(6, ctx);
            b.mouse_client_x = num(7, ctx);
            b.mouse_client_y = num(8, ctx);
            b.mouse_ctrl = flag(9);
            b.mouse_alt = flag(10);
            b.mouse_shift = flag(11);
            b.mouse_meta = flag(12);
            b.mouse_button = num(13, ctx) as i32;
            b.mouse_related_target = args.get(14).and_then(value_to_node);
        }
        Ok(BoaValue::undefined())
    });
    // initCustomEvent(type, bubbles, cancelable, detail)
    if let Some(proto) = get_from_refs(state, "__custom_event_proto", ctx)
        .and_then(|v| v.as_object())
    {
        set_method(&proto, ctx, state, "initCustomEvent", 4, |this, args, _state, ctx| {
            let event_state = legacy_base(this, args, ctx)?;
            if !event_state.borrow().dispatching {
                let detail = args.get(3).cloned().unwrap_or(BoaValue::null());
                set_own(this, "__detail", detail, ctx);
            }
            Ok(BoaValue::undefined())
        });
    }
    // initKeyboardEvent(type, bubbles, cancelable, view,
    // key, location, modifiersList, repeat) — legacy shape.
    if let Some(proto) = get_from_refs(state, "__keyboard_event_proto", ctx)
        .and_then(|v| v.as_object())
    {
        set_method(&proto, ctx, state, "initKeyboardEvent", 8, |this, args, _state, ctx| {
            let event_state = legacy_base(this, args, ctx)?;
            if !event_state.borrow().dispatching {
                let view = match args.get(3) {
                    Some(v) if !v.is_undefined() => v.clone(),
                    _ => BoaValue::null(),
                };
                set_own(this, "__view", view, ctx);
                let key = args
                    .get(4)
                    .map(|v| v.to_string(ctx).map(|s| s.to_std_string_lossy()))
                    .transpose()?
                    .unwrap_or_default();
                let location = args
                    .get(5)
                    .and_then(|v| v.to_number(ctx).ok())
                    .unwrap_or(0.0);
                let modifiers = args
                    .get(6)
                    .map(|v| v.to_string(ctx).map(|s| s.to_std_string_lossy()))
                    .transpose()?
                    .unwrap_or_default();
                let mut b = event_state.borrow_mut();
                b.keyboard_key = key;
                b.keyboard_location = location as i32;
                b.keyboard_ctrl = modifiers.split_whitespace().any(|m| m == "Control");
                b.keyboard_alt = modifiers.split_whitespace().any(|m| m == "Alt");
                b.keyboard_shift = modifiers.split_whitespace().any(|m| m == "Shift");
                b.keyboard_meta = modifiers.split_whitespace().any(|m| m == "Meta");
                b.keyboard_repeat = args.get(7).is_some_and(|v| v.to_boolean());
            }
            Ok(BoaValue::undefined())
        });
    }
    // initCompositionEvent(type, bubbles, cancelable, view, data)
    if let Some(proto) = get_from_refs(state, &refs_key("CompositionEvent"), ctx)
        .and_then(|v| v.as_object())
    {
        set_method(&proto, ctx, state, "initCompositionEvent", 5, |this, args, _state, ctx| {
            let event_state = legacy_base(this, args, ctx)?;
            if !event_state.borrow().dispatching {
                let view = match args.get(3) {
                    Some(v) if !v.is_undefined() => v.clone(),
                    _ => BoaValue::null(),
                };
                set_own(this, "__view", view, ctx);
                let data = args
                    .get(4)
                    .map(|v| v.to_string(ctx).map(|s| s.to_std_string_lossy()))
                    .transpose()?
                    .unwrap_or_default();
                set_own(this, "__data", js_str(&data), ctx);
            }
            Ok(BoaValue::undefined())
        });
    }
    let _ = throw_dom_exception;
    Ok(())
}
