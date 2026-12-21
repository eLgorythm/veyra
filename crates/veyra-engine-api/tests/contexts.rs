//! M42: browser-context isolation at the engine level — the
//! registry, per-context cookie jars (via navigation), and the
//! (context, URL) stylesheet/script memos. No live internet:
//! the local test server personalizes its responses by cookie.
//!
//! The CDP/BiDi wire shapes (Storage.*, storage.*) are tested
//! in `veyra-devtools` / `veyra-bidi`; this file proves the
//! engine underneath them.

#![cfg(feature = "network")]

use std::time::SystemTime;
use veyra_engine_api::{Config, CookieInput, Engine, JsValue};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

/// Navigate the ACTIVE tab to `/set?c=X` (sets
/// `session=X` in that tab's context jar), then to
/// `/page-personal` (loads the cookie-personalized sheet +
/// script). Returns nothing — the caller reads the results.
fn load_personal_page(engine: &mut Engine, srv: &TestServer, c: &str) {
    engine.navigate(&srv.url(&format!("/set?c={c}"))).unwrap();
    engine.navigate(&srv.url("/page-personal")).unwrap();
}

fn cookie_input(name: &str, value: &str, domain: &str) -> CookieInput {
    CookieInput {
        name: name.to_string(),
        value: value.to_string(),
        domain: Some(domain.to_string()),
        host_only: false,
        path: "/".to_string(),
        expires: None,
        secure: false,
        http_only: false,
        same_site: None,
    }
}

#[test]
fn registry_create_dispose_list() {
    let mut engine = Engine::new(Config::default());
    assert_eq!(engine.list_browser_contexts(), vec!["default"]);
    assert!(engine.context_exists("default"));
    // M202 H12: context ids are random-seeded, not ctx-1/ctx-2.
    let a = engine.create_browser_context();
    assert!(a.starts_with("ctx-") && a != "ctx-1", "random ctx id: {a}");
    let b = engine.create_browser_context();
    assert!(b.starts_with("ctx-") && b != a, "distinct ctx id: {b}");
    assert_eq!(
        engine.list_browser_contexts(),
        vec!["default".to_string(), a.clone(), b.clone()]
    );
    assert!(engine.dispose_browser_context(&a).is_ok());
    assert_eq!(engine.list_browser_contexts(), vec!["default".to_string(), b]);
    assert!(!engine.context_exists(&a));
}

#[test]
fn default_cannot_be_disposed() {
    let mut engine = Engine::new(Config::default());
    let err = engine.dispose_browser_context("default").unwrap_err();
    assert!(err.contains("default"), "err: {err}");
    assert_eq!(engine.list_browser_contexts(), vec!["default"]);
}

#[test]
fn unknown_dispose_errors() {
    let mut engine = Engine::new(Config::default());
    assert!(engine.dispose_browser_context("ctx-9").is_err());
    assert!(engine.dispose_browser_context("").is_err());
}

#[test]
fn active_context_id_follows_tab() {
    let mut engine = Engine::new(Config::default());
    assert_eq!(engine.active_context_id(), "default");
    let ctx = engine.create_browser_context();
    let tab_a = engine.browser_mut().new_tab_in_context(&ctx);
    assert_eq!(engine.active_context_id(), ctx);
    let default_id = engine
        .browser()
        .tabs()
        .iter()
        .find(|t| t.browser_context_id == "default")
        .unwrap()
        .id;
    assert!(engine.browser_mut().switch_to_tab(default_id));
    assert_eq!(engine.active_context_id(), "default");
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(engine.active_context_id(), ctx);
}

#[test]
fn dispose_closes_its_tabs() {
    let mut engine = Engine::new(Config::default());
    let ctx = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx);
    engine.browser_mut().new_tab_in_context(&ctx);
    assert_eq!(engine.browser().tabs().len(), 3);
    assert!(engine.dispose_browser_context(&ctx).is_ok());
    assert_eq!(engine.browser().tabs().len(), 1);
    assert_eq!(engine.list_browser_contexts(), vec!["default"]);
    // The surviving tab is the default one.
    assert_eq!(engine.active_context_id(), "default");
}

