//! Gate 0 (M104): fragment-only anchor clicks PUSH a history
//! entry.
//!
//! M100 shipped fragment-only navigation as an in-place update;
//! M104 retires that deviation: a click to a different fragment
//! pushes a new entry (the pushState shape — same title/html,
//! forward entries truncated), carrying the current entry's
//! `history.state`, with `history.length` +1 visible to JS
//! immediately, `hashchange` still firing (M102 rule) and no
//! `popstate`. Traversal tests use the `/hist-a` / `/hist-b`
//! pages (server.rs), whose script logs `hashchange` to
//! `localStorage['hash-log']` and `popstate` to
//! `localStorage['pop-log']` — traversals reload the document,
//! so only localStorage survives (the M57 popstate pattern).

#![cfg(feature = "network")]

use veyra_engine_api::{Config, Engine, JsValue};

#[path = "server.rs"]
mod server;
use server::TestServer;

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn eval_bool(engine: &mut Engine, expr: &str) -> bool {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Bool(b)) => b,
        other => panic!("{expr} is not a bool: {other:?}"),
    }
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_void(engine: &mut Engine, expr: &str) {
    engine.evaluate_js(expr).unwrap();
}

/// The `hashchange` log: `''` when nothing fired (the key is
/// absent until the first event). One record per event,
/// `oldURL->newURL;`.
fn hash_log(engine: &mut Engine) -> String {
    eval_str(engine, "(localStorage.getItem('hash-log') || '')")
}

fn pop_log(engine: &mut Engine) -> String {
    eval_str(engine, "(localStorage.getItem('pop-log') || '')")
}

fn register_listeners(engine: &mut Engine) {
    eval_void(
        engine,
        "window.__hc = []; window.__ps = 0; \
         window.addEventListener('hashchange', function(e) { \
           window.__hc.push('ae:' + e.oldURL + '|' + e.newURL); \
         }); \
         window.addEventListener('popstate', function(e) { \
           window.__ps++; \
         });",
    );
}

fn click_anchor(engine: &mut Engine, href: &str) {
    eval_void(
        engine,
        &format!(
            "var a = document.createElement('a'); a.href = '{href}'; \
             document.body.appendChild(a); a.click();"
        ),
    );
}

fn history_length(engine: &mut Engine) -> f64 {
    eval_num(engine, "history.length")
}

#[test]
#[cfg(feature = "js")]
fn fragment_click_pushes_entry_preserves_state_and_js() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    register_listeners(&mut engine);
    // A state set via pushState must survive the fragment push.
    eval_void(
        &mut engine,
        "history.pushState({n: 7}, '', '/ok'); window.__alive = 42;",
    );
    let base_len = history_length(&mut engine);
    click_anchor(&mut engine, "#sec");
    assert_eq!(history_length(&mut engine), base_len + 1.0);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok#sec")
    );
    assert_eq!(
        eval_str(&mut engine, "JSON.stringify(history.state)"),
        "{\"n\":7}"
    );
    // No refetch: the JS variable set before the click is alive.
    assert_eq!(eval_num(&mut engine, "window.__alive"), 42.0);
    // M268: fragment navigation fires popstate before
    // hashchange (spec; M102 pin corrected).
    assert_eq!(
        eval_str(&mut engine, "window.__hc.join(';')"),
        format!(
            "ae:http://127.0.0.1:{port}/ok|http://127.0.0.1:{port}/ok#sec"
        )
    );
    assert_eq!(eval_num(&mut engine, "window.__ps"), 1.0); // M268 popstate
}

#[test]
#[cfg(feature = "js")]
fn three_clicks_back_forward_and_forward_drop() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate_network(&srv.url("/hist-a"))
        .expect("navigate /hist-a");
    let base = format!("http://127.0.0.1:{port}/hist-a");
    let base_len = history_length(&mut engine);
    click_anchor(&mut engine, "#a");
    click_anchor(&mut engine, "#b");
    click_anchor(&mut engine, "#c");
    assert_eq!(history_length(&mut engine), base_len + 3.0);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#c")
    );
    // Back to #b: popstate + hashchange (#c -> #b), logged in
    // localStorage because the traversal reloads the document.
    eval_void(&mut engine, "history.back();");
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#b")
    );
    assert!(hash_log(&mut engine).contains(&format!("{base}#c->{base}#b;")));
    assert!(!pop_log(&mut engine).is_empty());
    // Forward to #c again.
    eval_void(&mut engine, "history.forward();");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#c")
    );
    assert!(hash_log(&mut engine).contains(&format!("{base}#b->{base}#c;")));
    // Back to #b, then click #d: the forward entry (#c) is
    // dropped — length stays base+3 and a later back() lands
    // on #b, not #c.
    eval_void(&mut engine, "history.back();");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#b")
    );
    click_anchor(&mut engine, "#d");
    assert_eq!(history_length(&mut engine), base_len + 3.0);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#d")
    );
    eval_void(&mut engine, "history.forward();");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#d")
    );
    eval_void(&mut engine, "history.back();");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#b")
    );
}

