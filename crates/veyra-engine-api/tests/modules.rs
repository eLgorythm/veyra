//! Engine-level ES module tests (M10): inline and external
//! `<script type="module">` against the local test server. No live
//! internet is used.
//!
//! Pinned behavior: modules run in the deferred queue position
//! (classic non-defer → modules in document order → classic
//! defer), module top-level `let` is invisible to classic scripts
//! while classic globals are visible to modules, a failed module
//! never stops the page, and fetched module sources join
//! `loaded_resources()` (M8 accounting).

#![cfg(all(feature = "network", feature = "resources", feature = "js"))]

use veyra_dom::traversal::get_element_by_id;
use veyra_engine_api::{Config, Engine};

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
fn inline_module_mutates_dom() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><body><div id=\"t\">none</div>\
        <script type=\"module\">document.getElementById('t').textContent = 'mod';</script>\
        </body></html>",
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("mod"));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn external_module_with_relative_import_mutates_dom() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.navigate(&srv.url("/mod-page.html")).unwrap();
    // External entry (imports ./mod-b.js) runs first, then the
    // inline module (imports the same dep — deduped, one fetch).
    assert_eq!(
        text_of(&engine, "t").as_deref(),
        Some("entry41|inline41")
    );
    assert!(engine.script_errors().is_empty());
    // Both module sources join the M8 accounting (entry + dep).
    let urls: Vec<&str> = engine
        .loaded_resources()
        .iter()
        .map(|r| r.url.as_str())
        .collect();
    assert!(
        urls.iter().any(|u| u.ends_with("/mod-entry.js")),
        "{urls:?}"
    );
    assert!(urls.iter().any(|u| u.ends_with("/mod-b.js")), "{urls:?}");
    assert!(engine.resource_errors().is_empty());
}

#[test]
fn module_ordering_classic_then_modules_then_defer() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><body><div id=\"t\"></div>\
        <script>document.getElementById('t').textContent += 'c1,';</script>\
        <script type=\"module\">document.getElementById('t').textContent += 'm1,';</script>\
        <script type=\"module\">document.getElementById('t').textContent += 'm2,';</script>\
        <script defer>document.getElementById('t').textContent += 'd,';</script>\
        <script>document.getElementById('t').textContent += 'c2,';</script>\
        </body></html>",
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("c1,c2,m1,m2,d,"));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn module_reads_classic_global_but_its_let_is_module_scoped() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><body><div id=\"t\"></div>\
        <script>var classicVar = 10; window.classicWin = 20;</script>\
        <script type=\"module\">let modLet = 99; document.getElementById('t').textContent = (classicVar + window.classicWin) + ':' + modLet;</script>\
        <script defer>document.getElementById('t').textContent += ':' + (typeof modLet); try { document.getElementById('t').textContent += ':' + modLet; } catch (e) { document.getElementById('t').textContent += ':' + e.name; }</script>\
        </body></html>",
    );
    // Module read the classic globals (30) and its own let (99);
    // the later classic script sees `typeof modLet` as
    // 'undefined' and a direct read throws ReferenceError.
    assert_eq!(
        text_of(&engine, "t").as_deref(),
        Some("30:99:undefined:ReferenceError")
    );
    assert!(engine.script_errors().is_empty());
}

#[test]
fn module_top_level_await_runs_before_later_scripts() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><body><div id=\"t\"></div>\
        <script type=\"module\">await Promise.resolve(5); document.getElementById('t').textContent = 'tla';</script>\
        <script defer>document.getElementById('t').textContent += '+defer';</script>\
        </body></html>",
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("tla+defer"));
    assert!(engine.script_errors().is_empty());
}

#[test]
fn module_404_does_not_stop_the_page() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        &srv.url("/page.html"),
        "<!DOCTYPE html><html><head><script type=\"module\" src=\"/does-not-exist.js\"></script></head>\
        <body><div id=\"t\">none</div>\
        <script>document.getElementById('t').textContent = 'classic';</script>\
        </body></html>",
    );
    // The page renders and the later classic script ran.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("classic"));
    // The failed module is recorded as a resource error (the
    // entry is skipped, like a failed classic `<script src>` in
    // M8 — it never executes, so there is no script error).
    assert!(engine.script_errors().is_empty());
    assert!(
        engine
            .resource_errors()
            .iter()
            .any(|e| e.url.ends_with("/does-not-exist.js")),
        "{:?}",
        engine.resource_errors()
    );
}

