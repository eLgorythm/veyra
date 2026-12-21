// `XMLHttpRequest` tests (M81) — bare-runtime tests (no engine):
// the state machine and the delivery job are driven here through
// a canned `FetchHook` + `drain_jobs`. The engine-level path
// (real HTTP via the loader, CDP + BiDi drivers) is Gate 1
// (`cdp-xhr.mjs` / `puppeteer-xhr-bidi.mjs`).
//
// The §1.3 rule under test: `send()` runs the hook inline but the
// 2 → 3 → 4 transitions and the events are queued — immediately
// after `send()` returns, `readyState` is still 1; only after
// `drain_jobs()` does the page see 4.

#![cfg(feature = "js")]

use std::cell::RefCell;
use std::rc::Rc;

use veyra_html::parse_document;
use veyra_js::{BoaRuntime, CredentialsMode, FetchHook, FetchResult, JsValue};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";
const DOC_URL: &str = "http://example.com/page.html";

/// Calls the hook records: (url, method, headers, body, credentials mode).
/// M140: the tuple gains the mode (5th element; body stays `.3`).
type Seen = Rc<RefCell<Vec<(String, String, Vec<(String, String)>, Option<Vec<u8>>, CredentialsMode)>>>;

/// Canned hook: `/ok` → 200 `hello-xhr` + `X-Test: yes` and a
/// `Set-Cookie`; `/echo` → 200 echoing the request body;
/// `/gone` → 404 `not-here`; anything else → network error.
fn canned_hook(seen: Seen) -> FetchHook {
    Rc::new(
        move |url: &str,
              method: &str,
              headers: &[(String, String)],
              body: Option<&[u8]>,
              credentials: CredentialsMode| {
            seen.borrow_mut().push((
                url.to_string(),
                method.to_string(),
                headers.to_vec(),
                body.map(|b| b.to_vec()),
                credentials,
            ));
        match url {
            "http://example.com/ok" => Ok(FetchResult {
                status: 200,
                headers: vec![
                    ("x-test".to_string(), "yes".to_string()),
                    ("content-type".to_string(), "text/plain".to_string()),
                    ("set-cookie".to_string(), "a=b".to_string()),
                ],
                body: b"hello-xhr".to_vec(),
                final_url: url.to_string(),
                redirected: false,
            }),
            "http://example.com/echo" => Ok(FetchResult {
                status: 200,
                headers: vec![],
                body: body.unwrap_or(&[]).to_vec(),
                final_url: url.to_string(),
                redirected: false,
            }),
            "http://example.com/gone" => Ok(FetchResult {
                status: 404,
                headers: vec![],
                body: b"not-here".to_vec(),
                final_url: url.to_string(),
                redirected: false,
            }),
            _ => Err("network down".to_string()),
        }
    })
}