#[test]
#[cfg(feature = "js")]
fn same_fragment_click_pushes_nothing() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    register_listeners(&mut engine);
    click_anchor(&mut engine, "#sec");
    let len = history_length(&mut engine);
    assert_eq!(eval_num(&mut engine, "window.__hc.length"), 1.0);
    // The second click to the SAME fragment pushes nothing
    // and fires nothing.
    click_anchor(&mut engine, "#sec");
    assert_eq!(history_length(&mut engine), len);
    assert_eq!(eval_num(&mut engine, "window.__hc.length"), 1.0);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok#sec")
    );
}

#[test]
#[cfg(feature = "js")]
fn removing_the_fragment_pushes() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate(&srv.url("/ok#sec"))
        .expect("navigate /ok#sec");
    register_listeners(&mut engine);
    let base_len = history_length(&mut engine);
    // Same document, fragment removed: `Some` -> `None` is a
    // fragment change, so it pushes and `hashchange` fires.
    click_anchor(&mut engine, "/ok");
    assert_eq!(history_length(&mut engine), base_len + 1.0);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok")
    );
    assert_eq!(
        eval_str(&mut engine, "window.__hc.join(';')"),
        format!(
            "ae:http://127.0.0.1:{port}/ok#sec|http://127.0.0.1:{port}/ok"
        )
    );
    assert_eq!(eval_num(&mut engine, "window.__ps"), 1.0); // M268 popstate
}

#[test]
#[cfg(feature = "js")]
fn back_across_fragment_entry_then_full_document() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate_network(&srv.url("/hist-a"))
        .expect("navigate /hist-a");
    // The fragment entry is now a PUSHED entry (M104), not an
    // in-place update.
    click_anchor(&mut engine, "#x");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/hist-a#x")
    );
    // The click logged exactly one hashchange record
    // (`hist-a` -> `hist-a#x`); the full navigation to a
    // DIFFERENT document with the SAME fragment pushes and
    // fires no hashchange, so the log must not grow.
    let base = format!("http://127.0.0.1:{port}/hist-a");
    assert_eq!(
        hash_log(&mut engine),
        format!("{base}->{base}#x;")
    );
    engine
        .navigate_network(&srv.url("/hist-b#x"))
        .expect("navigate /hist-b#x");
    assert_eq!(
        hash_log(&mut engine),
        format!("{base}->{base}#x;")
    );
    // Back to the fragment entry: a different document with
    // the SAME fragment — `popstate` fires, `hashchange`
    // does not (the M102 rule).
    eval_void(&mut engine, "history.back();");
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("{base}#x")
    );
    assert_eq!(
        hash_log(&mut engine),
        format!("{base}->{base}#x;")
    );
    assert!(!pop_log(&mut engine).is_empty());
}

#[test]
#[cfg(feature = "js")]
fn location_hash_setter_pushes_and_fires() {
    // M174: `location.hash = "sec"` behaves like the fragment
    // click (push + state carry + hashchange, no refetch) —
    // the setter queues the same `NavigateAction` the drain
    // turns into a fragment push.
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    register_listeners(&mut engine);
    eval_void(
        &mut engine,
        "history.pushState({n: 7}, '', '/ok'); window.__alive = 42;",
    );
    let base_len = history_length(&mut engine);
    eval_void(&mut engine, "location.hash = 'sec';");
    assert_eq!(history_length(&mut engine), base_len + 1.0);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok#sec")
    );
    assert_eq!(
        eval_str(&mut engine, "JSON.stringify(history.state)"),
        "{\"n\":7}"
    );
    assert_eq!(eval_num(&mut engine, "window.__alive"), 42.0);
    assert_eq!(
        eval_str(&mut engine, "window.__hc.join(';')"),
        format!(
            "ae:http://127.0.0.1:{port}/ok|http://127.0.0.1:{port}/ok#sec"
        )
    );
    assert_eq!(eval_num(&mut engine, "window.__ps"), 1.0); // M268 popstate
}

