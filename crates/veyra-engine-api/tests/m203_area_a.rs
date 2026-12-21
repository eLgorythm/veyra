//! M203 area-A: clipboard origin/permission (H6), navigation
//! queue coalesce (H7), resource caps (H8), blob origin (M2),
//! dispose/clear_data (M4). Secure-context unification (M9)
//! is pinned in veyra-core + veyra-js crypto tests.

#![cfg(all(feature = "js", feature = "network", feature = "resources"))]

use veyra_engine_api::{Config, Engine, JsValue};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("evaluate {expr:?} -> {other:?}"),
    }
}

fn eval_awaited_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js_awaited(expr, None) {
        Ok(JsValue::String(s)) => s,
        other => panic!("evaluate awaited {expr:?} -> {other:?}"),
    }
}

const PAGE: &str = "<!doctype html><title>t</title><body>hi</body>";

/// H6: origin B cannot read origin A's clipboard text
/// without a grant; with a grant it can; reset revokes.
#[test]
fn m203_clipboard_cross_origin_needs_grant() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("https://a.example/", PAGE);
    assert_eq!(
        eval_awaited_str(
            &mut engine,
            "navigator.clipboard.writeText('secret-a').then(() => 'written')"
        ),
        "written"
    );
    // Same origin reads back without any grant.
    assert_eq!(
        eval_awaited_str(&mut engine, "navigator.clipboard.readText()"),
        "secret-a"
    );
    // Cross-origin: rejected NotAllowedError.
    engine.load_html("https://b.example/", PAGE);
    assert_eq!(
        eval_awaited_str(
            &mut engine,
            "navigator.clipboard.readText().then(() => 'read', e => e.name)"
        ),
        "NotAllowedError"
    );
    // Automation grant for B's origin: read succeeds.
    engine
        .grant_permissions(
            "default",
            Some("https://b.example"),
            &["clipboardReadWrite".to_string()],
        )
        .unwrap();
    assert_eq!(
        eval_awaited_str(&mut engine, "navigator.clipboard.readText()"),
        "secret-a"
    );
    // Reset: rejected again.
    engine.reset_permissions("default").unwrap();
    assert_eq!(
        eval_awaited_str(
            &mut engine,
            "navigator.clipboard.readText().then(() => 'read', e => e.name)"
        ),
        "NotAllowedError"
    );
}

/// H6: insecure context rejects both directions.
#[test]
fn m203_clipboard_insecure_context_rejected() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("http://example.com/", PAGE);
    assert_eq!(eval_str(&mut engine, "String(window.isSecureContext)"), "false");
    assert_eq!(
        eval_awaited_str(
            &mut engine,
            "navigator.clipboard.writeText('x').then(() => 'ok', e => e.name)"
        ),
        "NotAllowedError"
    );
    assert_eq!(
        eval_awaited_str(
            &mut engine,
            "navigator.clipboard.readText().then(() => 'ok', e => e.name)"
        ),
        "NotAllowedError"
    );
}

/// M4: clear_data clears clipboard text (live runtime sees
/// it); dispose drops the context without touching default.
#[test]
fn m203_clear_data_and_dispose_clipboard() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("https://a.example/", PAGE);
    eval_awaited_str(
        &mut engine,
        "navigator.clipboard.writeText('to-clear').then(() => 'w')",
    );
    engine.clear_data();
    assert_eq!(
        eval_awaited_str(&mut engine, "navigator.clipboard.readText()"),
        ""
    );

    let ctx = engine.create_browser_context();
    engine.browser_mut().new_tab_in_context(&ctx);
    engine.load_html("https://a.example/", PAGE);
    eval_awaited_str(
        &mut engine,
        "navigator.clipboard.writeText('ctx-secret').then(() => 'w')",
    );
    engine.dispose_browser_context(&ctx).unwrap();
    assert!(!engine.context_exists(&ctx));
    // Default context clipboard untouched (still empty).
    engine.load_html("https://a.example/", PAGE);
    assert_eq!(
        eval_awaited_str(&mut engine, "navigator.clipboard.readText()"),
        ""
    );
}

/// H7: 100 fragment navigations in one task coalesce/cap —
/// history grows by at most the pending cap, not by 100.
#[test]
fn m203_navigation_queue_capped() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("https://a.example/", PAGE);
    let before: f64 = match engine.evaluate_js("history.length") {
        Ok(JsValue::Number(n)) => n,
        other => panic!("history.length -> {other:?}"),
    };
    eval_str(
        &mut engine,
        "for (let i = 0; i < 100; i++) location.href = '#f' + i; 'queued'",
    );
    let after: f64 = match engine.evaluate_js("history.length") {
        Ok(JsValue::Number(n)) => n,
        other => panic!("history.length -> {other:?}"),
    };
    assert!(
        after - before <= 16.0,
        "history grew {} -> {}",
        before,
        after
    );
    assert_eq!(eval_str(&mut engine, "location.hash"), "#f99");
}