fn new_rt() -> (BoaRuntime, Seen) {
    let mut doc = parse_document(HTML).document;
    doc.url = Some(DOC_URL.to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_document_url(DOC_URL.to_string());
    let seen: Seen = Rc::new(RefCell::new(Vec::new()));
    rt.set_fetch_hook(canned_hook(seen.clone()));
    (rt, seen)
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "xhr_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_num(rt: &mut BoaRuntime, expr: &str) -> f64 {
    match eval(rt, expr) {
        JsValue::Number(n) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    match eval(rt, expr) {
        JsValue::Bool(b) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

/// Evaluate expecting a throw; returns the stringified error.
fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    match rt.eval(src, "xhr_test") {
        Ok(v) => panic!("{src} did not throw, returned {v:?}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn xhr_constructor_and_constants() {
    let (mut rt, _seen) = new_rt();
    assert_eq!(eval_str(&mut rt, "typeof XMLHttpRequest"), "function");
    assert!(eval_bool(
        &mut rt,
        "new XMLHttpRequest() instanceof XMLHttpRequest"
    ));
    assert_eq!(eval_num(&mut rt, "XMLHttpRequest.UNSENT"), 0.0);
    assert_eq!(eval_num(&mut rt, "XMLHttpRequest.OPENED"), 1.0);
    assert_eq!(eval_num(&mut rt, "XMLHttpRequest.HEADERS_RECEIVED"), 2.0);
    assert_eq!(eval_num(&mut rt, "XMLHttpRequest.LOADING"), 3.0);
    assert_eq!(eval_num(&mut rt, "XMLHttpRequest.DONE"), 4.0);
    assert_eq!(eval_num(&mut rt, "new XMLHttpRequest().DONE"), 4.0);
    assert_eq!(eval_num(&mut rt, "new XMLHttpRequest().readyState"), 0.0);
    assert_eq!(eval_num(&mut rt, "new XMLHttpRequest().status"), 0.0);
    assert_eq!(eval_str(&mut rt, "new XMLHttpRequest().statusText"), "");
    assert_eq!(eval_str(&mut rt, "new XMLHttpRequest().responseText"), "");
    assert_eq!(eval_str(&mut rt, "new XMLHttpRequest().responseURL"), "");
    assert_eq!(eval_str(&mut rt, "new XMLHttpRequest().responseType"), "");
    assert_eq!(eval_num(&mut rt, "new XMLHttpRequest().timeout"), 0.0);
    assert!(!eval_bool(
        &mut rt,
        "new XMLHttpRequest().withCredentials"
    ));
    assert_eq!(eval_str(&mut rt, "typeof new XMLHttpRequest().upload"), "object");
    assert!(eval_bool(
        &mut rt,
        "new XMLHttpRequest().upload instanceof XMLHttpRequestUpload"
    ));
}

#[test]
fn xhr_open_sets_opened_and_fires_readystatechange_synchronously() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__events = []; const x = new XMLHttpRequest(); \
         x.onreadystatechange = () => window.__events.push(x.readyState); \
         x.open('GET', '/ok');",
    );
    assert_eq!(eval_num(&mut rt, "x.readyState"), 1.0);
    // The OPENED transition fires synchronously from open().
    assert_eq!(eval_str(&mut rt, "window.__events.join(',')"), "1");
}

#[test]
fn xhr_send_returns_with_ready_state_still_1_then_drains_to_4() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__events = []; const x = new XMLHttpRequest(); \
         x.onreadystatechange = () => window.__events.push(x.readyState); \
         x.onload = (e) => { window.__loadTarget = (e.target === x); window.__loadFired = true; }; \
         x.onloadend = () => window.__loadendFired = true; \
         x.open('GET', '/ok'); \
         x.send(); \
         window.__rightAfterSend = x.readyState;",
    );
    // §1.3: immediately after send() returns, readyState is 1.
    assert_eq!(eval_num(&mut rt, "window.__rightAfterSend"), 1.0);
    assert_eq!(eval_num(&mut rt, "x.readyState"), 1.0);
    assert_eq!(eval_str(&mut rt, "window.__events.join(',')"), "1");
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.readyState"), 4.0);
    assert_eq!(eval_num(&mut rt, "x.status"), 200.0);
    assert_eq!(eval_str(&mut rt, "x.statusText"), "OK");
    assert_eq!(eval_str(&mut rt, "x.responseText"), "hello-xhr");
    assert_eq!(eval_str(&mut rt, "x.response"), "hello-xhr");
    assert_eq!(eval_str(&mut rt, "x.responseURL"), "http://example.com/ok");
    assert!(eval_bool(&mut rt, "window.__loadFired"));
    assert!(eval_bool(&mut rt, "window.__loadTarget"));
    // loadend always pairs with load (spec §3.5.6 — mandatory
    // in Tier 1, KOREKSI 2026-11-13).
    assert!(eval_bool(&mut rt, "window.__loadendFired"));
    // 1 (open, sync) then 2, 3, 4 (queued).
    assert_eq!(eval_str(&mut rt, "window.__events.join(',')"), "1,2,3,4");
}

#[test]
fn xhr_404_is_load_not_error() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__load = false; window.__error = false; \
         const x = new XMLHttpRequest(); \
         x.onload = () => window.__load = true; \
         x.onerror = () => window.__error = true; \
         x.open('GET', '/gone'); x.send();",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.status"), 404.0);
    assert_eq!(eval_str(&mut rt, "x.responseText"), "not-here");
    assert!(eval_bool(&mut rt, "window.__load"));
    assert!(!eval_bool(&mut rt, "window.__error"));
}

