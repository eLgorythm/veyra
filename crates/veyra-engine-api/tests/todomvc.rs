//! Engine-level TodoMVC diagnosis tests (M89): the H3
//! external-defer end-to-end proof §0.3 says does not exist, and
//! the H2 seam proof that a timer-callback throw is recorded by
//! `Engine::script_errors()` (the runtime-level test at
//! `runtime.rs:3482` already proves the recording inside the
//! runtime — this test proves the Engine seam, not the runtime).
//! No live internet is used.

#![cfg(all(feature = "network", feature = "js"))]

use std::time::{Duration, Instant};

use veyra_dom::traversal::get_element_by_id;
use veyra_engine_api::{Config, Engine};

#[path = "server.rs"]
mod server;
use server::TestServer;

/// Text of the element with `id` in the active document.
fn text_of(engine: &Engine, id: &str) -> Option<String> {
    let doc = engine.browser().active_tab().document.as_ref()?;
    let node = get_element_by_id(&doc.root, id)?;
    Some(veyra_dom::text_content(&node))
}

#[test]
fn external_defer_script_executes_after_inline_in_order() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page-defer.html")).unwrap();
    // Inline (non-defer) runs first, external defer second.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("inline,defer"));
    assert!(engine.script_errors().is_empty());
    assert!(engine.resource_errors().is_empty());
    let urls: Vec<&str> = engine
        .loaded_resources()
        .iter()
        .map(|r| r.url.as_str())
        .collect();
    assert!(
        urls.iter().any(|u| u.ends_with("/defer.js")),
        "{urls:?}"
    );
}

#[test]
fn timer_callback_throw_is_recorded_by_script_errors() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "test-timer-throw",
        "<!DOCTYPE html><html><body><div id=\"t\">ok</div>\
        <script>setTimeout(function () { throw new Error('timer-boom'); }, 0);</script>\
        </body></html>",
    );
    assert!(engine.script_errors().is_empty());
    let start = Instant::now();
    let fired = engine.tick_js(start + Duration::from_millis(100));
    assert!(fired >= 1, "the timer fires: {fired}");
    // The throw is recorded in-engine exactly once, and the
    // engine still works afterwards (the H2 seam — the drivers
    // never read this, see §0.2 of the plan).
    assert_eq!(engine.script_errors().len(), 1);
    assert!(engine.script_errors()[0].message.contains("timer-boom"));
    assert_eq!(text_of(&engine, "t").as_deref(), Some("ok"));
}
