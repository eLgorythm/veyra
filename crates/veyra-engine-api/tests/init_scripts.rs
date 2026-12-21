//! Engine-level init-script tests (M108): per-context scoping
//! and the BiDi evaluate-then-call contract.
//!
//! - A global script runs on every tab's load; a scoped script
//!   runs only on its tabs, in registration order interleaved
//!   with globals.
//! - A BiDi-registered arrow-function declaration is EVALUATED
//!   and then CALLED; a bare statement executes as a classic
//!   script (the M96 shape); a function-declaration statement
//!   evaluates to `undefined` and is NOT called (and is not an
//!   error — the WD's TypeError rule assumes parenthesized
//!   function-body evaluation, which Veyra deliberately does
//!   not do; see `BoaRuntime::call_value_if_callable`).
//! - A throw in a BiDi preload script surfaces exactly once in
//!   `script_errors` and does not stop later scripts.
//!
//! M115 (WD §7.6.2): init scripts run in REGISTRATION order
//! across realms — a main script, a sandboxed script, and
//! another main script run in exactly that order, so the
//! last-registered writer wins a shared-DOM write. The tests
//! below pin that order through `document.title` appends
//! (the title starts as "t" from the fixture HTML).

#![cfg(feature = "js")]

use veyra_engine_api::{Config, Engine, InitScriptOwner, JsValue};

const HTML: &str = "<!DOCTYPE html><html><head><title>t</title></head><body></body></html>";

fn engine() -> Engine {
    Engine::new(Config::default())
}

fn tab_id(engine: &Engine) -> u64 {
    engine.browser().active_tab().id
}

fn eval_num(engine: &mut Engine, expr: &str) -> f64 {
    match engine.evaluate_js(expr) {
        Ok(JsValue::Number(n)) => n,
        other => panic!("{expr} is not a number: {other:?}"),
    }
}

fn eval_str(engine: &mut Engine, expr: &str) -> String {
    match engine.evaluate_js(expr) {
        Ok(JsValue::String(s)) => s,
        other => panic!("{expr} is not a string: {other:?}"),
    }
}

fn is_undefined(engine: &mut Engine, expr: &str) -> bool {
    matches!(
        engine.evaluate_js(expr),
        Ok(JsValue::Undefined)
    )
}

#[test]
fn global_init_script_runs_on_every_tab() {
    let mut engine = engine();
    engine.add_init_script("window.__g = 1;".to_string(), None, false, None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_num(&mut engine, "window.__g"), 1.0);
    // A second tab: the same global script runs there too.
    engine.browser_mut().new_tab_in_context("default");
    engine.load_html("test", HTML);
    assert_eq!(eval_num(&mut engine, "window.__g"), 1.0);
}

#[test]
fn scoped_init_script_runs_only_on_its_tab() {
    let mut engine = engine();
    let tab_a = tab_id(&engine);
    engine.add_init_script(
        "window.__s = 1;".to_string(),
        Some(vec![tab_a]),
        false,
        None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_num(&mut engine, "window.__s"), 1.0);
    // Tab B: the scoped script must not run (and must not leak).
    let tab_b = engine.browser_mut().new_tab_in_context("default");
    assert_ne!(tab_a, tab_b);
    engine.load_html("test", HTML);
    assert!(is_undefined(&mut engine, "window.__s"));
    // Back on tab A, a fresh load still runs it.
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    engine.load_html("test", HTML);
    assert_eq!(eval_num(&mut engine, "window.__s"), 1.0);
}