#[test]
fn xhr_network_error_fires_error() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__load = false; window.__error = false; window.__loadend = false; \
         const x = new XMLHttpRequest(); \
         x.onload = () => window.__load = true; \
         x.onerror = () => window.__error = true; \
         x.onloadend = () => window.__loadend = true; \
         x.open('GET', '/missing'); x.send();",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.readyState"), 4.0);
    assert_eq!(eval_num(&mut rt, "x.status"), 0.0);
    assert_eq!(eval_str(&mut rt, "x.responseText"), "");
    assert!(!eval_bool(&mut rt, "window.__load"));
    assert!(eval_bool(&mut rt, "window.__error"));
    assert!(eval_bool(&mut rt, "window.__loadend"));
}

#[test]
fn xhr_cross_origin_fires_error() {
    let (mut rt, seen) = new_rt();
    eval(
        &mut rt,
        "window.__error = false; const x = new XMLHttpRequest(); \
         x.onerror = () => window.__error = true; \
         x.open('GET', 'http://other.example/x'); x.send();",
    );
    rt.drain_jobs();
    assert!(eval_bool(&mut rt, "window.__error"));
    assert_eq!(eval_num(&mut rt, "x.status"), 0.0);
    // M151: the cross-origin request now goes through the hook
    // (real CORS) — the hook runs once for the cross-origin URL
    // and its network error surfaces as the error event.
    // Pre-M151 the hook never ran for a cross-origin URL (the
    // rejection happened before the hook).
    assert_eq!(seen.borrow().len(), 1);
    assert_eq!(seen.borrow()[0].0, "http://other.example/x");
}

#[test]
fn xhr_throws() {
    let (mut rt, _seen) = new_rt();
    let err = eval_err(&mut rt, "new XMLHttpRequest().send()");
    assert!(err.contains("InvalidStateError"), "send before open: {err}");
    let err = eval_err(&mut rt, "const a = new XMLHttpRequest(); a.open('GET', '/ok', false)");
    assert!(err.contains("InvalidAccessError"), "sync open: {err}");
    let err = eval_err(
        &mut rt,
        "const b = new XMLHttpRequest(); b.setRequestHeader('X-A', '1')",
    );
    assert!(err.contains("InvalidStateError"), "header before open: {err}");
    let err = eval_err(
        &mut rt,
        "const c = new XMLHttpRequest(); c.open('GET', '/ok'); c.responseType = 'json'",
    );
    assert!(err.contains("InvalidStateError"), "bad responseType: {err}");
    let err = eval_err(
        &mut rt,
        "const d = new XMLHttpRequest(); d.open('GET', '/ok'); d.send({})",
    );
    assert!(err.contains("TypeError"), "non-string body: {err}");
    let err = eval_err(
        &mut rt,
        "const e = new XMLHttpRequest(); e.open('GE T', '/ok')",
    );
    assert!(err.contains("SyntaxError"), "bad method: {err}");
    let err = eval_err(
        &mut rt,
        "const f = new XMLHttpRequest(); f.open('GET', '1http://example.com')",
    );
    assert!(err.contains("SyntaxError"), "unresolvable URL: {err}");
    // A second send() while the first is still queued throws.
    let err = eval_err(
        &mut rt,
        "const g = new XMLHttpRequest(); g.open('GET', '/ok'); g.send(); g.send();",
    );
    assert!(err.contains("InvalidStateError"), "second send: {err}");
}

