//! M242: declarative per-realm interface registry.
//!
//! One table drives the observable WebIDL interface shape for
//! the interfaces Veyra exposes: name → parent interface →
//! constructibility. The registry is a design choice (the
//! Servo/Blink shape), not a spec mandate — the spec mandates
//! the observable behavior: interface object + prototype
//! object, both parent chains, `prototype` descriptor
//! (writable:false, enumerable:false, configurable:false),
//! `prototype.constructor`, `@@toStringTag`, illegal-
//! constructor `TypeError`, and the global descriptor
//! (writable:true, enumerable:false, configurable:true).
//!
//! Migration, not greenfield: the ad hoc foundations that
//! already worked (`build_abstract_constructor`,
//! `HTML_ELEMENT_TABLE`, the refs map, the toStringTag sweep)
//! now route through this table. Constructors built before
//! their parent interface object lands on the global get
//! their interface-object chain + global descriptor from
//! `wire_interface_chains`, run at the end of
//! `install_globals` / `install_worker_globals` (before any
//! page/worker code runs). Interfaces absent from a realm
//! (worker scope has no DOM) are skipped — absent stays
//! absent, nothing is faked into existence by the sweep.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::object::builtins::JsFunction;
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::{Context, JsObject, JsValue as BoaValue};

use crate::bindings::{cached_js_string, define_data, set_to_string_tag, type_error};
use crate::runtime::{HostState, JsError};

/// How `new X()` / `X()` behaves for one interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Constructibility {
    /// No constructor operation in the IDL: both `new X()`
    /// and a plain `X()` throw `TypeError("Illegal
    /// constructor")`.
    Illegal,
    /// A real constructor operation exists.
    Constructible,
    /// `[HTMLConstructor]`: throws outside a custom-element
    /// `super()` call. Veyra has no customElements yet, so
    /// every call throws — the same observable shape as
    /// `Illegal` today, kept distinct in the table so the
    /// customElements milestone has the right seam.
    HtmlConstructor,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct InterfaceDef {
    pub name: &'static str,
    pub parent: Option<&'static str>,
    pub constructibility: Constructibility,
}

const fn illegal(name: &'static str, parent: Option<&'static str>) -> InterfaceDef {
    InterfaceDef {
        name,
        parent,
        constructibility: Constructibility::Illegal,
    }
}

const fn constructible(name: &'static str, parent: Option<&'static str>) -> InterfaceDef {
    InterfaceDef {
        name,
        parent,
        constructibility: Constructibility::Constructible,
    }
}

