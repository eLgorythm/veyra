//! M47 Phase 4 regression test: after a navigation, the old document
//! root must drop to the probe-only count — the engine must hold no
//! reference to it. The last holder was the dead JS realm's
//! `document` wrapper (a Boa heap object created eagerly by
//! `install_globals`, its native data holding the old root);
//! `setup_js_for` now runs a full Boa heap collection after the old
//! runtime drops, so the wrapper — and the old DOM tree behind it —
//! is freed on the navigation itself instead of lingering until
//! some later GC cycle.

use std::rc::Rc;

use veyra_engine_api::{Config, Engine};

const HTML_A: &str = "<!doctype html><html><head><style>body { margin: 0; } \
    #box { width: 200px; height: 100px; background-color: #ff0000; }</style></head> \
    <body><div id=\"box\">A</div></body></html>";
const HTML_B: &str = "<!doctype html><html><head><style>body { margin: 0; } \
    #box { width: 50px; height: 30px; background-color: #0000ff; }</style></head> \
    <body><div id=\"box\">B</div></body></html>";

#[test]
fn old_root_released_after_navigation() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test-a", HTML_A);
    let _ = engine.computed_styles();
    let root = engine
        .browser_mut()
        .active_tab_mut()
        .document
        .as_ref()
        .unwrap()
        .root
        .clone();
    let html = root
        .borrow()
        .children
        .iter()
        .find(|n| n.borrow().is_element())
        .expect("<html> child")
        .clone();
    let style = engine.computed_styles().entries.first().unwrap().1.clone();

    engine.load_html("test-b", HTML_B);
    let _ = engine.computed_styles();
    // M181: page A is parked in the bfcache (cap 2), so its
    // root is retained by design. Two more navigations evict
    // it; only then must the root be probe-only.
    assert!(Rc::strong_count(&root) > 1, "parked root retained");
    engine.load_html("test-c", HTML_B);
    engine.load_html("test-d", HTML_B);
    let _ = engine.computed_styles();

    // Before the fix this was 2: the probe's handle plus the dead
    // realm's `document` wrapper. Eviction's collection must
    // leave the old root probe-only.
    assert_eq!(
        Rc::strong_count(&root),
        1,
        "old root must be probe-only after navigation"
    );
    // The old styles were already probe-only since Phase 2.
    assert_eq!(
        Rc::strong_count(&style),
        1,
        "old style must be probe-only after navigation"
    );
    // `<html>` follows the root: dropping the probe's root handle
    // must leave it probe-only too — its only other holder is the
    // root's children vec. (Before the fix the root survived via
    // the wrapper, so html stayed at 2 here.)
    drop(root);
    assert_eq!(
        Rc::strong_count(&html),
        1,
        "old html must be probe-only once the root handle is gone"
    );
}
