//! Gate 0 (M52): engine-level navigation history —
//! `navigate_to_history_entry` / `navigation_history`.
//!
//! Traversal is the FULL load path (parse → fresh `TabJs` →
//! DCL → subresources → scripts) WITHOUT pushing, so the
//! forward stack and the history length survive; a stripped
//! entry (beyond the 20-entry HTML cap, M47 Phase 3) is
//! re-fetched and REPLACED, never pushed; a failed refetch
//! rolls the index back and leaves the document untouched.

use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use veyra_dom::traversal::get_element_by_id;
use veyra_engine_api::{
    Config, Engine, HttpClient, HttpResponse, JsValue, NetConfig, NetError, NetworkEvent,
    NetworkKind,
};

/// Text of the element with `id` in the active document.
fn text_of(engine: &Engine, id: &str) -> Option<String> {
    let doc = engine.browser().active_tab().document.as_ref()?;
    let node = get_element_by_id(&doc.root, id)?;
    Some(veyra_dom::text_content(&node))
}

fn page_html(marker: &str) -> String {
    // No `#` colours (a `#` would start a URL fragment in the
    // `data:` URL) and no `&`/`?`: the page is navigated to
    // via a `data:text/html,` URL. The inline script proves
    // the fresh-`TabJs` claim twice: it re-runs on every
    // traversal (text becomes `{marker}-js`), and its
    // `window.__n` counter restarts at 1 (no stale realm).
    format!(
        "<title>Page {marker}</title><style>div{{color:red}}</style>\
         <div id=\"m\">{marker}</div><div id=\"c\">0</div>\
         <script>window.__n = (window.__n || 0) + 1;\
         document.getElementById('m').textContent = '{marker}-js';\
         document.getElementById('c').textContent = String(window.__n);</script>"
    )
}

fn goto_data(engine: &mut Engine, marker: &str) {
    engine
        .navigate(&format!("data:text/html,{}", page_html(marker)))
        .unwrap();
}

fn tab_id(engine: &Engine) -> u64 {
    engine.browser().active_tab().id
}

/// `getComputedStyle` colour of `#m` on the active tab —
// captured on first load and compared after traversal, so
// the assertion is self-consistent (no hardcoded
/// serialization of the colour value).
#[cfg(feature = "js")]
fn computed_color(engine: &mut Engine) -> String {
    // Only the 7 driver-read camelCase props are accessors;
    // any other property goes through getPropertyValue.
    match engine
        .evaluate_js("getComputedStyle(document.getElementById('m')).getPropertyValue('color')")
    {
        Ok(JsValue::String(s)) => s,
        other => panic!("getComputedStyle().getPropertyValue('color') must be a string, got {other:?}"),
    }
}

#[test]
#[cfg(feature = "js")]
fn traversal_reloads_fully_without_pushing() {
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    goto_data(&mut engine, "A");
    let color_a = computed_color(&mut engine);
    goto_data(&mut engine, "B");
    goto_data(&mut engine, "C");
    assert_eq!(engine.document_title(), "Page C");
    assert_eq!(text_of(&engine, "m").as_deref(), Some("C-js"));

    // History read: blank + A + B + C, current = 3.
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!(current, 3);
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[0].id, 0);
    assert_eq!(entries[3].id, 3);
    assert_eq!(entries[2].title, "Page B");
    assert!(entries[2].url.starts_with("data:text/html,"));

    // Back to B: title + body + JS re-ran + styles recomputed.
    assert_eq!(engine.navigate_to_history_entry(tab, 2).unwrap(), "Page B");
    assert_eq!(engine.document_title(), "Page B");
    assert_eq!(text_of(&engine, "m").as_deref(), Some("B-js"));
    assert_eq!(text_of(&engine, "c").as_deref(), Some("1")); // fresh realm
    assert_eq!(computed_color(&mut engine), color_a);
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!(current, 2);
    assert_eq!(entries.len(), 4); // no push

    // Back to A, then forward to B and C.
    assert_eq!(engine.navigate_to_history_entry(tab, 1).unwrap(), "Page A");
    assert_eq!(text_of(&engine, "m").as_deref(), Some("A-js"));
    assert_eq!(text_of(&engine, "c").as_deref(), Some("1"));
    assert_eq!(engine.navigate_to_history_entry(tab, 2).unwrap(), "Page B");
    assert_eq!(engine.navigate_to_history_entry(tab, 3).unwrap(), "Page C");
    assert_eq!(text_of(&engine, "m").as_deref(), Some("C-js"));

    // Back to the first entry (about:blank).
    assert_eq!(engine.navigate_to_history_entry(tab, 0).unwrap(), "");
    assert_eq!(engine.document_title(), "");
    let (current, _) = engine.navigation_history(tab).unwrap();
    assert_eq!(current, 0);
}