/// The core table: DOM node family, collections, CSSOM
/// declaration family, IndexedDB family, and the event root.
/// `HTML*Element` interfaces are derived by `parent_of`
/// (parent `HTMLElement`, media elements through
/// `HTMLMediaElement`) so `HTML_ELEMENT_TABLE` stays the one
/// tag table; every other interface Veyra installs ad hoc
/// (observers, Blob, …) keeps its existing construction and
/// is not claimed by this registry.
pub(crate) const INTERFACES: &[InterfaceDef] = &[
    constructible("EventTarget", None),
    illegal("Node", Some("EventTarget")),
    illegal("Element", Some("Node")),
    // M251: HTMLElement is [HTMLConstructor] — super() during
    // custom-element construction returns the element.
    InterfaceDef {
        name: "HTMLElement",
        parent: Some("Element"),
        constructibility: Constructibility::HtmlConstructor,
    },
    illegal("CustomElementRegistry", None),
    illegal("SVGElement", Some("Element")),
    illegal("CharacterData", Some("Node")),
    constructible("Text", Some("CharacterData")),
    constructible("Comment", Some("CharacterData")),
    // M243: CDATASection extends Text, ProcessingInstruction
    // extends CharacterData; neither has a constructor
    // operation (illegal), DOMParser/XMLSerializer are
    // constructible with no parent interface.
    illegal("CDATASection", Some("Text")),
    illegal("ProcessingInstruction", Some("CharacterData")),
    constructible("DOMParser", None),
    constructible("XMLSerializer", None),
    illegal("Attr", Some("Node")),
    illegal("DocumentType", Some("Node")),
    constructible("Document", Some("Node")),
    illegal("HTMLDocument", Some("Document")),
    constructible("DocumentFragment", Some("Node")),
    illegal("ShadowRoot", Some("DocumentFragment")),
    illegal("DOMTokenList", None),
    illegal("NamedNodeMap", None),
    illegal("DOMStringMap", None),
    illegal("NodeList", None),
    illegal("HTMLCollection", None),
    illegal("HTMLFormControlsCollection", Some("HTMLCollection")),
    illegal("RadioNodeList", Some("NodeList")),
    illegal("CSSStyleDeclaration", None),
    illegal("CSSStyleProperties", Some("CSSStyleDeclaration")),
    illegal("StyleSheet", None),
    constructible("CSSStyleSheet", Some("StyleSheet")),
    illegal("IDBFactory", None),
    illegal("IDBRequest", Some("EventTarget")),
    illegal("IDBOpenDBRequest", Some("IDBRequest")),
    illegal("IDBDatabase", Some("EventTarget")),
    illegal("IDBTransaction", Some("EventTarget")),
    illegal("IDBObjectStore", None),
    illegal("IDBIndex", None),
    illegal("IDBCursor", None),
    illegal("IDBCursorWithValue", Some("IDBCursor")),
    illegal("IDBKeyRange", None),
    constructible("IDBVersionChangeEvent", Some("Event")),
    constructible("Event", None),
    constructible("CustomEvent", Some("Event")),
    constructible("ErrorEvent", Some("Event")),
    constructible("MessageEvent", Some("Event")),
    // Event subclasses (M235 family; the M242 sweep wires
    // their constructor chains so phase constants inherit).
    constructible("UIEvent", Some("Event")),
    constructible("MouseEvent", Some("UIEvent")),
    constructible("KeyboardEvent", Some("UIEvent")),
    constructible("InputEvent", Some("UIEvent")),
    constructible("TouchEvent", Some("UIEvent")),
    constructible("PointerEvent", Some("MouseEvent")),
    constructible("WheelEvent", Some("MouseEvent")),
    constructible("DragEvent", Some("MouseEvent")),
    constructible("FocusEvent", Some("UIEvent")),
    constructible("CompositionEvent", Some("UIEvent")),
    constructible("ClipboardEvent", Some("Event")),
    constructible("HashChangeEvent", Some("Event")),
    constructible("PopStateEvent", Some("Event")),
    constructible("StorageEvent", Some("Event")),
    constructible("CloseEvent", Some("Event")),
    constructible("AnimationEvent", Some("Event")),
    constructible("TransitionEvent", Some("Event")),
    constructible("BeforeUnloadEvent", Some("Event")),
    constructible("SubmitEvent", Some("Event")),
    constructible("FormDataEvent", Some("Event")),
    constructible("ToggleEvent", Some("Event")),
    constructible("PageTransitionEvent", Some("Event")),
    constructible("ProgressEvent", Some("Event")),
    // M246 Document/Element batch interfaces.
    illegal("DOMImplementation", None),
    illegal("FontFaceSet", Some("EventTarget")),
    constructible("FontFace", None),
    illegal("NodeIterator", None),
    // M248 audit small-fix batch interfaces.
    illegal("Storage", None),
    illegal("TreeWalker", None),
    illegal("CaretPosition", None),
    // M250 geolocation interfaces.
    illegal("Geolocation", None),
    illegal("GeolocationPosition", None),
    illegal("GeolocationCoordinates", None),
    illegal("GeolocationPositionError", None),
    // M258 WAAPI interfaces.
    constructible("Animation", Some("EventTarget")),
    illegal("AnimationEffect", None),
    constructible("KeyframeEffect", Some("AnimationEffect")),
    illegal("AnimationTimeline", Some("EventTarget")),
    illegal("DocumentTimeline", Some("AnimationTimeline")),
    constructible("AnimationPlaybackEvent", Some("Event")),
    // M265 CSS Animations/Transitions interfaces.
    illegal("CSSAnimation", Some("Animation")),
    illegal("CSSTransition", Some("Animation")),
    // M259 PerformanceObserver interfaces.
    constructible("PerformanceObserver", None),
    illegal("PerformanceObserverEntryList", None),
    illegal("PerformanceEntry", None),
    illegal("PerformanceMark", Some("PerformanceEntry")),
    illegal("PerformanceMeasure", Some("PerformanceEntry")),
    illegal("PerformanceNavigationTiming", Some("PerformanceEntry")),
    illegal("PerformanceResourceTiming", Some("PerformanceEntry")),
    // M261 Cache Storage interfaces.
    illegal("Cache", None),
    illegal("CacheStorage", None),
];

pub(crate) fn interface_def(name: &str) -> Option<&'static InterfaceDef> {
    INTERFACES.iter().find(|def| def.name == name)
}

