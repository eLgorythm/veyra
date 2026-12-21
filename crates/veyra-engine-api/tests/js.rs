//! Engine-level JavaScript integration tests (M7–M8): inline
//! scripts run on load, DOM mutations re-render to pixels, click
//! listeners fire through `dispatch_click`, disabled / no-`js`
//! builds stay inert, and external `<script src>` is fetched (M8)
//! — a failed fetch is recorded and never stops later scripts.

#[cfg(feature = "js")]
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use veyra_dom::traversal::get_element_by_id;
use veyra_engine_api::{
    collect_scripts, count_skipped_scripts, parse_document, Config, Engine,
};
#[cfg(feature = "js")]
use veyra_engine_api::{HttpClient, HttpResponse, NetConfig, NetError};

fn engine_with(html: &str) -> Engine {
    let mut engine = Engine::new(Config::default());
    engine.load_html("test", html);
    engine
}

/// Text of the element with `id` in the active document.
fn text_of(engine: &Engine, id: &str) -> Option<String> {
    let doc = engine.browser().active_tab().document.as_ref()?;
    let node = get_element_by_id(&doc.root, id)?;
    Some(veyra_dom::text_content(&node))
}

/// An `HttpClient` that counts every fetch attempt and refuses all
/// of them. Used to prove an external `<script src>` is never
/// fetched: the counter must stay at zero after loading the page.
#[cfg(feature = "js")]
struct CountingClient {
    calls: Arc<AtomicUsize>,
    config: NetConfig,
}

