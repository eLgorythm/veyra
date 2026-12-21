//! Resource behavior without the `network` feature (M8): the
//! loader still collects external resources, but every fetch fails
//! at the `NullClient` — the failure is recorded, the page renders,
//! and inline scripts still run. Run with e.g.
//! `cargo test -p veyra-engine-api --no-default-features
//! --features js,skia,resources --test resources_no_network`.

#![cfg(all(not(feature = "network"), feature = "resources"))]

use veyra_dom::traversal::get_element_by_id;
use veyra_engine_api::{Config, Engine};

fn text_of(engine: &Engine, id: &str) -> Option<String> {
    let doc = engine.browser().active_tab().document.as_ref()?;
    let node = get_element_by_id(&doc.root, id)?;
    Some(veyra_dom::text_content(&node))
}

#[test]
#[cfg(feature = "js")]
fn external_resources_skipped_and_recorded_without_network() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><head><link rel=\"stylesheet\" href=\"/style.css\">\
        <script src=\"/app.js\"></script></head><body>\
        <div id=\"t\">Hello</div><img src=\"/img.png\">\
        <script>document.getElementById('t').textContent='World';</script>\
        </body></html>",
    );
    // Inline script ran; external resources were attempted and
    // recorded as failures (no client to fetch with).
    assert_eq!(text_of(&engine, "t").as_deref(), Some("World"));
    assert!(engine.loaded_resources().is_empty());
    assert_eq!(engine.resource_errors().len(), 3);
    assert_eq!(engine.resource_stats().failed, 3);
    // The page still renders (image as placeholder).
    assert_eq!(engine.paint().count_kind("ImagePlaceholder"), 1);
}

#[test]
#[cfg(feature = "js")]
fn external_module_skipped_and_recorded_without_network() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><head>\
        <script type=\"module\" src=\"/mod.js\"></script></head><body>\
        <div id=\"t\">Hello</div>\
        <script type=\"module\">document.getElementById('t').textContent = 'inline-mod';</script>\
        <script>document.getElementById('t').textContent += '+classic';</script>\
        </body></html>",
    );
    // The inline module ran (no fetch needed) and so did the
    // inline classic script; the external module was attempted,
    // recorded as a failure, and skipped.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("inline-mod+classic"));
    assert!(engine.loaded_resources().is_empty());
    assert_eq!(engine.resource_errors().len(), 1);
    assert!(engine.resource_errors()[0].url.ends_with("/mod.js"));
    assert_eq!(engine.resource_stats().failed, 1);
}
