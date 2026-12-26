//! Engine-level `navigationCommitted` milestone tests (M98):
//! the commit signal fires at the engine's commit point —
//! `load_html_impl` top and the local-scheme `navigate()`
//! path — with the FINAL url and the navigation's loader id,
//! and never for a failed navigation (Started only). No live
//! internet is used (the failure case is a closed loopback
//! port, so the fetch fails fast on connection refused).

#![cfg(all(feature = "network", feature = "js"))]

use std::cell::RefCell;
use std::rc::Rc;

use veyra_engine_api::{Config, Engine, NavigationMilestone};

/// One recorded milestone: (kind, loader_id, url).
type Seen = Rc<RefCell<Vec<(String, String, String)>>>;

fn hook_sink() -> (Seen, impl FnMut(NavigationMilestone)) {
    let seen: Seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    let hook = move |m: NavigationMilestone| {
        let (kind, loader_id, url) = match m {
            NavigationMilestone::Started { loader_id, url } => {
                ("Started".to_string(), loader_id, url)
            }
            NavigationMilestone::Committed { loader_id, url } => {
                ("Committed".to_string(), loader_id, url)
            }
            NavigationMilestone::DomContentLoaded { loader_id, url } => {
                ("DomContentLoaded".to_string(), loader_id, url)
            }
            NavigationMilestone::DocumentNetwork { .. }
            | NavigationMilestone::NetworkEvents { .. }
            | NavigationMilestone::DownloadWillBegin { .. }
            | NavigationMilestone::DownloadEnd { .. } => {
                ("Network".to_string(), String::new(), String::new())
            }
        };
        sink.borrow_mut().push((kind, loader_id, url));
    };
    (seen, hook)
}

#[test]
fn load_html_fires_committed_only_with_final_url() {
    let mut engine = Engine::new(Config::default());
    let (seen, hook) = hook_sink();
    engine.set_navigation_hook(Some(Box::new(hook)));
    // Mint a loader id first (a navigate does that); the
    // direct `load_html` then commits under the same id.
    engine.navigate("about:blank").unwrap();
    let loader = seen.borrow()[1].1.clone();
    assert!(!loader.is_empty(), "the navigate minted a loader id");
    seen.borrow_mut().clear();
    engine.load_html(
        "test-committed",
        "<!DOCTYPE html><html><head><title>t</title></head><body>hi</body></html>",
    );
    let seen = seen.borrow();
    let committed: Vec<_> = seen
        .iter()
        .filter(|(k, _, _)| k == "Committed")
        .collect();
    assert_eq!(committed.len(), 1, "exactly one Committed: {seen:?}");
    assert_eq!(committed[0].1, loader, "loader id is the navigate's");
    assert_eq!(committed[0].2, "test-committed");
    assert!(
        !seen.iter().any(|(k, _, _)| k == "Started"),
        "load_html fires no Started: {seen:?}"
    );
}

#[test]
fn local_navigate_fires_started_then_committed_same_loader() {
    let mut engine = Engine::new(Config::default());
    let (seen, hook) = hook_sink();
    engine.set_navigation_hook(Some(Box::new(hook)));
    engine.navigate("about:blank").unwrap();
    let seen = seen.borrow();
    let kinds: Vec<&str> = seen.iter().map(|(k, _, _)| k.as_str()).collect();
    // Started, Committed, then DCL (Network entries cannot
    // appear on the local path).
    assert_eq!(kinds, ["Started", "Committed", "DomContentLoaded"], "{seen:?}");
    assert_eq!(seen[0].1, seen[1].1, "same loader id");
    assert!(!seen[0].1.is_empty(), "loader id is minted");
    assert_eq!(seen[0].2, "about:blank", "Started carries the requested url");
    assert_eq!(seen[1].2, "about:blank", "Committed carries the final url");
}

#[test]
fn failed_navigation_fires_started_but_no_committed() {
    let mut engine = Engine::new(Config::default());
    let (seen, hook) = hook_sink();
    engine.set_navigation_hook(Some(Box::new(hook)));
    // Closed loopback port: the fetch fails fast on
    // connection refused, no response is ever received.
    let err = engine.navigate("http://127.0.0.1:1/").unwrap_err();
    let _ = err;
    let seen = seen.borrow();
    assert!(
        seen.iter().any(|(k, _, _)| k == "Started"),
        "a failed navigation still fires Started: {seen:?}"
    );
    assert!(
        !seen.iter().any(|(k, _, _)| k == "Committed"),
        "a failed navigation must NOT fire Committed: {seen:?}"
    );
}