/// H8: pushState loop is capped (queue + entries).
#[test]
fn m203_history_pushstate_capped() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("https://a.example/", PAGE);
    let out = eval_str(
        &mut engine,
        "let thrown = 0; \
         for (let i = 0; i < 1500; i++) { \
           try { history.pushState({i}, '', '/p' + i); } \
           catch (e) { thrown++; } \
         } \
         thrown + '|' + history.length",
    );
    let (thrown, len) = out.split_once('|').unwrap();
    assert_eq!(thrown, "500", "queue cap throws: {out}");
    let len: usize = len.parse().unwrap();
    assert!(len <= 1000, "history.length capped: {len}");
    // After the drain the length is still capped and the
    // last applied state is readable.
    let after = eval_str(&mut engine, "history.length + '|' + history.state.i");
    let (len2, state_i) = after.split_once('|').unwrap();
    assert_eq!(len2, "1000");
    assert_eq!(state_i, "999");
}

/// H8: console retention capped at 10_000.
#[test]
fn m203_console_capped() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("https://a.example/", PAGE);
    eval_str(
        &mut engine,
        "for (let i = 0; i < 20000; i++) console.log('x' + i); 'done'",
    );
    assert_eq!(engine.console_logs().len(), 10_000);
}

/// M2: blob URL lookup checks the embedded origin; a
/// cross-origin revoke does not kill the URL.
#[test]
fn m203_blob_url_origin_checked() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("https://a.example/", PAGE);
    let out = eval_awaited_str(
        &mut engine,
        "(async () => { \
           const url = URL.createObjectURL(new Blob(['blob-secret'], {type: 'text/plain'})); \
           const same = await (await fetch(url)).text(); \
           const tampered = url.replace('a.example', 'b.example'); \
           let cross = 'read'; \
           try { await fetch(tampered); } catch (e) { cross = e.name; } \
           URL.revokeObjectURL(tampered); \
           const afterCrossRevoke = await (await fetch(url)).text(); \
           URL.revokeObjectURL(url); \
           let afterRevoke = 'read'; \
           try { await fetch(url); } catch (e) { afterRevoke = e.name; } \
           return [same, cross, afterCrossRevoke, afterRevoke, url.startsWith('blob:https://a.example/')].join('|'); \
         })()",
    );
    assert_eq!(out, "blob-secret|TypeError|blob-secret|TypeError|true");
    // H8: registry count cap — the 10_001st live blob URL
    // throws QuotaExceededError.
    let out = eval_str(
        &mut engine,
        "let ok = 0, err = ''; \
         for (let i = 0; i < 10001; i++) { \
           try { URL.createObjectURL(new Blob(['x'])); ok++; } \
           catch (e) { err = e.name; } \
         } \
         ok + '|' + err",
    );
    assert_eq!(out, "10000|QuotaExceededError");
}

/// H8: live WebSockets capped per realm.
#[test]
fn m203_websocket_capped() {
    let mut engine = Engine::new(Config::default());
    engine.load_html("http://127.0.0.1/", PAGE);
    let out = eval_str(
        &mut engine,
        "let ok = 0, err = ''; \
         for (let i = 0; i < 200; i++) { \
           try { new WebSocket('ws://127.0.0.1:9/'); ok++; } \
           catch (e) { err = e.name; } \
         } \
         ok + '|' + err",
    );
    assert_eq!(out, "128|QuotaExceededError");
}

/// H8: child frames capped per tab.
#[test]
fn m203_frames_capped() {
    let mut engine = Engine::new(Config::default());
    let mut html = String::from("<!doctype html><body>");
    for _ in 0..200 {
        html.push_str("<iframe srcdoc='<p>x</p>'></iframe>");
    }
    html.push_str("</body>");
    engine.load_html("https://a.example/", &html);
    let tab_id = engine.browser().active_tab().id;
    assert_eq!(engine.list_frames(tab_id).len(), 128);
}

/// H8: dedicated workers capped per tab.
#[test]
fn m203_workers_capped() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/ok")).unwrap();
    eval_str(
        &mut engine,
        "for (let i = 0; i < 70; i++) new Worker('/app.js'); 'queued'",
    );
    assert_eq!(engine.workers().len(), 64);
}
