//! Gate 0 (M120): dedicated worker realms at the engine level
//! — lifecycle, message round-trip, termination, and
//! navigation-kills, all driven through the page's JS (`new
//! Worker(...)` / `w.terminate()`) against a stub HTTP client
//! (the worker script is fetched same-origin, like the real
//! path, without a live server).
//!
//! Covered:
//!   (1) `new Worker('/w.js')` creates one worker:
//!       `workers()` lists it with the script URL, and a
//!       `WorkerEvent::Created` (owner realm `realm-<tab>`)
//!       is queued.
//!   (2) `evaluate_js_in_worker` runs in the worker realm
//!       (`self.__mark` is 42 there, `undefined` in the
//!       page).
//!   (3) `postMessage` round-trips: the page posts `'ping'`,
//!       the worker echoes `'echo:ping'` back into
//!       `window.__reply`.
//!   (4) `w.terminate()` destroys the worker:
//!       `workers()` is empty and a `WorkerEvent::Destroyed`
//!       is queued.
//!   (5) Navigation kills the worker: after navigating the
//!       tab away, `workers()` is empty and a `Destroyed`
//!       event was queued.
//!   (6) A worker whose script throws at load still creates
//!       the realm, and the throw is recorded in
//!       `script_errors_in_worker`.

#![cfg(feature = "network")]

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use veyra_engine_api::{
    Config, Engine, HttpClient, HttpResponse, JsValue, NetConfig, NetError, WorkerEvent,
};

const PAGE_HTML: &str =
    "<!DOCTYPE html><html><head><title>w</title></head><body></body></html>";
const WORKER_JS: &str =
    "self.__mark = 42; self.onmessage = (e) => { self.postMessage('echo:' + e.data); };";
const BAD_WORKER_JS: &str = "throw new Error('boom-worker');";

/// Stub client: `/page` → the fixture HTML, `/w.js` and
/// `/bad.js` → the worker scripts (same origin
/// `http://127.0.0.1:9` throughout).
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
        } else if url.ends_with("/bad.js") {
            (BAD_WORKER_JS, "text/javascript")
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

#[test]
#[cfg(feature = "js")]
fn worker_created_lists_with_url_and_owner_realm() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    let workers = engine.workers();
    assert_eq!(workers[0].tab_id, tab);
    assert_eq!(workers[0].url, "http://127.0.0.1:9/w.js");
    assert_ne!(workers[0].target_id, 0);
    let events = engine.take_worker_events();
    assert_eq!(events.len(), 1, "one Created event: {events:?}");
    match &events[0] {
        WorkerEvent::Created {
            tab_id: e_tab,
            worker_id: e_worker,
            target_id: e_target,
            url,
            owner_realm,
        } => {
            assert_eq!((*e_tab, *e_worker), (tab, worker_id));
            assert_eq!(*e_target, workers[0].target_id);
            assert_eq!(url, "http://127.0.0.1:9/w.js");
            assert_eq!(owner_realm, &format!("realm-{tab}"));
        }
        other => panic!("expected Created, got {other:?}"),
    }
}

#[test]
#[cfg(feature = "js")]
fn worker_evaluate_runs_in_the_worker_realm() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    // The mark lives in the worker realm only (`self` does
    // not exist in the page realm at all — M99 follow-up —
    // so the page side reads through `window`).
    assert_eq!(
        engine
            .evaluate_js_in_worker(tab, worker_id, "self.__mark")
            .unwrap(),
        JsValue::Number(42.0)
    );
    assert_eq!(
        engine.evaluate_js("typeof window.__mark").unwrap(),
        JsValue::String("undefined".to_string())
    );
    // ... and the worker has no window/document.
    assert_eq!(
        engine
            .evaluate_js_in_worker(tab, worker_id, "typeof window")
            .unwrap(),
        JsValue::String("undefined".to_string())
    );
    assert_eq!(
        engine
            .evaluate_js_in_worker(tab, worker_id, "typeof document")
            .unwrap(),
        JsValue::String("undefined".to_string())
    );
}

#[test]
#[cfg(feature = "js")]
fn worker_post_message_round_trips() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    engine
        .evaluate_js(
            "window.__reply = null; \
             window.__w.onmessage = (e) => { window.__reply = e.data; }; \
             window.__w.postMessage('ping'); 'ok'",
        )
        .unwrap();
    // The outbound dispatch drains after the evaluate, and
    // the worker's reply comes back on the next tick.
    engine.tick_js(std::time::Instant::now());
    assert_eq!(
        engine.evaluate_js("window.__reply").unwrap(),
        JsValue::String("echo:ping".to_string())
    );
    // The worker id is unchanged by the traffic.
    assert_eq!(engine.workers().len(), 1);
    assert_eq!(engine.workers()[0].worker_id, worker_id);
    let _ = tab;
}