#[test]
fn bidi_arrow_expression_is_invoked() {
    let mut engine = engine();
    // Puppeteer's shape: a non-invoked arrow function. Under
    // the CDP execute-as-script contract this would silently
    // do nothing; the BiDi contract calls it.
    engine.add_init_script(
        "() => { window.__fn = 2; }".to_string(),
        None,
        true,
        None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_num(&mut engine, "window.__fn"), 2.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn bidi_bare_statement_executes_as_classic_script() {
    let mut engine = engine();
    // The M96 raw-gate shape: a bare statement, not a function.
    engine.add_init_script("window.__bare = 3;".to_string(), None, true, None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_num(&mut engine, "window.__bare"), 3.0);
    assert!(engine.script_errors().is_empty());
}

#[test]
fn bidi_function_declaration_statement_is_not_invoked() {
    let mut engine = engine();
    // A function DECLARATION statement evaluates to
    // `undefined`: there is nothing to call, and that is not
    // an error (the WD's TypeError rule assumes the
    // declaration was parenthesized and evaluated as a
    // function body — Veyra evaluates it as a classic script
    // instead, so the declaration defines the global binding
    // but the body never runs).
    engine.add_init_script(
        "function __decl() { window.__decl = 4; }".to_string(),
        None,
        true,
        None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    // The declaration itself defines the global `__decl` (a
    // function) — but the body never runs, so it is never
    // overwritten with 4. If the body HAD run, `typeof` would
    // be "number".
    assert_eq!(
        eval_str(&mut engine, "typeof window.__decl"),
        "function"
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
fn bidi_throwing_arrow_surfaces_exactly_once() {
    let mut engine = engine();
    engine.add_init_script(
        "() => { throw new Error('init-boom'); }".to_string(),
        None,
        true,
        None, InitScriptOwner::Global);
    // A later script must still run (WD §7.6.2 note: other
    // preload scripts run as normal).
    engine.add_init_script("window.__after = 5;".to_string(), None, false, None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_num(&mut engine, "window.__after"), 5.0);
    let errors = engine.script_errors();
    assert_eq!(errors.len(), 1, "errors: {errors:?}");
    assert!(
        errors[0].to_string().contains("init-boom"),
        "error: {:?}",
        errors[0]
    );
}

#[test]
fn registration_order_preserved_across_global_and_scoped() {
    let mut engine = engine();
    let tab_a = tab_id(&engine);
    engine.add_init_script(
        "window.__o = (window.__o || '') + 'a';".to_string(),
        None,
        false,
        None, InitScriptOwner::Global);
    engine.add_init_script(
        "window.__o = (window.__o || '') + 'b';".to_string(),
        Some(vec![tab_a]),
        false,
        None, InitScriptOwner::Global);
    engine.add_init_script(
        "window.__o = (window.__o || '') + 'c';".to_string(),
        None,
        false,
        None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "window.__o"), "abc");
    // Out-of-scope tab: the scoped script is skipped, the
    // globals keep their relative order.
    engine.browser_mut().new_tab_in_context("default");
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "window.__o"), "ac");
}

#[test]
fn remove_init_script_stops_it() {
    let mut engine = engine();
    let id = engine.add_init_script("window.__r = 1;".to_string(), None, false, None, InitScriptOwner::Global);
    assert!(engine.remove_init_script(&id));
    engine.load_html("test", HTML);
    assert!(is_undefined(&mut engine, "window.__r"));
    assert!(!engine.remove_init_script(&id));
}

#[test]
fn scoped_script_for_closed_tab_is_harmless() {
    let mut engine = engine();
    let tab_a = tab_id(&engine);
    let tab_b = engine.browser_mut().new_tab_in_context("default");
    engine.add_init_script(
        "window.__dead = 1;".to_string(),
        Some(vec![tab_b]),
        false,
        None, InitScriptOwner::Global);
    assert!(engine.close_tab(tab_b));
    assert!(engine.browser_mut().switch_to_tab(tab_a));
    engine.load_html("test", HTML);
    assert!(is_undefined(&mut engine, "window.__dead"));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn registration_order_interleaves_main_and_sandbox() {
    // M115: the WD pins registration order across realms, so
    // main 'a', sandbox 'b', main 'c' must run in exactly that
    // order. Under M111's retired groups-first shape the order
    // would have been 'b', 'a', 'c' ("tbac").
    let mut engine = engine();
    engine.add_init_script(
        "document.title = document.title + 'a';".to_string(),
        None,
        false,
        None, InitScriptOwner::Global);
    engine.add_init_script(
        "document.title = document.title + 'b';".to_string(),
        None,
        false,
        Some("iso".to_string()), InitScriptOwner::Global);
    engine.add_init_script(
        "document.title = document.title + 'c';".to_string(),
        None,
        false,
        None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "document.title"), "tabc");
}

#[test]
fn sandbox_registered_last_wins_title() {
    // M115: registration order, not realm, decides the winner.
    // The sandbox script is registered AFTER the main script,
    // so it runs last and wins.
    let mut engine = engine();
    engine.add_init_script(
        "document.title = 'main';".to_string(),
        None,
        false,
        None, InitScriptOwner::Global);
    engine.add_init_script(
        "document.title = 'sbx';".to_string(),
        None,
        false,
        Some("iso".to_string()), InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "document.title"), "sbx");
}

#[test]
fn main_registered_last_wins_title() {
    // M115: the reverse registration — the main script runs
    // last and wins.
    let mut engine = engine();
    engine.add_init_script(
        "document.title = 'sbx';".to_string(),
        None,
        false,
        Some("iso".to_string()), InitScriptOwner::Global);
    engine.add_init_script(
        "document.title = 'main';".to_string(),
        None,
        false,
        None, InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "document.title"), "main");
}

