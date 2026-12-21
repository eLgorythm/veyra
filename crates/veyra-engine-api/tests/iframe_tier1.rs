//! Iframe Tier 1 (M179): nested browsing context engine tests —
//! srcdoc/about:blank children load with their own runtime,
//! contentDocument/contentWindow resolve, removal discards.

#![cfg(feature = "js")]

use veyra_engine_api::{Config, Engine, JsValue};

fn eval_string(engine: &mut Engine, source: &str) -> String {
    match engine.evaluate_js(source) {
        Ok(JsValue::String(s)) => s,
        other => panic!("evaluate {source:?} -> {other:?}"),
    }
}

#[test]
fn srcdoc_child_loads_and_runs_scripts() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://example.test/",
        "<title>Main</title><body>\
         <iframe id=\"f\" srcdoc=\"<title>Kid</title><p>hi</p>\
         <script>window.__ran = 40 + 2;</script>\"></iframe></body>",
    );
    assert_eq!(
        eval_string(
            &mut engine,
            "document.getElementById('f').contentDocument.title + '|' + \
             document.getElementById('f').contentWindow.__ran",
        ),
        "Kid|42"
    );
    let frames = engine.list_frames(engine.browser().active_tab().id);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].url, "about:srcdoc");
}

#[test]
fn blank_child_and_removal_discards() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://example.test/",
        "<body><iframe id=\"b\"></iframe></body>",
    );
    assert_eq!(
        eval_string(
            &mut engine,
            "document.getElementById('b').contentDocument.URL + '|' + window.length",
        ),
        "about:blank|1"
    );
    eval_string(
        &mut engine,
        "document.getElementById('b').remove(); 'removed'",
    );
    assert_eq!(eval_string(&mut engine, "String(window.length)"), "0");
    assert!(engine
        .list_frames(engine.browser().active_tab().id)
        .is_empty());
    // A destroyed event was recorded for the actor.
    assert!(engine
        .take_frame_events()
        .iter()
        .any(|e| matches!(e, veyra_engine_api::FrameEvent::Destroyed { .. })));
}

#[test]
fn load_event_fires_and_src_setter_reloads() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://example.test/",
        "<script>window.__loads = 0;</script><body>\
         <iframe id=\"f\" onload=\"window.__loads += 1\" \
         srcdoc=\"<p>one</p>\"></iframe></body>",
    );
    assert_eq!(eval_string(&mut engine, "String(window.__loads)"), "1");
    eval_string(
        &mut engine,
        "document.getElementById('f').srcdoc = '<p>two</p>'; 'set'",
    );
    assert_eq!(
        eval_string(
            &mut engine,
            "document.getElementById('f').contentDocument.body.textContent.trim() + \
             '|' + window.__loads",
        ),
        "two|2"
    );
}