#[test]
fn xhr_forbidden_methods_throw_security_error() {
    // Spec §3.5.1 step 3 (KOREKSI 2026-11-13): CONNECT / TRACE /
    // TRACK throw SecurityError — including lowercase spellings,
    // which the method normalization upper-cases first.
    let (mut rt, _seen) = new_rt();
    for (i, method) in ["CONNECT", "TRACE", "TRACK", "connect", "trace"].iter().enumerate() {
        let err = eval_err(
            &mut rt,
            &format!("const m{i} = new XMLHttpRequest(); m{i}.open('{method}', '/ok')"),
        );
        assert!(err.contains("SecurityError"), "{method}: {err}");
    }
}

#[test]
fn xhr_with_credentials_setter_validates_state() {
    // Spec §3.5.4 (KOREKSI 2026-11-13): the withCredentials
    // setter throws InvalidStateError when the state is not
    // UNSENT / OPENED or send() was already invoked.
    let (mut rt, _seen) = new_rt();
    // UNSENT: fine.
    eval(&mut rt, "const x = new XMLHttpRequest(); x.withCredentials = true;");
    assert!(eval_bool(&mut rt, "x.withCredentials"));
    // OPENED, not sent: fine.
    eval(&mut rt, "x.open('GET', '/ok'); x.withCredentials = false;");
    assert!(!eval_bool(&mut rt, "x.withCredentials"));
    // After send(): throws.
    let err = eval_err(&mut rt, "x.send(); x.withCredentials = true;");
    assert!(err.contains("InvalidStateError"), "after send: {err}");
    rt.drain_jobs();
    // After DONE: throws (state is not UNSENT / OPENED).
    let err = eval_err(&mut rt, "x.withCredentials = true;");
    assert!(err.contains("InvalidStateError"), "after done: {err}");
}

#[test]
fn xhr_post_echo_and_headers() {
    let (mut rt, seen) = new_rt();
    eval(
        &mut rt,
        "const x = new XMLHttpRequest(); \
         x.open('POST', '/echo'); \
         x.setRequestHeader('Content-Type', 'text/plain'); \
         x.setRequestHeader('X-A', '1'); \
         x.setRequestHeader('X-A', '2'); \
         x.send('ping');",
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "x.responseText"), "ping");
    assert_eq!(seen.borrow().len(), 1);
    let call = &seen.borrow()[0];
    assert_eq!(call.0, "http://example.com/echo");
    assert_eq!(call.1, "POST");
    assert!(call.2.iter().any(|(k, v)| k == "Content-Type" && v == "text/plain"));
    // Multiple values for one name are appended with ", ".
    assert!(call
        .2
        .iter()
        .any(|(k, v)| k == "X-A" && v == "1, 2"));
    assert_eq!(call.3.as_deref(), Some(b"ping".as_slice()));
}

#[test]
fn xhr_headers_api() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "const x = new XMLHttpRequest(); \
         window.__before = [x.getResponseHeader('X-Test'), x.getAllResponseHeaders()]; \
         x.open('GET', '/ok'); x.send();",
    );
    // Before HEADERS received: null / "".
    assert_eq!(eval_str(&mut rt, "JSON.stringify(window.__before)"), "[null,\"\"]");
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "x.getResponseHeader('X-Test')"), "yes");
    assert_eq!(eval_str(&mut rt, "x.getResponseHeader('x-TEST')"), "yes");
    assert_eq!(eval_str(&mut rt, "String(x.getResponseHeader('X-Nope'))"), "null");
    // Set-Cookie is never exposed.
    assert_eq!(eval_str(&mut rt, "String(x.getResponseHeader('Set-Cookie'))"), "null");
    assert!(eval_str(&mut rt, "x.getAllResponseHeaders()").contains("x-test: yes"));
    assert!(eval_str(&mut rt, "x.getAllResponseHeaders()").contains("content-type: text/plain"));
}

