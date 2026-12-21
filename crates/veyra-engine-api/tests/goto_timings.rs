//! M72: `NavigationTimings` — the per-phase goto timers are
//! instrumentation only. This pins the contract: no timings
//! before the first navigation, every phase recorded on a
//! resource page, phases disjoint (sum <= total), a failed
//! navigation leaves the previous reading in place, and a
//! local-scheme load (unarmed path) does not publish timings.
//! No live internet is used (local `TestServer` only).

#![cfg(all(feature = "network", feature = "js", feature = "resources"))]

use std::time::Duration;

use veyra_engine_api::{Config, Engine};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn sum_phases(t: veyra_engine_api::NavigationTimings) -> Duration {
    // `images_total` already includes the batch-2 fetch, so
    // `subresource_batch2` is NOT added again.
    t.document_fetch
        + t.parse
        + t.setup_js
        + t.style
        + t.subresource_batch1
        + t.preload_join
        + t.images_total
        + t.js
}

#[test]
fn timings_none_before_first_navigation() {
    let mut engine = Engine::new(Config::default());
    assert!(engine.navigation_timings().is_none());
    // A failed navigation records nothing either.
    let srv = TestServer::start();
    let err = engine.navigate(&srv.url("/plain")).unwrap_err();
    assert!(matches!(
        err,
        veyra_engine_api::NavigationError::UnsupportedContentType(_)
    ));
    assert!(engine.navigation_timings().is_none());
}

#[test]
fn timings_recorded_for_simple_page() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(&srv.url("/ok")).unwrap();
    assert_eq!(title, "Local OK");
    let t = engine
        .navigation_timings()
        .expect("timings after a successful navigation");
    assert!(t.total > Duration::ZERO);
    assert!(t.document_fetch > Duration::ZERO);
    assert!(t.parse > Duration::ZERO);
    // `computed_styles` always runs once, even with no sheets.
    assert!(t.style > Duration::ZERO);
    // A fresh `BoaRuntime` is built on every load.
    assert!(t.setup_js > Duration::ZERO);
    // No subresources on /ok: the batch calls still run (and
    // are timed — ~10 µs of call overhead), but they fetch
    // nothing, so they stay far below any real fetch.
    let idle = Duration::from_millis(1);
    assert!(t.subresource_batch1 < idle);
    assert!(t.subresource_batch2 < idle);
    assert!(t.images_total < idle);
    // …and the phases are disjoint sub-intervals of the total.
    assert!(sum_phases(t) <= t.total);
}

#[test]
fn timings_recorded_for_resource_page() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/page.html")).unwrap();
    let t = engine
        .navigation_timings()
        .expect("timings after a successful navigation");
    assert!(t.total > Duration::ZERO);
    assert!(t.document_fetch > Duration::ZERO);
    assert!(t.parse > Duration::ZERO);
    assert!(t.style > Duration::ZERO);
    // /page.html fetches a stylesheet + a script (batch 1)…
    assert!(t.subresource_batch1 > Duration::ZERO);
    // …and an image (batch 2, inside `load_images`).
    assert!(t.subresource_batch2 > Duration::ZERO);
    assert!(t.images_total >= t.subresource_batch2);
    // …and runs the page's script.
    assert!(t.js > Duration::ZERO);
    assert!(sum_phases(t) <= t.total);
    // The second navigation re-arms: a fresh reading replaces
    // the old one instead of accumulating into it.
    engine.navigate(&srv.url("/ok")).unwrap();
    let t2 = engine.navigation_timings().expect("timings again");
    assert!(t2.subresource_batch1 < Duration::from_millis(1));
    assert!(t2.total > Duration::ZERO);
}

#[test]
fn local_scheme_load_does_not_publish_timings() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).unwrap();
    let before = engine.navigation_timings().expect("timings");
    engine.navigate("data:text/html,<title>Local</title>").unwrap();
    let after = engine.navigation_timings().expect("timings kept");
    assert_eq!(after.total, before.total);
    assert_eq!(after.document_fetch, before.document_fetch);
}
