//! `document.readyState` transitions + `a.href` at the engine
//! level (M80).
//!
//! The bare-runtime state machine lives in `veyra-js`
//! tests/readystate_anchor.rs; these tests prove the engine
//! drives it from the navigate path: scripts run while the
//! document is `"interactive"` (DCL already fired), a loaded
//! document reads `"complete"`, and a failed navigation leaves
//! the old document's state alone (no faked `"complete"`).

use veyra_engine_api::{Config, Engine, JsValue};
#[cfg(all(feature = "js", feature = "network"))]
use veyra_engine_api::{HttpClient, HttpResponse, NetConfig, NetError};

fn eval_str(engine: &mut Engine, src: &str) -> String {
    match engine.evaluate_js(src).expect("eval succeeds") {
        JsValue::String(s) => s,
        other => panic!("{src} is not a string: {other:?}"),
    }
}

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body>\
    <a id=\"abs\" href=\"https://example.com/x\">abs</a>\
    <a id=\"rel\" href=\"/x\">rel</a>\
    <a id=\"nohref\">nohref</a>hi</body></html>";

#[test]
#[cfg(feature = "js")]
fn load_html_is_complete_after_load() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("http://127.0.0.1/page.html", HTML);
    assert_eq!(eval_str(&mut engine, "document.readyState"), "complete");
    assert!(engine.script_errors().is_empty());
}

#[test]
#[cfg(feature = "js")]
fn script_runs_while_interactive() {
    // Scripts run after DOMContentLoaded (M44 early DCL): a
    // script that reads readyState sees `"interactive"`, not
    // `"loading"` — the parse-time `"loading"` is not
    // observable by page script in this engine (deferred
    // script execution; see the eval doc).
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1/page.html",
        "<!doctype html><html><head><script>document.title = document.readyState;</script></head><body>hi</body></html>",
    );
    assert!(engine.script_errors().is_empty());
    // The script stored the DCL-time state in the title element;
    // `Engine::document_title()` reads the tab's parse-time title
    // field (not synced back from JS), so read it back through
    // `document.title` in evaluate instead.
    assert_eq!(eval_str(&mut engine, "document.title"), "interactive");
    assert_eq!(eval_str(&mut engine, "document.readyState"), "complete");
}

#[test]
#[cfg(feature = "js")]
fn anchor_href_resolves_against_document_url() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("http://127.0.0.1/a/b/page.html", HTML);
    assert_eq!(
        eval_str(&mut engine, "document.querySelector('#abs').href"),
        "https://example.com/x"
    );
    assert_eq!(
        eval_str(&mut engine, "document.querySelector('#rel').href"),
        "http://127.0.0.1/x"
    );
    assert_eq!(
        eval_str(&mut engine, "document.querySelector('#nohref').href"),
        ""
    );
}

/// An `HttpClient` that refuses every fetch (connection
/// refused, deterministically — no real socket, no timeout).
/// Used to prove a failed navigation never fakes a load.
#[cfg(all(feature = "js", feature = "network"))]
struct RefusingClient {
    config: NetConfig,
}

#[cfg(all(feature = "js", feature = "network"))]
impl HttpClient for RefusingClient {
    fn fetch(&mut self, _context: &str, _url: &str) -> Result<HttpResponse, NetError> {
        Err(NetError::Connect("refusing client: connection refused".to_string()))
    }

    fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch(context, url)
    }

    fn fetch_raw(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch(context, url)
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

#[test]
#[cfg(all(feature = "js", feature = "network"))]
fn failed_navigation_keeps_old_readystate() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("http://127.0.0.1/page.html", HTML);
    assert_eq!(eval_str(&mut engine, "document.readyState"), "complete");
    engine.set_http_client(Box::new(RefusingClient { config: NetConfig::default() }));
    let err = engine.navigate("http://127.0.0.1:9/").unwrap_err();
    let _ = err;
    // The failed load leaves the old document in place — its
    // readyState stays `"complete"`, and the title is untouched.
    // A failed load is not a completed load: no fake transition.
    assert_eq!(eval_str(&mut engine, "document.readyState"), "complete");
    assert_eq!(engine.document_title(), "t");
}
