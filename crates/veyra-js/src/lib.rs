//! `veyra-js` — JavaScript runtime (Boa 0.22) + minimal DOM bindings
//! for Veyra Core (Milestones 7–8).
//!
//! What JS can see is fixed in `bindings.rs`: `window` (the global
//! object) with `document`, `console`, `setTimeout`/`setInterval`/
//! `clearTimeout`/`clearInterval`, `queueMicrotask`, a read-only
//! `location.href`, `fetch` (same-origin `GET` only, M8), the
//! minimal `URL` constructor (M8), `MutationObserver` (M23), and
//! `localStorage`/`sessionStorage` (M49), `indexedDB` (M51),
//! `XMLHttpRequest` (M81, async only), `WebSocket` (M82, Tier 1
//! async client). What JS can NOT see is equally
//! deliberate: no `alert`, `history`, and no
//! `fs`/`process`/`require`/`Buffer` or any host-OS access — pages
//! calling those names get a `ReferenceError`, never a fake success.
//!
//! ## GC safety (read before touching `bindings.rs`)
//!
//! Boa's GC collects automatically when allocated bytes exceed a
//! threshold, and it does NOT trace the bodies of native-function
//! closures (`NativeFunction::from_closure` is `unsafe` for exactly
//! this reason). The design rule for this crate is therefore:
//!
//! * Native closures capture ONLY `Rc<RefCell<HostState>>` — plain
//!   Rust data with no GC-managed pointer. The single choke point is
//!   `bindings::make_native`; every native function in the crate goes
//!   through it.
//! * Every JS object the host must keep (DOM wrappers, timer and
//!   listener callbacks, prototypes) lives as a property of the
//!   `__veyra_refs` object, which is itself a non-enumerable,
//!   non-writable, non-configurable property of the global object —
//!   i.e. reachable from the GC's own roots. Rust keeps only numeric
//!   ref ids (`u64`) for those objects, never `JsValue`s.
//! * `NodeData`/`EventData` (the `NativeObject` payloads) hold only
//!   `NodeRef`s and plain Rust data, so their empty `Trace` impls are
//!   sound.
//!
//! A hostile page can still read `__veyra_refs` via
//! `Object.getOwnPropertyNames` and poke at its properties (it cannot
//! reassign or delete the property itself). That only lets a page
//! break its OWN wrappers — a hardening note for later, not a host
//! escape: nothing in the refs object reaches outside the JS heap.
//!
//! ## Honesty note (engine seam)
//!
//! `JsRuntime` (eval / jobs / console) is the seam for a future
//! engine swap. The DOM bindings are implemented against
//! `BoaRuntime` concretely — a fully engine-agnostic binding layer
//! would need an object-handle abstraction over every DOM
//! projection, which M7 does not build. A future QuickJS swap
//! replaces the runtime + bindings together; the trait is the seam,
//! not a claim that bindings are engine-independent today.