#[cfg(feature = "js")]
impl HttpClient for CountingClient {
    fn fetch(&mut self, _context: &str, _url: &str) -> Result<HttpResponse, NetError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(NetError::Connect("counting client refuses all fetches".to_string()))
    }

    fn fetch_no_cache(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch(context, url)
    }

    fn fetch_raw(&mut self, context: &str, url: &str) -> Result<HttpResponse, NetError> {
        self.fetch(context, url)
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
#[cfg(feature = "js")]
fn script_sets_text_content_and_changes_pixels() {
    let html = "<!DOCTYPE html><html><head><style>div{font-size:16px}</style></head>\
        <body style=\"margin:0\"><div id=\"t\">Hello</div>\
        <script>document.getElementById('t').textContent = 'World';</script>\
        </body></html>";
    let mut engine = engine_with(html);

    // DOM changed by the script.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("World"));
    assert!(engine.script_errors().is_empty());

    // The same page with scripts disabled renders differently:
    // the mutation must be visible in pixels, not just in the DOM.
    let mut control = Engine::new(Config::default());
    control.set_scripts_enabled(false);
    control.load_html("test", html);
    assert_eq!(text_of(&control, "t").as_deref(), Some("Hello"));

    let frame = engine.composite_now();
    let control_frame = control.composite_now();
    assert_eq!(
        (frame.pixmap.width, frame.pixmap.height),
        (control_frame.pixmap.width, control_frame.pixmap.height)
    );
    #[cfg(feature = "skia")]
    assert_ne!(
        frame.pixmap.rgba, control_frame.pixmap.rgba,
        "script-mutated text must paint different pixels than the unmutated page"
    );
    #[cfg(not(feature = "skia"))]
    {
        let _ = (frame, control_frame);
    }
}

#[test]
#[cfg(feature = "js")]
fn script_appends_element_and_it_is_painted() {
    let html = "<!DOCTYPE html><html><body style=\"margin:0\">\
        <div id=\"root\"></div>\
        <script>\
        let d = document.createElement('div');\
        d.setAttribute('style', 'width:60px;height:40px;background-color:red');\
        d.textContent = 'new';\
        document.getElementById('root').appendChild(d);\
        </script></body></html>";
    let mut engine = engine_with(html);

    // The appended element is in the DOM and in the display list.
    assert_eq!(text_of(&engine, "root").as_deref(), Some("new"));
    let texts = engine.paint().count_kind("Text");
    assert_eq!(texts, 1, "appended text must reach the display list");

    // And it paints red pixels where the div is (top-left area).
    #[cfg(feature = "skia")]
    {
        let frame = engine.composite_now();
        assert_eq!(
            frame.pixmap.pixel(30, 20).unwrap(),
            veyra_engine_api::PaintColor::new(255, 0, 0, 255),
            "appended red div must paint red pixels"
        );
    }
}

#[test]
#[cfg(feature = "js")]
fn click_listener_registered_by_script_fires_through_dispatch_click() {
    let html = "<!DOCTYPE html><html><body>\
        <div id=\"btn\">off</div>\
        <script>\
        document.getElementById('btn').addEventListener('click', () => {\
            document.getElementById('btn').textContent = 'on';\
        });\
        </script></body></html>";
    let mut engine = engine_with(html);
    assert_eq!(text_of(&engine, "btn").as_deref(), Some("off"));

    let doc = engine
        .browser()
        .active_tab()
        .document
        .as_ref()
        .expect("document loaded");
    let btn = get_element_by_id(&doc.root, "btn").expect("button exists");
    assert!(engine.dispatch_click(&btn));
    assert_eq!(text_of(&engine, "btn").as_deref(), Some("on"));
}

#[test]
fn scripts_disabled_leaves_dom_byte_identical_to_parsed() {
    let html = "<!DOCTYPE html><html><head><title>T</title></head><body>\
        <div id=\"t\">Hello</div>\
        <script>document.getElementById('t').textContent = 'World';</script>\
        <script>console.log('should not run');</script>\
        </body></html>";
    let mut engine = Engine::new(Config::default());
    engine.set_scripts_enabled(false);
    engine.load_html("test", html);

    // Exactly as parsed: no script ran, nothing logged.
    let parsed = parse_document(html).document;
    assert_eq!(engine.outer_html(), Some(parsed.outer_html()));
    assert!(engine.console_logs().is_empty());
    assert!(engine.script_errors().is_empty());
    assert_eq!(text_of(&engine, "t").as_deref(), Some("Hello"));
}

#[test]
#[cfg(feature = "js")]
fn throwing_script_does_not_stop_later_scripts_or_break_the_engine() {
    let html = "<!DOCTYPE html><html><body>\
        <div id=\"t\">a</div>\
        <script>throw new Error('kaboom');</script>\
        <script>document.getElementById('t').textContent = 'b';</script>\
        <script>console.log('still running');</script>\
        </body></html>";
    let mut engine = engine_with(html);
    assert_eq!(text_of(&engine, "t").as_deref(), Some("b"));
    assert_eq!(engine.console_logs().len(), 1);
    assert_eq!(engine.console_logs()[0].message, "still running");
    // The throwing script is recorded, exactly once.
    assert_eq!(engine.script_errors().len(), 1);
    assert!(engine.script_errors()[0].message.contains("kaboom"));
    // The engine still works afterwards.
    assert!(engine.dispatch_click(
        &get_element_by_id(
            &engine
                .browser()
                .active_tab()
                .document
                .as_ref()
                .unwrap()
                .root,
            "t"
        )
        .unwrap()
    ));
}

#[test]
#[cfg(feature = "js")]
fn run_scripts_is_idempotent_per_document_load() {
    let html = "<!DOCTYPE html><html><body>\
        <div id=\"t\">0</div>\
        <script>document.getElementById('t').textContent = String(Number(document.getElementById('t').textContent) + 1);</script>\
        </body></html>";
    let mut engine = engine_with(html);
    assert_eq!(text_of(&engine, "t").as_deref(), Some("1"));
    // load_html already ran the scripts; an explicit second call
    // must be a no-op (counter stays 1, not 2).
    let outcome = engine.run_scripts();
    assert_eq!(outcome.ran, 0);
    assert_eq!(text_of(&engine, "t").as_deref(), Some("1"));
    // A fresh load resets the guard.
    engine.load_html("test", html);
    assert_eq!(text_of(&engine, "t").as_deref(), Some("1"));
}

#[test]
#[cfg(feature = "js")]
fn external_script_fetch_failure_does_not_stop_page() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut engine = Engine::new(Config::default());
    engine.set_http_client(Box::new(CountingClient {
        calls: Arc::clone(&calls),
        config: NetConfig::default(),
    }));
    engine.load_html(
        "test",
        "<!DOCTYPE html><html><body>\
        <div id=\"t\">Hello</div>\
        <script src=\"http://127.0.0.1:9/evil.js\"></script>\
        <script>document.getElementById('t').textContent = 'World';</script>\
        </body></html>",
    );
    // M8: the external script IS fetched (one attempt, refused by
    // the counting client). The failure is recorded, the script is
    // skipped, and the later inline script still runs.
    assert_eq!(text_of(&engine, "t").as_deref(), Some("World"));
    assert_eq!(calls.load(Ordering::SeqCst), 1, "one fetch attempt for <script src>");
    assert_eq!(engine.resource_errors().len(), 1);
    assert!(engine.resource_errors()[0].url.contains("evil.js"));
    assert_eq!(engine.resource_stats().failed, 1);

    // The counting client really is wired in: a direct fetch counts.
    let _ = engine.http_client().fetch("default", "http://127.0.0.1:9/probe");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// Collection is feature-independent (no JS runs here): the inline
/// module is an entry; the JSON script is not.
#[test]
fn module_scripts_are_collected_and_non_classic_types_are_skipped() {
    let html = "<!DOCTYPE html><html><body>\
        <div id=\"t\">Hello</div>\
        <script type=\"module\">document.getElementById('t').textContent = 'mod';</script>\
        <script type=\"application/json\">{\"x\": 1}</script>\
        <script src=\"https://example.com/x.js\"></script>\
        </body></html>";
    let document = parse_document(html).document;
    let scripts = collect_scripts(&document);
    // M10: the inline module is an entry; the JSON script is not.
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0].kind, veyra_engine_api::ScriptKind::Module);
    let skipped = count_skipped_scripts(&document);
    assert_eq!(skipped.modules, 0);
    assert_eq!(skipped.types, 1);
    assert_eq!(skipped.external, 1);
}

