// Web Storage (`localStorage` / `sessionStorage`) tests (M49).
//
// The storage hook is installed manually over a shared
// `StorageMaps` — the same wiring `Engine::setup_js_for` does
// (one maps per engine, hook capturing the tab's context id +
// tab id). Two runtimes sharing one maps simulate reload (new
// realm, same stores); two hooks with different tab ids /
// origins simulate the isolation boundaries. All expected
// strings are hand-computed from the §1 rules in
// `docs/M49_PLAN.md`.

#![cfg(feature = "js")]

use std::cell::RefCell;
use std::rc::Rc;

use veyra_html::parse_document;
use veyra_js::{
    BoaRuntime, JsValue, StorageHook, StorageKind, StorageMaps,
};

const HTML: &str = "<!doctype html><html><head><title>t</title></head><body></body></html>";

fn new_rt(url: &str, maps: &Rc<RefCell<StorageMaps>>, tab: u64) -> BoaRuntime {
    let mut doc = parse_document(HTML).document;
    doc.url = Some(url.to_string());
    let maps2 = maps.clone();
    let hook: StorageHook = Rc::new(move |kind, origin| {
        let mut m = maps2.borrow_mut();
        match kind {
            StorageKind::Local => m.local_store("default", origin),
            StorageKind::Session => m.session_store(tab, origin),
        }
    });
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    rt.set_storage_hook(hook);
    rt
}

fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
    rt.eval(src, "storage_test").expect("eval succeeds")
}