#[test]
fn xhr_add_event_listener_and_on_handlers_both_fire() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__hits = []; const x = new XMLHttpRequest(); \
         x.addEventListener('load', () => window.__hits.push('listener')); \
         x.onload = () => window.__hits.push('handler'); \
         x.addEventListener('readystatechange', () => window.__hits.push('rs' + x.readyState)); \
         x.open('GET', '/ok'); x.send();",
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__hits.join(',')"),
        "rs1,rs2,rs3,rs4,listener,handler"
    );
    // Re-assigning the handler replaces it; setting null clears it.
    eval(
        &mut rt,
        "window.__hits = []; const y = new XMLHttpRequest(); \
         y.onload = () => window.__hits.push('first'); \
         y.onload = () => window.__hits.push('second'); \
         y.open('GET', '/ok'); y.send();",
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__hits.join(',')"), "second");
}

#[test]
fn xhr_abort_before_send_is_a_noop() {
    // Spec §3.5.7 (KOREKSI 2026-11-13): abort() before send()
    // (OPENED, send not invoked) is a NO-OP — the state stays
    // OPENED and no event fires. The M81 plan's first draft said
    // "back to UNSENT + readystatechange"; that was wrong.
    let (mut rt, seen) = new_rt();
    eval(
        &mut rt,
        "window.__events = []; const x = new XMLHttpRequest(); \
         x.onreadystatechange = () => window.__events.push(x.readyState); \
         x.open('GET', '/ok'); x.abort();",
    );
    assert_eq!(eval_num(&mut rt, "x.readyState"), 1.0);
    // Only the open() readystatechange fired; abort() added none.
    assert_eq!(eval_str(&mut rt, "window.__events.join(',')"), "1");
    assert!(seen.borrow().is_empty());
    // abort() on UNSENT is a no-op too.
    eval(&mut rt, "const y = new XMLHttpRequest(); y.abort();");
    assert_eq!(eval_num(&mut rt, "y.readyState"), 0.0);
}

#[test]
fn xhr_abort_after_done_returns_to_unsent_silently() {
    // Spec §3.5.7 (KOREKSI 2026-11-13): abort() after DONE goes
    // back to UNSENT (0), response becomes a network error —
    // silently, with NO readystatechange event.
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__events = []; const x = new XMLHttpRequest(); \
         x.onreadystatechange = () => window.__events.push(x.readyState); \
         x.open('GET', '/ok'); x.send();",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.readyState"), 4.0);
    assert_eq!(eval_str(&mut rt, "window.__events.join(',')"), "1,2,3,4");
    eval(&mut rt, "x.abort();");
    assert_eq!(eval_num(&mut rt, "x.readyState"), 0.0);
    assert_eq!(eval_num(&mut rt, "x.status"), 0.0);
    assert_eq!(eval_str(&mut rt, "x.responseText"), "");
    // No event fired for the DONE -> UNSENT transition.
    assert_eq!(eval_str(&mut rt, "window.__events.join(',')"), "1,2,3,4");
}

#[test]
fn xhr_abort_after_send_cancels_delivery() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__load = false; window.__abort = false; window.__loadend = false; \
         const x = new XMLHttpRequest(); \
         x.onload = () => window.__load = true; \
         x.onabort = () => window.__abort = true; \
         x.onloadend = () => window.__loadend = true; \
         x.open('GET', '/ok'); x.send(); x.abort();",
    );
    assert_eq!(eval_num(&mut rt, "x.readyState"), 4.0);
    assert!(eval_bool(&mut rt, "window.__abort"));
    assert!(eval_bool(&mut rt, "window.__loadend"));
    assert!(!eval_bool(&mut rt, "window.__load"));
    // The queued job now finds a stale generation and stops.
    rt.drain_jobs();
    assert!(!eval_bool(&mut rt, "window.__load"));
    assert_eq!(eval_num(&mut rt, "x.readyState"), 4.0);
}