/// Parent interface name: the table first, then the
/// `HTML*Element` derivation (`HTMLVideoElement` /
/// `HTMLAudioElement` through `HTMLMediaElement`, every
/// other `HTML*Element` through `HTMLElement`).
pub(crate) fn parent_of(name: &str) -> Option<&'static str> {
    if let Some(def) = interface_def(name) {
        return def.parent;
    }
    match name {
        "HTMLMediaElement" => Some("HTMLElement"),
        "HTMLVideoElement" | "HTMLAudioElement" => Some("HTMLMediaElement"),
        _ if name.starts_with("HTML") && name.ends_with("Element") => Some("HTMLElement"),
        _ => None,
    }
}

pub(crate) fn constructibility_of(name: &str) -> Option<Constructibility> {
    if let Some(def) = interface_def(name) {
        return Some(def.constructibility);
    }
    if name.starts_with("HTML") && name.ends_with("Element") {
        return Some(Constructibility::HtmlConstructor);
    }
    None
}

/// Wire one interface object to its prototype object per
/// WebIDL: `ctor.prototype` is the proto object itself with
/// a non-writable, non-enumerable, non-configurable
/// descriptor; `proto.constructor === ctor` (writable,
/// non-enumerable, configurable); `@@toStringTag` on the
/// proto reads the interface name; the interface object's
/// own prototype is the parent interface object when that
/// parent is already on the global (otherwise
/// `wire_interface_chains` finishes the chain at the end of
/// install, before page code runs).
pub(crate) fn wire_interface(
    ctx: &mut Context,
    name: &str,
    proto: &JsObject,
    ctor: &JsObject,
) -> Result<(), JsError> {
    define_data(
        ctor,
        "prototype",
        BoaValue::from(proto.clone()),
        false,
        false,
        false,
        ctx,
    )?;
    define_data(
        proto,
        "constructor",
        BoaValue::from(ctor.clone()),
        true,
        false,
        true,
        ctx,
    )?;
    set_to_string_tag(proto, name, ctx);
    if let Some(parent) = parent_of(name) {
        if let Some(parent_ctor) = ctx
            .global_object()
            .get(cached_js_string(parent), ctx)
            .ok()
            .and_then(|v| v.as_object())
        {
            ctor.set_prototype(Some(parent_ctor));
        }
    }
    Ok(())
}

