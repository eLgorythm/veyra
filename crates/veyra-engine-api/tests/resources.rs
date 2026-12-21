//! Engine-level resource tests (M8): external stylesheets,
//! external scripts, images and `fetch()` against the local test
//! server. No live internet is used.
//!
//! The ROADMAP Phase 4 exit test lives here: a page whose async
//! IIFE fetches same-origin JSON and renders it into the DOM.

#![cfg(all(feature = "network", feature = "resources"))]

use std::time::Instant;

use veyra_dom::traversal::get_element_by_id;
use veyra_engine_api::{Config, Engine, PaintColor};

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
fn external_css_applies_in_pixels() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    assert!(engine.resource_errors().is_empty() || {
        // Only the /missing.css 404 is expected (see below).
        engine.resource_errors().len() == 1
    });
    // The external sheet's rule painted #box blue 20×20 at the
    // top-left (after the #t line): pixel (10, 30) is inside it.
    let frame = engine.composite_now();
    assert_eq!(
        frame.pixmap.pixel(10, 30).unwrap(),
        PaintColor::new(0, 0, 255, 255),
        "external stylesheet rule must paint #box blue"
    );
}

#[test]
fn external_script_mutates_dom_in_document_order() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    // The external script (in <head>, before the inline body
    // content) ran: #t reads 'external', not 'inline'.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("external"));
    assert!(engine.script_errors().is_empty());
    // The external script is in the loaded list with its final URL.
    assert!(engine
        .loaded_resources()
        .iter()
        .any(|r| r.url == srv.url("/app.js") && r.status == 200));
}

#[test]
fn external_404_does_not_stop_the_page() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    // /missing.css 404s: recorded, page still renders, the
    // external script after it still ran.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("external"));
    assert_eq!(engine.resource_errors().len(), 1);
    assert!(engine.resource_errors()[0].url.ends_with("/missing.css"));
    assert_eq!(engine.resource_stats().failed, 1);
    assert!(engine.resource_stats().loaded >= 3); // css + js + img
}

#[test]
fn external_image_decodes_and_paints() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    // The <img> reached the display list as a decoded Image item
    // (not a placeholder), at its 100×100 layout box.
    let list = engine.paint();
    assert_eq!(list.count_kind("Image"), 1);
    assert_eq!(list.count_kind("ImagePlaceholder"), 0);
    // Sample the centre of the Image item's own rect: the
    // gradient PNG's source pixel (50,50) is R=127 G=127 B=128,
    // and the img is laid out 100×100 (1:1 scale).
    let mut rect = None;
    for item in &list.items {
        if let veyra_engine_api::DisplayItem::Image { rect: r, .. } = item {
            rect = Some(*r);
        }
    }
    let rect = rect.expect("Image item in display list");
    let frame = engine.composite_now();
    let px = frame
        .pixmap
        .pixel((rect.x + rect.width / 2.0) as u32, (rect.y + rect.height / 2.0) as u32)
        .unwrap();
    assert_eq!(px.r, 127, "decoded image red channel at centre");
    assert_eq!(px.g, 127, "decoded image green channel at centre");
    assert_eq!(px.b, 128, "decoded image blue channel at centre");
}

#[test]
fn background_image_is_painted() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let page = format!(
        "<!DOCTYPE html><html><head></head><body style=\"margin:0\"><div style=\"width:40px;height:40px;background-image:url({})\"></div></body></html>",
        srv.url("/img.png")
    );
    engine.load_html(&srv.url("/bg.html"), &page);
    let list = engine.paint();
    assert_eq!(list.count_kind("Image"), 1, "background-image must become an Image item");
}

#[test]
#[cfg(feature = "js")]
fn fetch_same_origin_renders_fetched_content() {
    // ROADMAP Phase 4 exit test: an async IIFE fetches
    // same-origin JSON and renders it into the DOM. Top-level
    // await in a classic script is a SyntaxError in Boa, so the
    // page uses an async IIFE + .then chain. The promise jobs
    // drain during `run_scripts`, so the mutation is already
    // visible when `navigate` returns; `tick_js` is a harmless
    // extra drain.
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page-fetch.html")).unwrap();
    // M208: fetch is truly async now — poll ticks until the
    // in-flight request settles and renders (bounded).
    for _ in 0..500 {
        let _ = engine.tick_js(Instant::now());
        if text_of(&engine, "t").as_deref() == Some("{\"msg\":\"fetched\"}") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        text_of(&engine, "t").as_deref(),
        Some("{\"msg\":\"fetched\"}"),
        "fetched JSON text must render into #t"
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
#[cfg(feature = "js")]
fn fetch_cross_origin_rejects_and_fetch_404_is_a_response() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    // Cross-origin: a different port is a different origin.
    // 404: same origin, missing route — a Response with ok=false.
    let html = format!(
        "<!DOCTYPE html><html><body><div id=\"t\">?</div><script>\
        fetch('http://127.0.0.1:9/x').then(function(){{document.getElementById('t').textContent='cross-ok';}},function(e){{document.getElementById('t').textContent='cross:'+e.name;}});\
        fetch('{}nope').then(function(r){{document.getElementById('t').textContent+='|404:'+r.status+':'+r.ok;}});\
        </script></body></html>",
        srv.url("")
    );
    engine.load_html(&srv.url("/x.html"), &html);
    // M208: async fetch — poll ticks until both settle.
    for _ in 0..500 {
        let _ = engine.tick_js(Instant::now());
        if text_of(&engine, "t").as_deref() == Some("cross:TypeError|404:404:false") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        text_of(&engine, "t").as_deref(),
        Some("cross:TypeError|404:404:false"),
        "cross-origin must reject TypeError; same-origin 404 is a Response"
    );
}

#[test]
#[cfg(feature = "js")]
fn url_object_fields() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let html = format!(
        "<!DOCTYPE html><html><body><div id=\"t\">?</div><script>\
        var u = new URL('/a/b?x=1', '{}');\
        document.getElementById('t').textContent = u.protocol + '|' + u.hostname + '|' + u.pathname + '|' + u.search;\
        </script></body></html>",
        srv.url("")
    );
    engine.load_html(&srv.url("/u.html"), &html);
    assert_eq!(
        text_of(&engine, "t").as_deref(),
        Some("http:|127.0.0.1|/a/b|?x=1")
    );
}

#[test]
fn clear_data_drops_images_and_cache() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    assert_eq!(engine.paint().count_kind("Image"), 1);
    engine.clear_data();
    // After clearing, the page re-renders without decoded images
    // (placeholders) until the next load.
    assert_eq!(engine.paint().count_kind("Image"), 0);
    assert_eq!(engine.paint().count_kind("ImagePlaceholder"), 1);
    assert!(engine.loaded_resources().is_empty());
    assert!(engine.resource_errors().is_empty());
}