#[test]
fn unknown_entry_and_tab_are_honest_errors() {
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    goto_data(&mut engine, "A");
    assert!(engine.navigate_to_history_entry(tab, 99).is_err());
    assert!(engine.navigate_to_history_entry(9999, 0).is_err());
    assert!(engine.navigation_history(9999).is_none());
    // The failed traversals moved nothing.
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!(current, 1);
    assert_eq!(entries.len(), 2);
    assert_eq!(engine.document_title(), "Page A");
}

#[test]
#[cfg(feature = "js")]
fn push_after_back_truncates_forward_and_reload_does_not_push() {
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    goto_data(&mut engine, "A");
    goto_data(&mut engine, "B");
    goto_data(&mut engine, "C");
    // Back to B, then a NEW navigation: forward history dies.
    engine.navigate_to_history_entry(tab, 2).unwrap();
    goto_data(&mut engine, "D");
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!(current, 3);
    assert_eq!(entries.len(), 4); // blank, A, B, D — C is gone
    assert_eq!(entries[3].title, "Page D");
    assert!(engine.navigate_to_history_entry(tab, 4).is_err());

    // Reload after a back replaces, does not push: back to B,
    // reload, forward to D still works.
    engine.navigate_to_history_entry(tab, 2).unwrap();
    assert_eq!(engine.document_title(), "Page B");
    assert!(engine.browser_mut().reload());
    assert_eq!(engine.document_title(), "Page B");
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!(current, 2);
    assert_eq!(entries.len(), 4);
    assert_eq!(engine.navigate_to_history_entry(tab, 3).unwrap(), "Page D");
    assert_eq!(text_of(&engine, "m").as_deref(), Some("D-js"));
}

/// A stub HTTP client: every `fetch_raw` returns a canned
/// HTML page whose title/body name the URL's last segment,
/// unless `fail` is set — then every fetch is refused.
struct StubClient {
    fetches: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
    config: NetConfig,
}

impl HttpClient for StubClient {
    fn fetch(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch_raw(context, url)
    }

    fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch_raw(context, url)
    }

    fn fetch_raw(&mut self, _context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return Err(NetError::Connect("stub client refuses all fetches".to_string()));
        }
        let name = url.rsplit('/').next().unwrap_or("page");
        let body = format!(
            "<title>Page {name}</title><div id=\"m\">{name}</div>",
            name = name
        );
        Ok(HttpResponse::synthetic(
            url,
            200,
            vec![("content-type".to_string(), "text/html".to_string())],
            body.into_bytes(),
        ))
    }

    fn config(&self) -> &NetConfig {
        &self.config
    }

    fn cache_stats(&self) -> (usize, usize) {
        (0, 0)
    }

    fn cookie_count(&self) -> usize {
        0
    }
}

#[test]
#[cfg(feature = "network")]
fn stripped_entry_is_refetched_and_replaced_not_pushed() {
    let fetches = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(false));
    let mut engine = Engine::new(Config::default());
    engine.set_http_client(Box::new(StubClient {
        fetches: Arc::clone(&fetches),
        fail: Arc::clone(&fail),
        config: NetConfig::default(),
    }));
    let tab = tab_id(&engine);
    for i in 0..22 {
        engine
            .navigate_network(&format!("http://127.0.0.1:9/page-{i}"))
            .unwrap();
    }
    // blank + 22 pages; only the last 20 keep their HTML, so
    // entries 0..3 are stripped (blank, page-0, page-1).
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (22, 23));
    assert!(engine.browser().active_tab().history.entries()[1]
        .html
        .is_none());
    assert_eq!(fetches.load(Ordering::SeqCst), 22);

    // Traverse to the stripped page-0: one refetch, replace
    // (length unchanged), title + body from the refetch.
    assert_eq!(
        engine.navigate_to_history_entry(tab, 1).unwrap(),
        "Page page-0"
    );
    assert_eq!(fetches.load(Ordering::SeqCst), 23);
    assert_eq!(text_of(&engine, "m").as_deref(), Some("page-0"));
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (1, 23));
    assert!(engine.browser().active_tab().history.entries()[1]
        .html
        .is_some());
    // Forward still works from the replaced entry.
    assert_eq!(
        engine.navigate_to_history_entry(tab, 22).unwrap(),
        "Page page-21"
    );
}