/// M47 Phase 3: disposing a context clears its sheet/script
/// memos — before this fix they leaked (the tabs were closed,
/// so nothing could read them again, but the maps held them
/// until `clear_data`).
#[test]
fn dispose_clears_context_sheet_and_script_memos() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let ctx = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx);
    load_personal_page(&mut engine, &srv, "A");
    // The personal page loads one external sheet + one script.
    assert_eq!(engine.cached_sheet_count(), 1);
    assert_eq!(engine.cached_script_count(), 1);
    assert!(engine.dispose_browser_context(&ctx).is_ok());
    assert_eq!(engine.cached_sheet_count(), 0);
    assert_eq!(engine.cached_script_count(), 0);
    // The default context's memos (none here) are untouched,
    // and a fresh context starts empty.
    let ctx2 = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx2);
    assert_eq!(engine.cached_sheet_count(), 0);
    assert_eq!(engine.cached_script_count(), 0);
}

#[test]
fn dispose_context_with_no_tabs() {
    let mut engine = Engine::new(Config::default());
    let ctx = engine.create_browser_context();
    assert!(engine.dispose_browser_context(&ctx).is_ok());
    assert_eq!(engine.list_browser_contexts(), vec!["default"]);
}

#[test]
fn dispose_last_tab_fails_and_context_survives() {
    let mut engine = Engine::new(Config::default());
    let default_id = engine.browser().active_tab().id;
    let ctx = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx);
    // Close the default tab: the context tab is now the last one.
    assert!(engine.close_tab(default_id));
    assert_eq!(engine.browser().tabs().len(), 1);
    assert!(engine.dispose_browser_context(&ctx).is_err());
    assert!(engine.context_exists(&ctx));
    assert_eq!(engine.browser().tabs().len(), 1);
}

#[test]
fn cookie_isolation_via_navigation() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    // Context A: /set?c=A stores session=A in A's jar.
    let ctx_a = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx_a);
    engine.navigate(&srv.url("/set?c=A")).unwrap();
    let cookies_a = engine.cookies_for_context(&ctx_a).unwrap();
    assert_eq!(cookies_a.len(), 1);
    assert_eq!(cookies_a[0].name, "session");
    assert_eq!(cookies_a[0].value, "A");
    assert!(cookies_a[0].host_only);
    // The default context never saw the cookie.
    assert!(engine.cookies_for_context("default").unwrap().is_empty());
    // Context B: nothing set, nothing stored.
    let ctx_b = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx_b);
    assert!(engine.cookies_for_context(&ctx_b).unwrap().is_empty());
    // A still has its cookie after B existed and navigated.
    engine.navigate(&srv.url("/ok")).unwrap();
    assert_eq!(engine.cookies_for_context(&ctx_a).unwrap().len(), 1);
}

#[test]
fn fetch_hook_uses_the_tab_context() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    // Tab A (ctx-1) sets session=A, then fetches /echo from JS:
    // the fetch must carry A's cookie.
    let ctx_a = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx_a);
    engine.navigate(&srv.url("/set?c=A")).unwrap();
    let echoed = engine
        .evaluate_js_awaited("fetch('/echo').then(r => r.text())", None)
        .unwrap();
    assert_eq!(echoed, JsValue::String("session=A".to_string()));
    // Tab B (ctx-2) fetches the same URL with no cookie.
    let ctx_b = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx_b);
    engine.navigate(&srv.url("/ok")).unwrap();
    let echoed_b = engine
        .evaluate_js_awaited("fetch('/echo').then(r => r.text())", None)
        .unwrap();
    assert_eq!(echoed_b, JsValue::String("(none)".to_string()));
}

#[test]
fn engine_cookie_methods() {
    let mut engine = Engine::new(Config::default());
    let ctx = engine.create_browser_context();
    // Unknown context errors on every method.
    assert!(engine.cookies_for_context("ctx-9").is_err());
    assert!(engine
        .set_cookies_for_context("ctx-9", vec![cookie_input("a", "1", "example.com")])
        .is_err());
    assert!(engine.clear_cookies_for_context("ctx-9").is_err());
    assert!(engine
        .delete_cookies_for_context("ctx-9", None, None, None)
        .is_err());
    // Insert + list + filtered delete + clear.
    engine
        .set_cookies_for_context(&ctx, vec![
            cookie_input("a", "1", "example.com"),
            cookie_input("b", "2", "example.com"),
        ])
        .unwrap();
    assert_eq!(engine.cookies_for_context(&ctx).unwrap().len(), 2);
    assert!(engine.cookies_for_context("default").unwrap().is_empty());
    engine
        .delete_cookies_for_context(&ctx, Some("a"), None, None)
        .unwrap();
    let left = engine.cookies_for_context(&ctx).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "b");
    engine.clear_cookies_for_context(&ctx).unwrap();
    assert!(engine.cookies_for_context(&ctx).unwrap().is_empty());
}