#[test]
fn two_sandboxes_run_in_registration_order() {
    // M115: two sandbox groups also follow registration order
    // (A first, B second), so B's write wins.
    let mut engine = engine();
    engine.add_init_script(
        "document.title = document.title + 'a';".to_string(),
        None,
        false,
        Some("aaa".to_string()), InitScriptOwner::Global);
    engine.add_init_script(
        "document.title = document.title + 'b';".to_string(),
        None,
        false,
        Some("bbb".to_string()), InitScriptOwner::Global);
    engine.load_html("test", HTML);
    assert_eq!(eval_str(&mut engine, "document.title"), "tab");
}

#[test]
fn page_script_runs_after_all_init_scripts() {
    // M115: the M111 Tier 2 shape is unchanged — every init
    // script (either realm) runs before the page's own scripts.
    let mut engine = engine();
    engine.add_init_script(
        "document.title = document.title + 'a';".to_string(),
        None,
        false,
        None, InitScriptOwner::Global);
    engine.add_init_script(
        "document.title = document.title + 'b';".to_string(),
        None,
        false,
        Some("iso".to_string()), InitScriptOwner::Global);
    let html = "<!DOCTYPE html><html><head><title>t</title>\
        <script>document.title = document.title + 'p';</script>\
        </head><body></body></html>";
    engine.load_html("test", html);
    assert_eq!(eval_str(&mut engine, "document.title"), "tabp");
}

#[test]
fn session_owned_scripts_pruned_on_session_end() {
    // M117: a BiDi-owned script and a CDP-global script coexist;
    // pruning one session removes only its own scripts.
    let mut engine = engine();
    let global_id = engine.add_init_script(
        "window.__glob = 1;".to_string(),
        None,
        false,
        None,
        InitScriptOwner::Global,
    );
    let a_id = engine.add_init_script(
        "window.__a = 1;".to_string(),
        None,
        true,
        None,
        InitScriptOwner::Session("sess-a".to_string()),
    );
    let b_id = engine.add_init_script(
        "window.__b = 1;".to_string(),
        None,
        true,
        None,
        InitScriptOwner::Session("sess-b".to_string()),
    );
    assert_eq!(engine.remove_init_scripts_of_session("sess-a"), 1);
    // A's script is gone; B's and the global survive, and the
    // ids still resolve (removal is by owner, not by position).
    assert!(!engine.remove_init_script(&a_id));
    assert!(engine.remove_init_script(&b_id));
    assert!(engine.remove_init_script(&global_id));
    // Pruning an unknown session removes nothing.
    assert_eq!(engine.remove_init_scripts_of_session("sess-nope"), 0);
}

#[test]
fn remove_init_script_for_owner_rejects_other_owner() {
    // M117: a session may remove only its own scripts. A wrong
    // owner answers exactly like an unknown id (false), so one
    // session cannot probe another session's scripts; a Global
    // script is not removable via the owned path at all.
    let mut engine = engine();
    let a_id = engine.add_init_script(
        "window.__a = 1;".to_string(),
        None,
        true,
        None,
        InitScriptOwner::Session("sess-a".to_string()),
    );
    let global_id = engine.add_init_script(
        "window.__glob = 1;".to_string(),
        None,
        false,
        None,
        InitScriptOwner::Global,
    );
    assert!(!engine.remove_init_script_for_owner(
        &a_id,
        &InitScriptOwner::Session("sess-b".to_string()),
    ));
    assert!(!engine.remove_init_script_for_owner(
        &global_id,
        &InitScriptOwner::Session("sess-a".to_string()),
    ));
    assert!(!engine.remove_init_script_for_owner(
        "init-9999",
        &InitScriptOwner::Session("sess-a".to_string()),
    ));
    assert!(engine.remove_init_script_for_owner(
        &a_id,
        &InitScriptOwner::Session("sess-a".to_string()),
    ));
    // The global script is still there for the owner-blind path.
    assert!(engine.remove_init_script(&global_id));
}
