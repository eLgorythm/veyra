//! Gate 0 (M172): worker `navigator` (+ `Headers` in workers)
//! — the dedicated-worker global scope gains a `navigator`
//! object with exactly the `WorkerNavigator` members Veyra can
//! truthfully provide, and the `Headers` constructor (the M166
//! follow-up that belongs with chain item 16).
//!
//! Covered (mirrors the `worker_realms.rs` M120 harness):
//!   (1) `typeof navigator === "object"`, `self.navigator ===
//!       navigator`, and the same object across reads.
//!   (2) `userAgent` === the page's `navigator.userAgent`
//!       (the ONE shared identity string, exact).
//!   (3) `platform` === the page's `navigator.platform`.
//!   (4) `appVersion === ""` (spec getter steps — the UA
//!       does not start with `Mozilla/5.0 (`), and the legacy
//!       constants `appCodeName` / `appName` / `product`.
//!   (5) `hardwareConcurrency`: number, integer, >= 1;
//!       `onLine === true`.
//!   (6) Absent members: `language` / `languages` /
//!       `userAgentData` / `maxTouchPoints` / `clipboard` /
//!       `productSub` / `vendor` / `vendorSub` — all
//!       `undefined` (D2 + the deliberate non-gaps).
//!   (7) `Headers` in the worker: construction + get/set/
//!       append/delete + iteration round-trip.
//!   (8) Get-only: assigning `navigator.userAgent` does not
//!       stick.
//!   (9) M120 boundary intact: `window` / `document` /
//!       `fetch` still `undefined` in the worker.
//!  (10) D1: no `WorkerNavigator` constructor or prototype —
//!       `typeof WorkerNavigator === "undefined"`.

#![cfg(feature = "network")]

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use veyra_engine_api::{
    Config, Engine, HttpClient, HttpResponse, JsValue, NetConfig, NetError,
};

const PAGE_HTML: &str =
    "<!DOCTYPE html><html><head><title>w</title></head><body></body></html>";
const WORKER_JS: &str = "self.__mark = 42;";

/// Stub client: `/page` → the fixture HTML, `/w.js` → the
/// worker script (same origin `http://127.0.0.1:9`).
struct WorkerStub {
    fetches: Arc<AtomicUsize>,
    config: NetConfig,
}

impl HttpClient for WorkerStub {
    fn fetch(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch_raw(context, url)
    }

    fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch_raw(context, url)
    }

    fn fetch_raw(&mut self, _context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let (body, ctype) = if url.ends_with("/w.js") {
            (WORKER_JS, "text/javascript")
        } else {
            (PAGE_HTML, "text/html")
        };
        Ok(HttpResponse::synthetic(
            url,
            200,
            vec![("content-type".to_string(), ctype.to_string())],
            body.as_bytes().to_vec(),
        ))
    }

    fn config(&self) -> &NetConfig {
        &self.config
    }

    fn cache_stats(&self) -> (usize, usize) {
        (0, 0)
    }

    fn cookie_count(&self) -> usize {
        0
    }
}

fn engine_with_worker_page() -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.set_http_client(Box::new(WorkerStub {
        fetches: Arc::new(AtomicUsize::new(0)),
        config: NetConfig::default(),
    }));
    engine
        .navigate_network("http://127.0.0.1:9/page")
        .unwrap();
    engine
}

fn tab_id(engine: &Engine) -> u64 {
    engine.browser().active_tab().id
}

/// Create the worker from page JS and return its engine id.
/// The `Create` action drains after the evaluate returns, so
/// the worker is already live by the time this returns.
fn create_worker(engine: &mut Engine) -> u64 {
    engine
        .evaluate_js("window.__w = new Worker('/w.js'); 'ok'")
        .unwrap();
    let workers = engine.workers();
    assert_eq!(workers.len(), 1, "one worker after new Worker(): {workers:?}");
    workers[0].worker_id
}

fn in_worker(engine: &mut Engine, tab: u64, worker_id: u64, expr: &str) -> JsValue {
    engine.evaluate_js_in_worker(tab, worker_id, expr).unwrap()
}