#[cfg(feature = "js")]
mod bindings;
/// M251: autonomous custom elements Tier 1.
#[cfg(feature = "js")]
mod custom_elements;
/// M242: declarative per-realm interface registry (name →
/// parent → constructibility) driving interface/prototype
/// wiring for the DOM/CSSOM/IDB families.
#[cfg(feature = "js")]
mod interface_registry;
/// M242: real Attr + live NamedNodeMap.
#[cfg(feature = "js")]
mod attr_bindings;
/// M243: DOMParser (1b) over the HTML + XML-subset parsers.
#[cfg(feature = "js")]
mod dom_parser_bindings;
/// CORS Tier 1 (M138): safelist predicates, the §4.10 CORS
/// check, preflight build/validate, the §4.9 preflight cache,
/// and response-header filtering — pure functions + one cache
/// type, no Boa, no network. `bindings.rs` calls into it.
#[cfg(feature = "js")]
mod cors;
#[cfg(feature = "js")]
mod events;
mod executor;
/// `Headers` (M166): ungated like `inner_text` — the pure
/// header-list core (normalize / validate / sorted storage /
/// sort-and-combine) is Boa-free and its unit tests run in the
/// stub battery too (M166 §5 pins stub +9); only the Boa
/// surface inside (wrapper, prototype, constructor, iterators)
/// is `#[cfg(feature = "js")]`.
mod headers;
/// Ungated in M53 (was js-gated like `bindings`): the algorithm
/// is Boa-free, and the engine now calls it directly for the
/// BiDi innerText locator — the second caller, in both builds.
mod inner_text;
/// XPath 1.0 evaluation (M103): Boa-free like `inner_text` — the
/// engine calls it directly for the BiDi xpath locator as well as
/// the `document.evaluate` binding, so it is ungated in both builds.
/// The JS-facing `XPathResult` object itself lives in
/// `xpath_bindings` (js-gated, below).
pub mod xpath;
/// XPath 1.0 evaluation (M103): Boa-only — the JS-facing
/// `document.evaluate` + `XPathResult` binding over the `xpath`
/// core.
#[cfg(feature = "js")]
mod xpath_bindings;
/// Form submission (M66): Boa-only, gated like `bindings` —
/// the only callers live in the Boa bindings and the runtime's
/// dispatch paths. The `SubmitAction` struct itself lives in
/// `runtime.rs` (ungated, like `HistoryAction`) so the stub
/// build keeps `take_submit_actions`.
#[cfg(feature = "js")]
mod form;
mod loader;
pub mod import_map;
/// `Range` (M54): Boa-only, gated like `bindings` — the only
/// callers live in the Boa bindings.
#[cfg(feature = "js")]
mod range;
/// `DOMRect` / `DOMRectReadOnly` (M58): Boa-only, gated like
/// `bindings`.
#[cfg(feature = "js")]
mod domrect;
/// `Selection` (M58): Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod selection;
/// `TreeWalker` / `NodeFilter` (M58): Boa-only, gated like
/// `bindings`.
#[cfg(feature = "js")]
mod treewalker;
// Gated like `bindings`: the only callers of the registry live in
// the Boa bindings, so an ungated module would be dead code in the
// stub build (and warn). The module itself stays Boa-free.
#[cfg(feature = "js")]
mod observer;
/// `IntersectionObserver` (M67): minimal, initial-entry-only —
/// the registry is Boa-free like `observer`'s, the constructor
/// and entry computation live here too (the Boa half is small
/// enough to stay in one module, unlike `MutationObserver`'s
/// split across `bindings.rs`).
#[cfg(feature = "js")]
mod intersection;
/// `ResizeObserver` Tier 1 (M198): registry + constructor +
/// tick delivery in one module (the `intersection` precedent).
#[cfg(feature = "js")]
mod resize;
/// IndexedDB (M51): pure Rust, ungated — the store types are used
/// by the engine seam in both builds; only the bindings are Boa.
mod indexed_db;
/// IndexedDB bindings (M51): Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod indexed_db_bindings;
/// `XMLHttpRequest` (M81): Boa-only, gated like `bindings` — the
/// constructor, prototype and delivery job live here (the IndexedDB
/// precedent for a whole new API surface with its own state).
#[cfg(feature = "js")]
mod xhr_bindings;
/// `WebSocket` (M82): Boa-only, gated like `bindings` — the
/// constructor, prototype, delivery jobs and tick poll live here
/// (the XHR precedent for a whole new API surface with its own
/// state); the socket thread lives in `veyra-net`.
#[cfg(feature = "js")]
mod ws_bindings;
/// `EventSource` (M254): Boa-only, gated like `ws_bindings`;
/// the connection thread lives in `veyra-net` (`sse_client`).
#[cfg(feature = "js")]
mod eventsource_bindings;
/// M268: cookieStore + CompressionStream small-fix globals.
#[cfg(feature = "js")]
mod m268_bindings;
/// M261: Cache Storage Tier 1 (window, in-memory).
mod cache_storage;
#[cfg(feature = "js")]
mod cache_bindings;
/// M270: service-worker store (ungated, disk persistence).
mod sw_store;
/// M270: service worker tier 1 bindings + realms.
#[cfg(feature = "js")]
mod service_worker;
/// Iframe Tier 1 (M179): WindowProxy + HTMLIFrameElement IDL.
#[cfg(feature = "js")]
mod frame_bindings;
/// Cross-tab WindowProxy registry (M217): pure data, ungated
/// like `indexed_db` — the engine seam uses it in both builds.
mod window_registry;
pub use window_registry::{TabWindowMessage, WindowEntry, WindowRegistry, WindowRequest};
/// Shadow DOM Tier 1 (M180): attachShadow + slots.
#[cfg(feature = "js")]
mod shadow_bindings;
/// `Worker` (M120): Boa-only, gated like `bindings` — the
/// constructor, prototype, worker global scope and delivery
/// jobs live here (the WS precedent for a whole new API
/// surface with its own state); the engine owns the worker
/// runtimes and lifecycle.
#[cfg(feature = "js")]
mod worker_bindings;
/// `structuredClone` + `MessageChannel`/`MessagePort`
/// Tier 1 (M193): Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod message_channel_bindings;
/// `BroadcastChannel` (M221): Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod broadcast_bindings;
/// `HTMLDialogElement` (M222): Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod dialog_bindings;
/// `showOpenFilePicker` (M226): Boa-only.
#[cfg(feature = "js")]
mod file_picker_bindings;
/// `unhandledrejection` / `rejectionhandled` (M194): Boa-only.
#[cfg(feature = "js")]
mod rejection_bindings;
/// `URLSearchParams` (M83): Boa-only, gated like `bindings` —
/// the constructor, prototype, iterators and the live
/// `URL.searchParams` binding live here.
#[cfg(feature = "js")]
mod url_search_params;
/// `Blob` (M83): Boa-only, gated like `bindings` — the
/// constructor, prototype and the shared-bytes type `FileReader`
/// / `fetch` / XHR read live here.
#[cfg(feature = "js")]
mod blob_bindings;
/// `FormData` (M83): Boa-only, gated like `bindings` — the
/// constructor, prototype, iterators and the multipart encoder
/// live here.
#[cfg(feature = "js")]
mod form_data;
/// `DataTransfer` Tier 1 + `atob`/`btoa` (M195): the
/// programmatic store Playwright's in-page `setInputFiles`
/// drives. Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod data_transfer_bindings;
/// `AbortController` / `AbortSignal` (M83): Boa-only, gated
/// like `bindings` — the controller, the signal (a real
/// `EventTarget`) and the `fetch()` signal wiring live here.
#[cfg(feature = "js")]
mod abort_bindings;
/// `Request` (M170): Boa-only, gated like `bindings` — the
/// constructor, prototype, and the shared construction
/// steps (`construct_request`, used by the constructor and
/// by `fetch(Request)`).
#[cfg(feature = "js")]
mod request_bindings;
/// `FileReader` (M83): Boa-only, gated like `bindings` — the
/// constructor, prototype and the deferred delivery job live
/// here.
#[cfg(feature = "js")]
mod file_reader_bindings;
/// Web Crypto API (M84): `crypto.getRandomValues` /
/// `crypto.randomUUID` (Tier 1) + `crypto.subtle.digest`
/// (Tier 2). Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod crypto_bindings;
/// `TextEncoder` / `TextDecoder` (M177): Encoding Standard
/// §7.2–§7.4 over `encoding_rs`; `[Exposed=*]` — installed in
/// window and worker scope from one function. Boa-only, gated
/// like `bindings`.
#[cfg(feature = "js")]
mod text_encoding_bindings;
/// Streams Tier 1 (M253): lazy JS factory, window + worker.
#[cfg(feature = "js")]
mod streams_bindings;
/// Canvas 2d (M85): `HTMLCanvasElement` +
/// `CanvasRenderingContext2D` Tier 1 — the drawing surface
/// lives in `veyra-paint` (`CanvasSurface`), this module is the
/// thin binding. Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod canvas_bindings;
/// `CSS.supports()` (M87, Tier 1): the `CSS` global with one
/// method. The logic is pure Rust over strings; the binding is
/// a thin wrapper. Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod css_bindings;
/// Live CSSOM (M239): CSSStyleSheet/cssRules/insertRule,
/// constructable sheets, adoptedStyleSheets, MediaList —
/// over the shared model in `veyra_css::cssom`. Boa-only.
#[cfg(feature = "js")]
mod cssom_bindings;
/// `HTMLMediaElement` / `HTMLAudioElement` /
/// `HTMLVideoElement` surface (M147): the honest Tier 1
/// floor — no decoder, no timeline, `play()` rejects
/// `NotSupportedError`. Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod media_bindings;
/// WAAPI Tier 1 (M258): Animation/KeyframeEffect over the
/// veyra-style animation overlay. Boa-only.
#[cfg(feature = "js")]
mod waapi_bindings;
/// `Emulation.setTimezoneOverride` (M147): the `HostHooks`
/// that move Boa's `Date` to an overridden zone. Boa-only,
/// gated like `bindings` — the cell type itself is Boa-free
/// and lives in `veyra_core::timezone`.
#[cfg(feature = "js")]
mod timezone;
/// `Element.style` (M95): a live `CSSStyleDeclaration`-like
/// object (a `JsProxy` with six traps, M49 precedent). No
/// `install_*` step — the `style` accessor is installed on the
/// Element prototype in `bindings.rs`, and the shared proto is
/// created lazily on first access. Boa-only, gated like
/// `bindings`.
#[cfg(feature = "js")]
mod style_bindings;
/// `Element.classList` (M132): a live `DOMTokenList`-like
/// object (a `JsProxy` with six traps, M95 precedent). No
/// `install_*` step — the `classList` accessor is installed
/// on the Element prototype in `bindings.rs`, and the shared
/// proto is created lazily on first access. Boa-only, gated
/// like `bindings`.
#[cfg(feature = "js")]
mod class_list_bindings;
/// `HTMLElement.dataset` (M230): a live `DOMStringMap`-like
/// object over `data-*` attributes (a `JsProxy` with six
/// traps, M132 precedent). No `install_*` step — the
/// `dataset` accessor is installed on the HTMLElement /
/// SVGElement prototypes in `bindings.rs`, and the shared
/// proto is created lazily on first access. Boa-only.
#[cfg(feature = "js")]
mod dataset_bindings;
/// `window.matchMedia` + `MediaQueryList` (M232).
#[cfg(feature = "js")]
mod media_query_bindings;
/// IDL reflection batch (M232): HTMLElement globals,
/// input/select/option/button/img/anchor/details/template.
#[cfg(feature = "js")]
mod idl_reflect;
/// Element/Node method batch + document.cookie (M233).
#[cfg(feature = "js")]
mod element_methods;
/// Document/Element batch remainder (M246).
#[cfg(feature = "js")]
mod document_batch;
/// Navigator batch + window globals/console/performance (M234).
#[cfg(feature = "js")]
mod navigator_window_bindings;
/// Event constructor batch (M235).
#[cfg(feature = "js")]
mod event_ctors;
/// Constraint validation Tier 1 (M237).
#[cfg(feature = "js")]
mod validation;
/// Live `NodeList` / `HTMLCollection` (M158): the DOM §4.2.10
/// collections (a `JsProxy` with six traps, M132 precedent).
/// No `install_*` step — the accessors are installed on the
/// Node / Element / table prototypes in `bindings.rs`, and the
/// two shared protos + abstract constructors are installed
/// by `install_globals`. Boa-only, gated like `bindings`.
#[cfg(feature = "js")]
mod collection_bindings;
/// Shared request-body path (M83 follow-up): `fetch()` and
/// `XMLHttpRequest` body extraction + the default
/// `Content-Type` rule, moved out of `bindings.rs` (El's
/// direction — `bindings.rs` is orchestration only). Boa-only,
/// gated like `bindings`.
#[cfg(feature = "js")]
mod scroll_bindings;
#[cfg(feature = "js")]
mod shared_body;
mod runtime;
/// Scrolling state + pure scroll math (M88): `ScrollMaps` (the
/// per-tab scroll state shared by the bindings and the Engine)
/// and the `scrollIntoView` math shared by the JS binding and
/// CDP `DOM.scrollIntoViewIfNeeded`. Pure Rust, ungated — the
/// Engine seam uses it in both builds.
pub mod scroll;
/// Web Storage (`localStorage` / `sessionStorage`, M49): pure
/// Rust, ungated — the store types are used by the engine seam
/// in both builds; only the bindings are Boa.
mod storage;