fn eval_str(rt: &mut BoaRuntime, expr: &str) -> String {
    match eval(rt, expr) {
        JsValue::String(s) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(rt: &mut BoaRuntime, expr: &str) -> bool {
    eval_str(rt, &format!("String({expr})")) == "true"
}

fn eval_err(rt: &mut BoaRuntime, src: &str) -> String {
    rt.eval(src, "storage_test").unwrap_err().to_string()
}

// §1 — the full API through a real cascade of calls.
#[test]
fn storage_full_api() {
    let maps = Rc::new(RefCell::new(StorageMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, 1);
    assert_eq!(eval_str(&mut rt, "String(localStorage.length)"), "0");
    assert!(eval_bool(&mut rt, "localStorage.getItem('nope') === null"));
    assert!(eval_bool(&mut rt, "localStorage.key(0) === null"));
    eval(&mut rt, "localStorage.setItem('b', '2')");
    eval(&mut rt, "localStorage.setItem('a', '1')");
    assert_eq!(eval_str(&mut rt, "String(localStorage.length)"), "2");
    assert_eq!(eval_str(&mut rt, "localStorage.getItem('a')"), "1");
    assert_eq!(eval_str(&mut rt, "localStorage.key(0)"), "b");
    assert_eq!(eval_str(&mut rt, "localStorage.key(1)"), "a");
    assert!(eval_bool(&mut rt, "localStorage.key(2) === null"));
    assert!(eval_bool(&mut rt, "localStorage.key(-1) === null"));
    // Update in place keeps insertion order.
    eval(&mut rt, "localStorage.setItem('b', '22')");
    assert_eq!(eval_str(&mut rt, "localStorage.key(0)"), "b");
    assert_eq!(eval_str(&mut rt, "localStorage.getItem('b')"), "22");
    // Args are stringified.
    eval(&mut rt, "localStorage.setItem(42, 7)");
    assert_eq!(eval_str(&mut rt, "localStorage.getItem('42')"), "7");
    eval(&mut rt, "localStorage.removeItem('42')");
    assert!(eval_bool(&mut rt, "localStorage.getItem('42') === null"));
    assert_eq!(eval_str(&mut rt, "String(localStorage.length)"), "2");
    eval(&mut rt, "localStorage.clear()");
    assert_eq!(eval_str(&mut rt, "String(localStorage.length)"), "0");
    assert!(eval_bool(&mut rt, "localStorage.getItem('a') === null"));
}

// §1 — `Object.keys` enumeration + indexed assignment, the
// load-bearing shape for Playwright's StorageScript collect.
#[test]
fn storage_object_keys_and_indexed() {
    let maps = Rc::new(RefCell::new(StorageMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, 1);
    assert!(eval_bool(&mut rt, "!('foo' in localStorage)"));
    eval(&mut rt, "localStorage.setItem('foo', 'bar')");
    eval(&mut rt, "localStorage.setItem('baz', 'qux')");
    assert_eq!(
        eval_str(&mut rt, "JSON.stringify(Object.keys(localStorage))"),
        "[\"foo\",\"baz\"]"
    );
    assert!(eval_bool(&mut rt, "'foo' in localStorage"));
    assert_eq!(eval_str(&mut rt, "localStorage.foo"), "bar");
    // Indexed assignment writes through the store.
    eval(&mut rt, "localStorage.foo = 'changed'");
    assert_eq!(eval_str(&mut rt, "localStorage.getItem('foo')"), "changed");
    assert_eq!(eval_str(&mut rt, "localStorage.foo"), "changed");
    // Removing deletes the accessor: the key leaves Object.keys.
    eval(&mut rt, "localStorage.removeItem('foo')");
    assert_eq!(
        eval_str(&mut rt, "JSON.stringify(Object.keys(localStorage))"),
        "[\"baz\"]"
    );
    assert!(eval_bool(&mut rt, "!('foo' in localStorage)"));
    // clear() deletes every accessor.
    eval(&mut rt, "localStorage.clear()");
    assert_eq!(
        eval_str(&mut rt, "JSON.stringify(Object.keys(localStorage))"),
        "[]"
    );
    // Identity: the same object every access.
    assert!(eval_bool(&mut rt, "localStorage === localStorage"));
    assert!(eval_bool(&mut rt, "sessionStorage === sessionStorage"));
    assert!(eval_bool(&mut rt, "localStorage !== sessionStorage"));
}

// §1 — indexed assignment to a key NEVER set via `setItem`.
// (Regression: the per-key-accessor design created a plain
// data property here, so `getItem` returned null. The Proxy's
// `set` trap writes through to the store.)
#[test]
fn storage_indexed_assignment_new_key() {
    let maps = Rc::new(RefCell::new(StorageMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, 1);
    eval(&mut rt, "localStorage.fresh = 'v'");
    assert_eq!(eval_str(&mut rt, "localStorage.getItem('fresh')"), "v");
    assert_eq!(eval_str(&mut rt, "localStorage.fresh"), "v");
    assert_eq!(eval_str(&mut rt, "String(localStorage.length)"), "1");
    assert_eq!(
        eval_str(&mut rt, "JSON.stringify(Object.keys(localStorage))"),
        "[\"fresh\"]"
    );
    assert!(eval_bool(&mut rt, "'fresh' in localStorage"));
    // The key survives into a new realm (reload model) as a
    // store entry, not a per-realm property.
    drop(rt);
    let mut rt2 = new_rt("http://127.0.0.1:9001/", &maps, 1);
    assert_eq!(eval_str(&mut rt2, "localStorage.getItem('fresh')"), "v");
    assert_eq!(
        eval_str(&mut rt2, "JSON.stringify(Object.keys(localStorage))"),
        "[\"fresh\"]"
    );
}

// §1 — `delete localStorage.k` removes the entry from the
// store (not just the JS property): `getItem`, `length`,
// `Object.keys` and `in` all agree afterwards.
// (Regression: the per-key-accessor design deleted only the
// accessor, leaving the entry in the store.)
#[test]
fn storage_delete_removes_from_store() {
    let maps = Rc::new(RefCell::new(StorageMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, 1);
    eval(&mut rt, "localStorage.setItem('a', '1')");
    eval(&mut rt, "localStorage.setItem('b', '2')");
    eval(&mut rt, "delete localStorage.a");
    assert!(eval_bool(&mut rt, "localStorage.getItem('a') === null"));
    assert_eq!(eval_str(&mut rt, "String(localStorage.length)"), "1");
    assert_eq!(
        eval_str(&mut rt, "JSON.stringify(Object.keys(localStorage))"),
        "[\"b\"]"
    );
    assert!(eval_bool(&mut rt, "!('a' in localStorage)"));
    // Deleting a missing key is a silent no-op.
    assert!(eval_bool(&mut rt, "delete localStorage.nope"));
}

// §1 — sessionStorage is a different store; a different tab id
// (same maps, same origin) sees an empty session store but the
// same local store; a different origin sees empty locals.
#[test]
fn storage_isolation() {
    let maps = Rc::new(RefCell::new(StorageMaps::new()));
    let mut rt1 = new_rt("http://127.0.0.1:9001/", &maps, 1);
    eval(&mut rt1, "localStorage.setItem('k', 'local')");
    eval(&mut rt1, "sessionStorage.setItem('k', 'session')");
    assert_eq!(eval_str(&mut rt1, "sessionStorage.getItem('k')"), "session");
    assert_eq!(eval_str(&mut rt1, "localStorage.getItem('k')"), "local");

    // New tab (tab 2), same origin, same maps: local survives,
    // session does not.
    let mut rt2 = new_rt("http://127.0.0.1:9001/", &maps, 2);
    assert_eq!(eval_str(&mut rt2, "localStorage.getItem('k')"), "local");
    assert!(eval_bool(&mut rt2, "sessionStorage.getItem('k') === null"));

    // Different origin, same tab: both empty.
    let mut rt3 = new_rt("http://127.0.0.1:9002/", &maps, 1);
    assert!(eval_bool(&mut rt3, "localStorage.getItem('k') === null"));
    assert!(eval_bool(&mut rt3, "sessionStorage.getItem('k') === null"));
}

// §1 — a new realm over the same maps (reload model) sees the
// stores: local AND session both survive a reload in the same
// tab.
#[test]
fn storage_persists_across_realms_same_tab() {
    let maps = Rc::new(RefCell::new(StorageMaps::new()));
    let mut rt1 = new_rt("http://127.0.0.1:9001/", &maps, 1);
    eval(&mut rt1, "localStorage.setItem('a', '1')");
    eval(&mut rt1, "sessionStorage.setItem('b', '2')");
    drop(rt1);
    let mut rt2 = new_rt("http://127.0.0.1:9001/", &maps, 1);
    assert_eq!(eval_str(&mut rt2, "localStorage.getItem('a')"), "1");
    assert_eq!(eval_str(&mut rt2, "sessionStorage.getItem('b')"), "2");
    assert_eq!(
        eval_str(&mut rt2, "JSON.stringify(Object.keys(localStorage))"),
        "[\"a\"]"
    );
}

// §1 — opaque origin: accessing either global throws
// `SecurityError` (a `TypeError` carrying the name, the M24
// precedent — Veyra has no `DOMException` class).
#[test]
fn storage_opaque_origin_throws() {
    let mut rt = BoaRuntime::new_empty().expect("runtime builds");
    let err = eval_err(&mut rt, "localStorage");
    assert!(
        err.contains("SecurityError"),
        "localStorage on about:blank: {err}"
    );
    let err = eval_err(&mut rt, "sessionStorage");
    assert!(
        err.contains("SecurityError"),
        "sessionStorage on about:blank: {err}"
    );
    // `typeof` on the throwing getter propagates the throw.
    let err = eval_err(&mut rt, "typeof localStorage");
    assert!(err.contains("SecurityError"), "typeof: {err}");
}

// §1 — no hook at all: same `TypeError` class as the other
// hook-gated bindings, never a fake empty store.
#[test]
fn storage_no_hook_throws() {
    let mut doc = parse_document(HTML).document;
    doc.url = Some("http://127.0.0.1:9001/".to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime builds");
    let err = eval_err(&mut rt, "localStorage.getItem('a')");
    assert!(
        err.contains("no storage hook"),
        "no-hook localStorage: {err}"
    );
}

// §1 — quota: one value over 5 MiB throws `QuotaExceededError`
// and leaves the store unchanged; smaller values still work.
#[test]
fn storage_quota_throws() {
    let maps = Rc::new(RefCell::new(StorageMaps::new()));
    let mut rt = new_rt("http://127.0.0.1:9001/", &maps, 1);
    eval(&mut rt, "localStorage.setItem('small', 'ok')");
    let err = eval_err(
        &mut rt,
        "localStorage.setItem('big', 'x'.repeat(5 * 1024 * 1024 + 1))",
    );
    assert!(
        err.contains("QuotaExceededError"),
        "quota throw: {err}"
    );
    assert!(eval_bool(&mut rt, "localStorage.getItem('big') === null"));
    assert_eq!(eval_str(&mut rt, "localStorage.getItem('small')"), "ok");
    assert_eq!(eval_str(&mut rt, "String(localStorage.length)"), "1");
}