fn is_true(engine: &mut Engine, tab: u64, worker_id: u64, expr: &str) {
    assert_eq!(
        in_worker(engine, tab, worker_id, expr),
        JsValue::Bool(true),
        "expected true: {expr}"
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_navigator_object_and_self_identity() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "typeof navigator"),
        JsValue::String("object".to_string())
    );
    is_true(&mut engine, tab, worker_id, "self.navigator === navigator");
    is_true(&mut engine, tab, worker_id, "navigator === navigator");
}

#[test]
#[cfg(feature = "js")]
fn worker_navigator_user_agent_matches_page() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    let page_ua = engine.evaluate_js("navigator.userAgent").unwrap();
    assert_eq!(
        page_ua,
        JsValue::String("Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)".to_string())
    );
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "navigator.userAgent"),
        page_ua,
        "worker UA is byte-identical to the page UA"
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_navigator_platform_matches_page() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    let page_platform = engine.evaluate_js("navigator.platform").unwrap();
    assert_eq!(
        page_platform,
        JsValue::String("Linux x86_64".to_string())
    );
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "navigator.platform"),
        page_platform,
        "worker platform is the page platform"
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_navigator_app_version_empty_and_legacy_constants() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    // `appVersion` is `""` per the spec getter steps (the UA
    // does not start with `Mozilla/5.0 (`) — spec-faithful,
    // not a bug.
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "navigator.appVersion"),
        JsValue::String(String::new())
    );
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "navigator.appCodeName"),
        JsValue::String("Mozilla".to_string())
    );
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "navigator.appName"),
        JsValue::String("Netscape".to_string())
    );
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "navigator.product"),
        JsValue::String("Gecko".to_string())
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_navigator_hardware_concurrency_and_online() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    is_true(
        &mut engine,
        tab,
        worker_id,
        "typeof navigator.hardwareConcurrency === 'number' \
         && Number.isInteger(navigator.hardwareConcurrency) \
         && navigator.hardwareConcurrency >= 1",
    );
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "navigator.onLine"),
        JsValue::Bool(true)
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_navigator_absent_members_are_undefined() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    is_true(
        &mut engine,
        tab,
        worker_id,
        // M249: language/languages now exist (locale cell);
        // the rest stay absent.
        "typeof navigator.language === 'string' \
         && Array.isArray(navigator.languages) \
         && typeof navigator.userAgentData === 'undefined' \
         && typeof navigator.maxTouchPoints === 'undefined' \
         && typeof navigator.clipboard === 'undefined' \
         && typeof navigator.productSub === 'undefined' \
         && typeof navigator.vendor === 'undefined' \
         && typeof navigator.vendorSub === 'undefined'",
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_headers_standalone_construction_and_iteration() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "typeof Headers"),
        JsValue::String("function".to_string())
    );
    assert_eq!(
        in_worker(
            &mut engine,
            tab,
            worker_id,
            "(() => { \
               const h = new Headers([['x-a', '1']]); \
               h.set('x-b', '2'); \
               h.append('x-a', '3'); \
               let s = ''; \
               for (const [k, v] of h.entries()) { s += k + '=' + v + ';'; } \
               h.delete('x-b'); \
               return s + '|' + h.get('x-a') + '|' + h.has('x-b'); \
             })()"
        ),
        JsValue::String("x-a=1, 3;x-b=2;|1, 3|false".to_string())
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_navigator_get_only_assignment_does_not_stick() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    is_true(
        &mut engine,
        tab,
        worker_id,
        "(() => { \
           const before = navigator.userAgent; \
           navigator.userAgent = 'spoofed'; \
           return navigator.userAgent === before; \
         })()",
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_m120_boundary_still_intact() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    is_true(
        &mut engine,
        tab,
        worker_id,
        "typeof window === 'undefined' \
         && typeof document === 'undefined' \
         && typeof fetch === 'undefined'",
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_no_worker_navigator_constructor_d1() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    assert_eq!(
        in_worker(&mut engine, tab, worker_id, "typeof WorkerNavigator"),
        JsValue::String("undefined".to_string())
    );
}