/// Build an illegal-constructor interface object over
/// `proto` (the migrated `build_abstract_constructor`
/// shape): `new X()` and a plain `X()` both throw
/// `TypeError("Illegal constructor")`.
pub(crate) fn build_illegal_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    proto: &JsObject,
) -> Result<JsFunction, JsError> {
    debug_assert!(
        !matches!(
            constructibility_of(name),
            Some(Constructibility::Constructible)
        ),
        "{name} is constructible in the registry table"
    );
    // M244: stateless fn pointer — no closure allocation per
    // illegal constructor (~90 per realm incl. HTML*Element).
    let _ = state;
    let native = boa_engine::NativeFunction::from_fn_ptr(|_this, _args, _ctx| {
        Err(type_error("Illegal constructor"))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        wire_interface(ctx, name, proto, &ctor_obj)?;
    }
    Ok(ctor)
}

/// Define an interface object on the global with the WebIDL
/// global descriptor (writable, non-enumerable,
/// configurable).
pub(crate) fn define_interface_global(
    ctx: &mut Context,
    name: &str,
    ctor: BoaValue,
) -> Result<(), JsError> {
    let global = ctx.global_object();
    define_data(&global, name, ctor, true, false, true, ctx)
}

/// End-of-install sweep: for every registry interface (and
/// every `HTML*Element`) present on this realm's global,
/// finish the interface-object parent chain and normalize
/// the global descriptor. Constructors installed ad hoc
/// before their parent existed (the common case in
/// `install_globals`) get `Object.getPrototypeOf(X) ===
/// Parent` here. Absent names are skipped, so one sweep
/// serves the window and worker realms.
pub(crate) fn wire_interface_chains(ctx: &mut Context, extra_names: &[&str]) {
    let global = ctx.global_object();
    // M244: iterate the table + caller-supplied HTML*Element
    // names directly; the old shape materialized every global
    // own key and linear-scanned a Vec<String> per key.
    let names = INTERFACES
        .iter()
        .map(|def| def.name)
        .chain(
            extra_names
                .iter()
                .copied()
                .filter(|name| interface_def(name).is_none()),
        );
    for name in names {
        let Some(ctor) = global
            .get(cached_js_string(name), ctx)
            .ok()
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        // Only functions are interface objects (a same-named
        // data property a page could not have set yet — this
        // runs before page code — would be a host bug; skip
        // rather than mangle it).
        if JsFunction::from_object(ctor.clone()).is_none() {
            continue;
        }
        // Normalize the `prototype` descriptor for ctors
        // built ad hoc (Event family, DocumentFragment,
        // CSSStyleSheet): writable:false, enumerable:false,
        // configurable:false, value = the proto object.
        if let Some(proto) = ctor
            .get(cached_js_string("prototype"), ctx)
            .ok()
            .and_then(|v| v.as_object())
        {
            let _ = define_data(
                &ctor,
                "prototype",
                BoaValue::from(proto.clone()),
                false,
                false,
                false,
                ctx,
            );
            let _ = define_data(
                &proto,
                "constructor",
                BoaValue::from(ctor.clone()),
                true,
                false,
                true,
                ctx,
            );
        }
        if let Some(parent) = parent_of(name) {
            if let Some(parent_ctor) = global
                .get(cached_js_string(parent), ctx)
                .ok()
                .and_then(|v| v.as_object())
            {
                ctor.set_prototype(Some(parent_ctor));
            }
        }
        // Normalize the global descriptor (installs that used
        // plain `global.set` left it enumerable).
        let _ = define_data(
            &global,
            name,
            BoaValue::from(ctor),
            true,
            false,
            true,
            ctx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_parents_resolve_and_terminate() {
        for def in INTERFACES {
            let mut cur = def.name;
            let mut hops = 0;
            while let Some(parent) = parent_of(cur) {
                hops += 1;
                assert!(hops < 16, "parent cycle at {}", def.name);
                cur = parent;
            }
        }
    }

    #[test]
    fn constructibility_matches_spec_table() {
        // Constructible per DOM/IndexedDB IDL.
        for name in [
            "EventTarget",
            "Text",
            "Comment",
            "Document",
            "DocumentFragment",
            "IDBVersionChangeEvent",
        ] {
            assert_eq!(
                constructibility_of(name),
                Some(Constructibility::Constructible),
                "{name}"
            );
        }
        // Illegal: no constructor operation in the IDL.
        for name in [
            "Node",
            "Element",
            "CustomElementRegistry",
            "CharacterData",
            "Attr",
            "DocumentType",
            "ShadowRoot",
            "HTMLDocument",
            "DOMTokenList",
            "NamedNodeMap",
            "CSSStyleDeclaration",
            "CSSStyleProperties",
            "IDBFactory",
            "IDBRequest",
            "IDBOpenDBRequest",
            "IDBDatabase",
            "IDBTransaction",
            "IDBObjectStore",
            "IDBIndex",
            "IDBCursor",
            "IDBCursorWithValue",
            "IDBKeyRange",
        ] {
            assert_eq!(
                constructibility_of(name),
                Some(Constructibility::Illegal),
                "{name}"
            );
        }
        assert_eq!(
            constructibility_of("HTMLInputElement"),
            Some(Constructibility::HtmlConstructor)
        );
        // M251: HTMLElement is [HTMLConstructor] for
        // custom-element super().
        assert_eq!(
            constructibility_of("HTMLElement"),
            Some(Constructibility::HtmlConstructor)
        );
        assert_eq!(
            constructibility_of("DOMParser"),
            Some(Constructibility::Constructible)
        );
        assert_eq!(
            constructibility_of("CDATASection"),
            Some(Constructibility::Illegal)
        );
        assert_eq!(
            constructibility_of("ProcessingInstruction"),
            Some(Constructibility::Illegal)
        );
    }

    #[test]
    fn chains_match_idl() {
        assert_eq!(parent_of("Node"), Some("EventTarget"));
        assert_eq!(parent_of("Text"), Some("CharacterData"));
        assert_eq!(parent_of("CDATASection"), Some("Text"));
        assert_eq!(parent_of("ProcessingInstruction"), Some("CharacterData"));
        assert_eq!(parent_of("DOMParser"), None);
        assert_eq!(parent_of("ShadowRoot"), Some("DocumentFragment"));
        assert_eq!(parent_of("HTMLDocument"), Some("Document"));
        assert_eq!(parent_of("CSSStyleProperties"), Some("CSSStyleDeclaration"));
        assert_eq!(parent_of("IDBOpenDBRequest"), Some("IDBRequest"));
        assert_eq!(parent_of("IDBCursorWithValue"), Some("IDBCursor"));
        assert_eq!(parent_of("HTMLVideoElement"), Some("HTMLMediaElement"));
        assert_eq!(parent_of("HTMLInputElement"), Some("HTMLElement"));
        assert_eq!(parent_of("EventTarget"), None);
    }
}