#[test]
#[cfg(feature = "network")]
fn stored_http_traversal_records_the_memory_served_document_triplet() {
    // The Gate 1 root cause, pinned at the engine level: a
    // traversal to a STORED http(s) entry performs no fetch,
    // yet the driver needs the document's `requestWillBeSent`
    // (requestId == loaderId, type Document) BEFORE the
    // commit, or `page.goBack()` navigates and still returns
    // `null`. The engine synthesizes the triplet from the
    // stored bytes (status 200, text/html) — and records NO
    // document event for a local scheme (blank here).
    let fetches = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(false));
    let mut engine = Engine::new(Config::default());
    engine.set_http_client(Box::new(StubClient {
        fetches: Arc::clone(&fetches),
        fail: Arc::clone(&fail),
        config: NetConfig::default(),
    }));
    let tab = tab_id(&engine);
    // blank(0) a(1) b(2) c(3) d(4): parking c evicts a from
    // the bfcache (cap 2), so the walk back to a is a STORED
    // traversal again (M181: a bfcache restore records no
    // document request at all — asserted on the way).
    for name in ["page-a", "page-b", "page-c", "page-d"] {
        engine
            .navigate_network(&format!("http://127.0.0.1:9/{name}"))
            .unwrap();
    }
    assert_eq!(fetches.load(Ordering::SeqCst), 4);
    let _ = engine.take_network_events_for(tab);
    // Back to c: bfcache restore — no document triplet.
    assert_eq!(
        engine.navigate_to_history_entry(tab, 3).unwrap(),
        "Page page-c"
    );
    assert!(
        engine
            .take_network_events_for(tab)
            .iter()
            .all(|e| !matches!(
                e,
                NetworkEvent::RequestWillBeSent {
                    kind: NetworkKind::Document,
                    ..
                }
            )),
        "a bfcache restore must not synthesize a document request"
    );
    engine.navigate_to_history_entry(tab, 2).unwrap();
    let _ = engine.take_network_events_for(tab);

    assert_eq!(
        engine.navigate_to_history_entry(tab, 1).unwrap(),
        "Page page-a"
    );
    // No refetch for a stored entry.
    assert_eq!(fetches.load(Ordering::SeqCst), 4);
    let loader_id = engine.current_loader_id().to_string();
    let events = engine.take_network_events_for(tab);
    assert!(
        matches!(
            events.first(),
            Some(NetworkEvent::RequestWillBeSent {
                request_id,
                loader_id: event_loader,
                kind: NetworkKind::Document,
                ..
            }) if request_id == &loader_id && event_loader == &loader_id
        ),
        "first event must be the document requestWillBeSent with requestId == loaderId, got {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            NetworkEvent::ResponseReceived {
                request_id,
                kind: NetworkKind::Document,
                ..
            } if request_id == &loader_id
        )),
        "triplet must include responseReceived, got {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            NetworkEvent::LoadingFinished { request_id, .. } if request_id == &loader_id
        )),
        "triplet must include loadingFinished, got {events:?}"
    );

    // Traversal to the blank: no document event at all.
    assert_eq!(engine.navigate_to_history_entry(tab, 0).unwrap(), "");
    assert!(
        engine
            .take_network_events_for(tab)
            .iter()
            .all(|e| !matches!(
                e,
                NetworkEvent::RequestWillBeSent {
                    kind: NetworkKind::Document,
                    ..
                }
            )),
        "a blank traversal must not synthesize a document request"
    );
}

#[test]
fn reload_after_a_back_preserves_the_forward_stack() {
    // Gate 1 step 8, pinned at the engine level: the CDP
    // reload path re-navigated WITH push (M21 era), so a
    // reload after a back silently truncated the forward
    // stack. `reload_with_loader` replaces instead — the
    // forward entry survives and the length is unchanged.
    // NOTE: no script-marker assertion here — without the
    // `js` feature scripts never run, so the marker stays
    // "A"; the re-run on reload is proven by the cfg(js)
    // traversal test and by Gate 1 step 8.
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    goto_data(&mut engine, "A");
    goto_data(&mut engine, "B");
    assert_eq!(
        engine.navigate_to_history_entry(tab, 1).unwrap(),
        "Page A"
    );
    assert_eq!(
        engine
            .reload_with_loader("loader-test".to_string())
            .unwrap(),
        "Page A"
    );
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (1, 3));
    assert_eq!(
        engine.navigate_to_history_entry(tab, 2).unwrap(),
        "Page B"
    );
}