#[test]
#[cfg(feature = "js")]
fn location_hash_setter_same_fragment_is_noop() {
    // M174: spec step 8 bailout — setting the hash to the
    // current fragment queues nothing.
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate(&srv.url("/ok#sec"))
        .expect("navigate /ok#sec");
    register_listeners(&mut engine);
    let base_len = history_length(&mut engine);
    eval_void(&mut engine, "location.hash = location.hash;");
    assert_eq!(history_length(&mut engine), base_len);
    assert_eq!(eval_num(&mut engine, "window.__hc.length"), 0.0);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok#sec")
    );
}

#[test]
#[cfg(feature = "js")]
fn location_replace_fragment_replaces_in_place() {
    // M174: `location.replace("#sec")` swaps the current
    // entry's fragment in place — length unchanged, state
    // kept, hashchange fires, no refetch.
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine.navigate(&srv.url("/ok")).expect("navigate /ok");
    register_listeners(&mut engine);
    eval_void(
        &mut engine,
        "history.pushState({n: 7}, '', '/ok'); window.__alive = 42;",
    );
    let base_len = history_length(&mut engine);
    eval_void(&mut engine, "location.replace('#sec');");
    assert_eq!(history_length(&mut engine), base_len);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok#sec")
    );
    assert_eq!(
        eval_str(&mut engine, "JSON.stringify(history.state)"),
        "{\"n\":7}"
    );
    assert_eq!(eval_num(&mut engine, "window.__alive"), 42.0);
    assert_eq!(
        eval_str(&mut engine, "window.__hc.join(';')"),
        format!(
            "ae:http://127.0.0.1:{port}/ok|http://127.0.0.1:{port}/ok#sec"
        )
    );
    assert_eq!(eval_num(&mut engine, "window.__ps"), 1.0); // M268 popstate
}

#[test]
#[cfg(feature = "js")]
fn location_replace_full_document_replaces_entry() {
    // M174: `location.replace("/ok")` navigates with
    // REPLACEMENT — length unchanged, and `history.back()`
    // lands on the page before the replaced entry (the
    // replaced entry is gone).
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate_network(&srv.url("/hist-a"))
        .expect("navigate /hist-a");
    engine
        .navigate_network(&srv.url("/hist-b"))
        .expect("navigate /hist-b");
    // The fresh tab starts with one entry (about:blank), so
    // the two navigations land at length 3 — record it.
    let base_len = history_length(&mut engine);
    eval_void(&mut engine, "location.replace('/ok');");
    assert_eq!(history_length(&mut engine), base_len);
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/ok")
    );
    assert!(eval_bool(&mut engine, "document.title === 'Local OK'"));
    eval_void(&mut engine, "history.back();");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/hist-a")
    );
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
}

#[test]
#[cfg(feature = "js")]
fn location_reload_reruns_document() {
    // M174: `location.reload()` re-fetches / re-runs the
    // current document — a JS-mutated title returns to the
    // served title, length unchanged, no hashchange. The
    // /hist-a page logs hashchange to localStorage (the M57
    // pattern): a reload wipes window globals, so the
    // window.__hc array used by the other tests is gone
    // after a reload and cannot prove the negative.
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    let port = srv.port;
    engine
        .navigate_network(&srv.url("/hist-a"))
        .expect("navigate /hist-a");
    let base_len = history_length(&mut engine);
    eval_void(&mut engine, "document.title = 'Mutated';");
    assert!(eval_bool(&mut engine, "document.title === 'Mutated'"));
    eval_void(&mut engine, "location.reload();");
    assert!(eval_bool(&mut engine, "document.title === 'Hist A'"));
    assert_eq!(history_length(&mut engine), base_len);
    assert_eq!(hash_log(&mut engine), "");
    assert_eq!(
        eval_str(&mut engine, "location.href"),
        format!("http://127.0.0.1:{port}/hist-a")
    );
}