/// Through the engine: the module ran, the JSON script did not.
/// Needs the `js` feature — without it the module is inert (see
/// `no_js_feature_scripts_are_inert` below).
#[test]
#[cfg(feature = "js")]
fn module_scripts_run_through_the_engine() {
    let html = "<!DOCTYPE html><html><body>\
        <div id=\"t\">Hello</div>\
        <script type=\"module\">document.getElementById('t').textContent = 'mod';</script>\
        <script type=\"application/json\">{\"x\": 1}</script>\
        <script src=\"https://example.com/x.js\"></script>\
        </body></html>";
    let engine = engine_with(html);
    assert_eq!(text_of(&engine, "t").as_deref(), Some("mod"));
    assert!(engine.script_errors().is_empty());
}

/// Without the `js` feature the DOM must be exactly as parsed:
/// scripts are inert even though they are present in the document.
/// Module scripts are inert too (M10: counted as skipped in the
/// executor outcome, never executed).
#[test]
#[cfg(not(feature = "js"))]
fn no_js_feature_scripts_are_inert() {
    let html = "<!DOCTYPE html><html><body>\
        <div id=\"t\">Hello</div>\
        <script>document.getElementById('t').textContent = 'World';</script>\
        <script type=\"module\">document.getElementById('t').textContent = 'mod';</script>\
        </body></html>";
    let engine = engine_with(html);
    let parsed = parse_document(html).document;
    assert_eq!(engine.outer_html(), Some(parsed.outer_html()));
    assert_eq!(text_of(&engine, "t").as_deref(), Some("Hello"));
    assert!(engine.console_logs().is_empty());
    assert!(engine.script_errors().is_empty());
}