#[test]
#[cfg(feature = "js")]
fn reload_after_a_back_reruns_scripts() {
    // Companion to the test above: with `js` on, a reload
    // after a back re-runs the page's script in a fresh
    // realm (the marker is re-set, the counter restarts
    // at 1) — the same fresh-`TabJs` proof the traversal
    // test makes for back/forward.
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    goto_data(&mut engine, "A");
    goto_data(&mut engine, "B");
    assert_eq!(
        engine.navigate_to_history_entry(tab, 1).unwrap(),
        "Page A"
    );
    assert_eq!(
        engine
            .reload_with_loader("loader-test".to_string())
            .unwrap(),
        "Page A"
    );
    assert_eq!(text_of(&engine, "m").as_deref(), Some("A-js"));
    assert_eq!(text_of(&engine, "c").as_deref(), Some("1"));
}

#[test]
#[cfg(feature = "network")]
fn failed_refetch_rolls_the_index_back() {
    let fetches = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(false));
    let mut engine = Engine::new(Config::default());
    engine.set_http_client(Box::new(StubClient {
        fetches: Arc::clone(&fetches),
        fail: Arc::clone(&fail),
        config: NetConfig::default(),
    }));
    let tab = tab_id(&engine);
    for i in 0..22 {
        engine
            .navigate_network(&format!("http://127.0.0.1:9/page-{i}"))
            .unwrap();
    }
    assert_eq!(engine.document_title(), "Page page-21");
    fail.store(true, Ordering::SeqCst);
    // Entry 1 is stripped; the refetch fails honestly.
    assert!(engine.navigate_to_history_entry(tab, 1).is_err());
    // Index rolled back, document untouched.
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (22, 23));
    assert_eq!(engine.document_title(), "Page page-21");
    assert_eq!(text_of(&engine, "m").as_deref(), Some("page-21"));
}

#[test]
#[cfg(feature = "js")]
fn history_nav_methods_exist_and_length_follows_traversal() {
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    // Fresh tab: one entry (about:blank).
    assert_eq!(
        engine.evaluate_js("history.length").unwrap(),
        JsValue::Number(1.0)
    );
    goto_data(&mut engine, "A");
    goto_data(&mut engine, "B");
    assert_eq!(
        engine.evaluate_js("history.length").unwrap(),
        JsValue::Number(3.0)
    );
    // M57: the navigation methods exist now (they were
    // deliberately absent in M52) — real functions, never fakes.
    for method in ["back", "forward", "go", "pushState", "replaceState"] {
        assert_eq!(
            engine
                .evaluate_js(&format!("typeof history.{method}"))
                .unwrap(),
            JsValue::String("function".to_string())
        );
    }
    assert_eq!(
        engine.evaluate_js("history.state").unwrap(),
        JsValue::Null
    );
    assert_eq!(
        engine
            .evaluate_js("history.scrollRestoration")
            .unwrap(),
        JsValue::String("auto".to_string())
    );
    // Traversal rebuilds the runtime, so the snapshot follows.
    engine.navigate_to_history_entry(tab, 1).unwrap();
    assert_eq!(
        engine.evaluate_js("history.length").unwrap(),
        JsValue::Number(3.0)
    );
}

#[test]
#[cfg(feature = "js")]
fn stripped_data_entry_is_decoded_from_its_url() {
    let mut engine = Engine::new(Config::default());
    let tab = tab_id(&engine);
    for i in 0..21 {
        goto_data(&mut engine, &format!("{i}"));
    }
    // blank + 21 pages; entries 0..2 stripped (blank, page 0).
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (21, 22));
    assert!(engine.browser().active_tab().history.entries()[1]
        .html
        .is_none());
    // Back to the stripped page 0: decoded from the URL, JS
    // re-runs, length unchanged.
    assert_eq!(
        engine.navigate_to_history_entry(tab, 1).unwrap(),
        "Page 0"
    );
    assert_eq!(text_of(&engine, "m").as_deref(), Some("0-js"));
    let (current, entries) = engine.navigation_history(tab).unwrap();
    assert_eq!((current, entries.len()), (1, 22));
}