#[test]
fn module_wrong_mime_is_rejected() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        &srv.url("/page.html"),
        "<!DOCTYPE html><html><head><script type=\"module\" src=\"/mod-wrong-mime.js\"></script></head>\
        <body><div id=\"t\">none</div>\
        <script>document.getElementById('t').textContent = 'classic';</script>\
        </body></html>",
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("classic"));
    assert!(
        engine
            .resource_errors()
            .iter()
            .any(|e| e.url.ends_with("/mod-wrong-mime.js") && e.reason == "BadContentType"),
        "{:?}",
        engine.resource_errors()
    );
}

#[test]
fn module_entry_both_bad_reports_cors_error() {
    // M144 item 1: a cross-origin module ENTRY that is BOTH
    // CORS-bad (no ACAO) and MIME-bad (text/html) reports the CORS
    // error — CORS-before-MIME (§2.7) — in the loader's error list,
    // the entry's only surface (there is no JS surface for an
    // entry). The loader log keeps ONE entry for the URL (no
    // double-record) and the refused response stays attached.
    // Control: `module_wrong_mime_is_rejected` above pins that a
    // CORS-OK (same-origin) MIME-bad entry keeps `BadContentType`.
    let main = TestServer::start();
    let x = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        &main.url("/page.html"),
        &format!(
            "<!DOCTYPE html><html><head><script type=\"module\" src=\"{}\"></script></head>\
            <body><div id=\"t\">none</div>\
            <script>document.getElementById('t').textContent = 'classic';</script>\
            </body></html>",
            x.url("/mod-wrong-mime.js")
        ),
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("classic"));
    let errs: Vec<_> = engine
        .resource_errors()
        .iter()
        .filter(|e| e.url.ends_with("/mod-wrong-mime.js"))
        .collect();
    assert_eq!(errs.len(), 1, "{:?}", engine.resource_errors());
    assert!(
        errs[0].reason.contains("CORS check failed"),
        "reason={:?}",
        errs[0].reason
    );
    assert!(errs[0].http_response.is_some());
}

#[test]
fn module_cross_origin_unreachable_fails_closed() {
    // M137: a cross-origin import that cannot be FETCHED fails
    // closed — the loader no longer rejects on origin, so the
    // import goes to the hook and the connection to 127.0.0.1:9
    // (nothing listens there) fails with the fetch error, never
    // with "cross-origin". The classic script still runs.
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        &srv.url("/page.html"),
        "<!DOCTYPE html><html><body><div id=\"t\">none</div>\
        <script type=\"module\">import 'http://127.0.0.1:9/other.js'; document.getElementById('t').textContent = 'mod';</script>\
        <script>document.getElementById('t').textContent = 'classic';</script>\
        </body></html>",
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("classic"));
    assert!(
        engine.script_errors().iter().any(|e| !e.message.is_empty()
            && !e.message.contains("cross-origin")),
        "{:?}",
        engine.script_errors()
    );
}

#[test]
fn module_bare_specifier_fails_and_page_continues() {
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><body><div id=\"t\">none</div>\
        <script type=\"module\">import 'lodash'; document.getElementById('t').textContent = 'mod';</script>\
        <script>document.getElementById('t').textContent = 'classic';</script>\
        </body></html>",
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("classic"));
    assert!(
        engine
            .script_errors()
            .iter()
            .any(|e| e.message.contains("bare specifier")),
        "{:?}",
        engine.script_errors()
    );
}

#[test]
fn module_importing_failed_module_fails_link() {
    let srv = TestServer::start();
    let mut engine = Engine::new(Config::default());
    engine.load_html(
        &srv.url("/page.html"),
        "<!DOCTYPE html><html><body><div id=\"t\">none</div>\
        <script type=\"module\">import { x } from './mod-bad.js'; document.getElementById('t').textContent = 'mod';</script>\
        <script>document.getElementById('t').textContent = 'classic';</script>\
        </body></html>",
    );
    // ./mod-bad.js 404s, so the importing module's link phase
    // fails; the classic script still runs.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("classic"));
    assert!(!engine.script_errors().is_empty());
}

#[test]
fn scripts_disabled_disables_modules_too() {
    let mut engine = Engine::new(Config::default());
    engine.set_scripts_enabled(false);
    engine.load_html(
        "http://127.0.0.1:9/page.html",
        "<!DOCTYPE html><html><body><div id=\"t\">none</div>\
        <script type=\"module\">document.getElementById('t').textContent = 'mod';</script>\
        <script>document.getElementById('t').textContent = 'classic';</script>\
        </body></html>",
    );
    assert_eq!(text_of(&engine, "t").as_deref(), Some("none"));
    assert!(engine.script_errors().is_empty());
}