#[test]
fn xhr_abort_from_readystatechange_listener_stops_delivery() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__load = false; window.__abort = false; \
         const x = new XMLHttpRequest(); \
         x.addEventListener('readystatechange', () => { if (x.readyState === 2) x.abort(); }); \
         x.onload = () => window.__load = true; \
         x.onabort = () => window.__abort = true; \
         x.open('GET', '/ok'); x.send();",
    );
    rt.drain_jobs();
    assert!(eval_bool(&mut rt, "window.__abort"));
    assert!(!eval_bool(&mut rt, "window.__load"));
    assert_eq!(eval_num(&mut rt, "x.readyState"), 4.0);
    assert_eq!(eval_num(&mut rt, "x.status"), 0.0);
}

#[test]
fn xhr_reopen_resets() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "const x = new XMLHttpRequest(); \
         x.open('GET', '/ok'); x.send();",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.readyState"), 4.0);
    assert_eq!(eval_str(&mut rt, "x.responseText"), "hello-xhr");
    eval(&mut rt, "x.open('GET', '/gone');");
    assert_eq!(eval_num(&mut rt, "x.readyState"), 1.0);
    assert_eq!(eval_num(&mut rt, "x.status"), 0.0);
    assert_eq!(eval_str(&mut rt, "x.responseText"), "");
    eval(&mut rt, "x.send();");
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.status"), 404.0);
    assert_eq!(eval_str(&mut rt, "x.responseText"), "not-here");
}

#[test]
fn xhr_timeout_and_credentials_are_stored() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "const x = new XMLHttpRequest(); x.timeout = 5000; x.withCredentials = true;",
    );
    assert_eq!(eval_num(&mut rt, "x.timeout"), 5000.0);
    assert!(eval_bool(&mut rt, "x.withCredentials"));
    // Stored, not enforced: a request still completes.
    eval(&mut rt, "x.open('GET', '/ok'); x.send();");
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.status"), 200.0);
}

#[test]
fn xhr_dispatch_event_and_remove_listener() {
    let (mut rt, _seen) = new_rt();
    eval(
        &mut rt,
        "window.__hits = 0; const x = new XMLHttpRequest(); \
         const fn = () => window.__hits++; \
         x.addEventListener('custom', fn); \
         x.dispatchEvent(new Event('custom')); \
         x.removeEventListener('custom', fn); \
         x.dispatchEvent(new Event('custom'));",
    );
    assert_eq!(eval_num(&mut rt, "window.__hits"), 1.0);
}

/// M152: XHR §3.5.2 step 5 — `setRequestHeader` silently
/// drops forbidden names (no throw, not stored). The canned
/// hook records the headers the request actually carried, so
/// this is the binding-level proof: `Cookie` (both cases) and
/// `Origin` never reach the hook, while `X-Hello` and the
/// non-forbidden `Content-Type` do. The gate (X1–X4) is the
/// wire-level proof — the same-origin send path has no strip,
/// so on the old tree the hook WOULD see the `Cookie`.
#[test]
fn xhr_set_request_header_rejects_forbidden_names_silently() {
    let (mut rt, seen) = new_rt();
    eval(
        &mut rt,
        "const x = new XMLHttpRequest(); x.open('GET', '/ok'); \
         x.setRequestHeader('Cookie', 'x=1'); \
         x.setRequestHeader('cookie', 'y=2'); \
         x.setRequestHeader('Origin', 'https://evil.example'); \
         x.setRequestHeader('DNT', '1'); \
         x.setRequestHeader('X-Hello', 'world'); \
         x.setRequestHeader('Content-Type', 'text/plain'); \
         x.send();",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "x.status"), 200.0);
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1);
    let headers = &seen[0].2;
    assert!(
        headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("x-hello") && v == "world"),
        "X-Hello survives: {headers:?}"
    );
    assert!(
        headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v == "text/plain"),
        "Content-Type survives: {headers:?}"
    );
    assert!(
        !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cookie")),
        "Cookie must not be sent: {headers:?}"
    );
    assert!(
        !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("origin")),
        "Origin must not be sent: {headers:?}"
    );
    assert!(
        !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("dnt")),
        "DNT must not be sent: {headers:?}"
    );
}