pub use executor::{
    collect_import_map, collect_scripts, collect_scripts_with_sources, count_skipped_scripts,
    run_scripts, ImportMapRegistration, ScriptEntry, ScriptKind, ScriptRunOutcome, SkippedCounts,
};
pub use import_map::ImportMap;
pub use loader::{resolve_specifier, same_origin, ModuleFetchHook};
pub use runtime::{
    AsyncFetchHook, AsyncFetchRequest, BoaRuntime, CallArgument, ConsoleEntry, ConsoleLevel,
    FetchHook, PromptHook, WsCookieHook, DocumentCookieHook, FetchResult, HitTestHook,
    HistoryAction, ImageHook, ImageState, InputEventInit, JsError, JsObjectId, JsRuntime, JsValue,
    KeyEventKind, KeyboardEventInit, LayoutHook, MouseEventInit, ObjectProperty, ReadyState, SerializedValue,
    FrameEntry, FrameRegistry, ScrollHook, SelectedFile, StyleHook, SubmitAction, TouchEventInit, TouchPoint, AwaitedStart,
    ClipboardStore, GeolocationOverride, DEFAULT_MAX_SCRIPT_BYTES, MAX_CONSOLE_ENTRIES, WorkerAction,
};
/// M140: the credentials mode type, defined in `veyra-core`
/// (the ungated `FetchHook` seam needs it without the `js`
/// feature); re-exported here for the bindings + test hooks.
/// M142: the `crossorigin` → mode parser alongside it (the
/// executor reads it off `<script>` elements).
pub use veyra_core::{credentials_mode_from_crossorigin, CredentialsMode};
// M142: the module-fetch CORS check (§4.10, per-hop, sticky
// taint) — the engine's import + entry seams call it on the
// response the loader already fetched. `cors` is js-gated (it
// takes `veyra_net::RedirectHop`), so the re-export is too; the
// engine's call sites are js-gated the same way.
#[cfg(feature = "js")]
pub use cors::cors_check_module_fetch;
pub use scroll::{
    apply_document_scroll, apply_scroll, is_document_element, parse_align,
    scroll_into_view_ancestors, scroll_into_view_offsets, Align, ScrollInfo, ScrollMaps,
    ScrollUpdates, SivAncestor,
};
pub use indexed_db::{IdbHook, IdbMaps, IdbOrigin, IdbValue};
pub use cache_storage::{CacheHook, CacheMaps};
pub use sw_store::{SwRegistration, SwState, SwStore};
/// M270: tick SW realms (timers/messages) + persist caches.
pub fn tick_service_workers(store: &std::rc::Rc<std::cell::RefCell<SwStore>>) {
    #[cfg(feature = "js")]
    service_worker::tick_realms(store);
    #[cfg(not(feature = "js"))]
    store.borrow_mut().save_caches();
}
/// M270: SW fetch interception for document navigation.
pub fn sw_intercept_fetch(
    store: &std::rc::Rc<std::cell::RefCell<SwStore>>,
    context: &str,
    url: &str,
    mode: &str,
) -> Option<Result<runtime::FetchResult, String>> {
    #[cfg(feature = "js")]
    {
        service_worker::intercept_fetch(store, context, url, "GET", &[], None, mode, "", "")
    }
    #[cfg(not(feature = "js"))]
    {
        let _ = (store, context, url, mode);
        None
    }
}
/// M271: SW fetch interception for subresource loads
/// (img/script/link/css). `destination` is the fetch
/// destination ("image"/"script"/"style").
pub fn sw_intercept_subresource(
    store: &std::rc::Rc<std::cell::RefCell<SwStore>>,
    context: &str,
    url: &str,
    destination: &str,
    headers: &[(String, String)],
) -> Option<Result<runtime::FetchResult, String>> {
    #[cfg(feature = "js")]
    {
        service_worker::intercept_fetch(
            store, context, url, "GET", headers, None, "no-cors", "", destination,
        )
    }
    #[cfg(not(feature = "js"))]
    {
        let _ = (store, context, url, destination, headers);
        None
    }
}
#[cfg(feature = "jit")]
pub fn register_jit_hook() { veyra_jit::register_hook(); }
pub use inner_text::inner_text;
pub use storage::{origin_of, StorageHook, StorageKind, StorageMaps, Store, MAX_STORAGE_BYTES_PER_ORIGIN};

/// Run a full Boa heap collection on the current thread (M47 Phase 4).
///
/// Boa's GC heap is thread-local: dropping a `BoaRuntime` (its
/// `Context`) frees none of its heap objects. The dead realm's
/// `document` wrapper — created eagerly by `install_globals`, its
/// native data holding the old document root — stays alive until a
/// collection runs, so the old DOM tree (~10 MB on Wikipedia)
/// lingers one navigation behind. Call this AFTER the old runtime
/// has been dropped: a live `Context` roots its own realm, so
/// collecting while the old runtime is still alive collects
/// nothing. No-op in the no-`js` stub build.
pub fn force_collect() {
    #[cfg(feature = "js")]
    boa_gc::force_collect();
}