#[test]
fn set_cookies_expires_zero_deletes() {
    let mut engine = Engine::new(Config::default());
    let ctx = engine.create_browser_context();
    engine
        .set_cookies_for_context(&ctx, vec![cookie_input("a", "1", "example.com")])
        .unwrap();
    assert_eq!(engine.cookies_for_context(&ctx).unwrap().len(), 1);
    // The `expires: 0` delete the Playwright driver uses for
    // filtered clearCookies: same name/domain/path, epoch 0.
    let mut gone = cookie_input("a", "", "example.com");
    gone.expires = Some(SystemTime::UNIX_EPOCH);
    engine
        .set_cookies_for_context(&ctx, vec![gone])
        .unwrap();
    assert!(engine.cookies_for_context(&ctx).unwrap().is_empty());
}

#[test]
fn sheet_memo_is_partitioned_by_context() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    // Tab A: red sheet.
    let ctx_a = engine.create_browser_context();
    let tab_a = engine.browser_mut().new_tab_in_context(&ctx_a);
    load_personal_page(&mut engine, &srv, "A");
    assert_eq!(
        eval_str(&mut engine, "getComputedStyle(document.getElementById('t')).getPropertyValue('color')"),
        "#ff0000"
    );
    // Tab B: blue sheet.
    let ctx_b = engine.create_browser_context();
    let tab_b = engine.browser_mut().new_tab_in_context(&ctx_b);
    load_personal_page(&mut engine, &srv, "B");
    assert_eq!(
        eval_str(&mut engine, "getComputedStyle(document.getElementById('t')).getPropertyValue('color')"),
        "#0000ff"
    );
    // Back on A: B's navigation must NOT have overwritten A's
    // memo — A is still red.
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    assert_eq!(
        eval_str(&mut engine, "getComputedStyle(document.getElementById('t')).getPropertyValue('color')"),
        "#ff0000"
    );
    assert!(engine.browser_mut().switch_to_tab(tab_b));
    assert_eq!(
        eval_str(&mut engine, "getComputedStyle(document.getElementById('t')).getPropertyValue('color')"),
        "#0000ff"
    );
}

#[test]
fn script_memo_is_partitioned_by_context() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let ctx_a = engine.create_browser_context();
    let tab_a = engine.browser_mut().new_tab_in_context(&ctx_a);
    load_personal_page(&mut engine, &srv, "A");
    assert_eq!(eval_str(&mut engine, "window.__from"), "A");
    let ctx_b = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx_b);
    load_personal_page(&mut engine, &srv, "B");
    assert_eq!(eval_str(&mut engine, "window.__from"), "B");
    // Re-navigate A: the script source must come from A's memo,
    // not from B's fetch.
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    engine.navigate(&srv.url("/page-personal")).unwrap();
    assert_eq!(eval_str(&mut engine, "window.__from"), "A");
}

#[test]
fn clear_data_empties_all_contexts() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let ctx_a = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx_a);
    load_personal_page(&mut engine, &srv, "A");
    assert_eq!(engine.cookies_for_context(&ctx_a).unwrap().len(), 1);
    assert!(!engine.loaded_resources().is_empty());
    let ctx_b = engine.create_browser_context();
    engine
        .set_cookies_for_context(&ctx_b, vec![cookie_input("x", "y", "example.com")])
        .unwrap();
    engine.clear_data();
    assert!(engine.cookies_for_context(&ctx_a).unwrap().is_empty());
    assert!(engine.cookies_for_context(&ctx_b).unwrap().is_empty());
    assert!(engine.loaded_resources().is_empty());
    // The contexts themselves survive a clear.
    assert_eq!(
        engine.list_browser_contexts(),
        vec!["default".to_string(), ctx_a, ctx_b]
    );
}