#[test]
#[cfg(feature = "js")]
fn worker_terminate_destroys_and_emits_destroyed() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    let _ = engine.take_worker_events();
    engine.evaluate_js("window.__w.terminate(); 'ok'").unwrap();
    assert!(
        engine.workers().is_empty(),
        "no workers after terminate()"
    );
    let events = engine.take_worker_events();
    assert_eq!(events.len(), 1, "one Destroyed event: {events:?}");
    match &events[0] {
        WorkerEvent::Destroyed {
            tab_id: e_tab,
            worker_id: e_worker,
            target_id,
        } => {
            assert_eq!((*e_tab, *e_worker), (tab, worker_id));
            assert_ne!(*target_id, 0);
        }
        other => panic!("expected Destroyed, got {other:?}"),
    }
    // A terminated worker cannot be evaluated in.
    assert!(engine
        .evaluate_js_in_worker(tab, worker_id, "self.__mark")
        .is_err());
}

#[test]
#[cfg(feature = "js")]
fn worker_dies_on_navigation() {
    // M181: the worker parks WITH its page in the bfcache on
    // navigation (no Destroyed yet); it dies when the parked
    // page is evicted (cap 2 — two more navigations).
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    let _ = engine.take_worker_events();
    engine
        .navigate_network("http://127.0.0.1:9/page2")
        .unwrap();
    assert!(engine.workers().is_empty(), "no workers after navigation");
    assert!(
        engine.take_worker_events().is_empty(),
        "parked worker emits no Destroyed"
    );
    engine
        .navigate_network("http://127.0.0.1:9/page3")
        .unwrap();
    engine
        .navigate_network("http://127.0.0.1:9/page4")
        .unwrap();
    let events = engine.take_worker_events();
    assert_eq!(events.len(), 1, "one Destroyed event: {events:?}");
    match &events[0] {
        WorkerEvent::Destroyed {
            tab_id: e_tab,
            worker_id: e_worker,
            ..
        } => {
            assert_eq!((*e_tab, *e_worker), (tab, worker_id));
        }
        other => panic!("expected Destroyed, got {other:?}"),
    }
}

#[test]
#[cfg(feature = "js")]
fn worker_load_throw_still_creates_realm_and_records_error() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    engine
        .evaluate_js("window.__bad = new Worker('/bad.js'); 'ok'")
        .unwrap();
    let workers = engine.workers();
    assert_eq!(workers.len(), 1, "the realm exists despite the throw");
    let worker_id = workers[0].worker_id;
    let errors = engine.script_errors_in_worker(tab, worker_id);
    assert_eq!(errors.len(), 1, "one load error recorded: {errors:?}");
    assert!(
        errors[0].message.contains("boom-worker"),
        "error names the throw: {}",
        errors[0].message
    );
}

/// M139: `XMLSerializer` exists in the worker scope — the
/// constructor is present and constructs, but a worker has no
/// DOM, so `serializeToString` can only ever see non-nodes and
/// throws `TypeError` (via `arg_node`). Serializing a real node
/// in a worker needs DOM in workers (a separate milestone).
#[test]
#[cfg(feature = "js")]
fn worker_xml_serializer_present_but_cannot_serialize_nodes() {
    let mut engine = engine_with_worker_page();
    let tab = tab_id(&engine);
    let worker_id = create_worker(&mut engine);
    // Presence: the constructor is a function.
    assert_eq!(
        engine
            .evaluate_js_in_worker(tab, worker_id, "typeof XMLSerializer")
            .unwrap(),
        JsValue::String("function".to_string())
    );
    // Construction works and yields an instance.
    assert_eq!(
        engine
            .evaluate_js_in_worker(
                tab,
                worker_id,
                "new XMLSerializer() instanceof XMLSerializer"
            )
            .unwrap(),
        JsValue::Bool(true)
    );
    // A non-node argument is a TypeError (there is no node a
    // worker could pass — postMessage Tier 1 is JSON only).
    assert_eq!(
        engine
            .evaluate_js_in_worker(
                tab,
                worker_id,
                "(() => { try { new XMLSerializer().serializeToString({}); return 'no-throw'; } catch (e) { return e.name; } })()"
            )
            .unwrap(),
        JsValue::String("TypeError".to_string())
    );
}
