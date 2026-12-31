use super::*;
use veyra_core::VEYRA_USER_AGENT;
use veyra_dom::get_element_by_id;
use veyra_html::parse_document;

use super::tests_a::{canned_hook, cors_canned_hook, eval, eval_bool, eval_num, eval_str, runtime_at_example, runtime_for};

/// M65: a POST with a string body reaches the hook with the
/// method, the exact bytes, and the default content-type —
/// unless the caller set one, which wins (no duplicate).
#[test]
fn fetch_post_sends_string_body_with_default_content_type() {
    let seen: Rc<
        RefCell<Vec<(String, String, Vec<(String, String)>, Option<Vec<u8>>, CredentialsMode)>>,
    > = Rc::new(RefCell::new(Vec::new()));
    let seen_c = seen.clone();
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(Rc::new(
        move |url: &str,
              method: &str,
              headers: &[(String, String)],
              body: Option<&[u8]>,
              credentials: CredentialsMode| {
            seen_c.borrow_mut().push((
                url.to_string(),
                method.to_string(),
                headers.to_vec(),
                body.map(|b| b.to_vec()),
                credentials,
            ));
            Ok(FetchResult {
                status: 200,
                headers: vec![(
                    "Content-Type".to_string(),
                    "application/json".to_string(),
                )],
                body: b"{\"a\":1}".to_vec(),
                final_url: url.to_string(),
                redirected: false,
            })
        },
    ));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('/api/data', { method: 'POST', body: 'hello=1' });
            window.__out = (await r.text());
            const r2 = await fetch('/api/data', { method: 'POST', body: 'x', headers: { 'Content-Type': 'application/json' } });
            window.__out += '|' + (await r2.text());
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(eval_str(&mut rt, "window.__out"), "{\"a\":1}|{\"a\":1}");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].1, "POST");
    assert_eq!(seen[0].3.as_deref(), Some(b"hello=1".as_slice()));
    assert!(
        seen[0].2.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type")
            && v == "text/plain;charset=UTF-8"),
        "default content-type appended: {:?}",
        seen[0].2
    );
    assert_eq!(seen[1].3.as_deref(), Some(b"x".as_slice()));
    let cts: Vec<&(String, String)> = seen[1]
        .2
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .collect();
    assert_eq!(cts.len(), 1, "caller content-type wins, no duplicate");
    assert_eq!(cts[0].1, "application/json");
}

/// M152: `Response.redirected` is the plumbed
/// `FetchResult.redirected` (true iff a hop was followed)
/// and `Response.clone()` preserves type, url,
/// `redirected`, status, headers, and body. The opaque arm
/// is always `redirected === false` (its URL list is « »)
/// even when the hook reports hops. M167: `text()` /
/// `json()` consume the body, so a clone after `text()`
/// now throws `TypeError` — but the clone itself never
/// disturbs the original, which stays readable after the
/// clone (this test clones BEFORE any `text()`).
#[test]
fn fetch_response_redirected_and_clone() {
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(Rc::new(
        move |url: &str,
              _method: &str,
              _headers: &[(String, String)],
              _body: Option<&[u8]>,
              _credentials: CredentialsMode| {
            match url {
                "http://example.com/api/redir" => Ok(FetchResult {
                    status: 200,
                    headers: vec![(
                        "Content-Type".to_string(),
                        "application/json".to_string(),
                    )],
                    body: b"{\"a\":1}".to_vec(),
                    final_url: url.to_string(),
                    redirected: true,
                }),
                "http://example.com/api/data" => Ok(FetchResult {
                    status: 200,
                    headers: vec![(
                        "Content-Type".to_string(),
                        "application/json".to_string(),
                    )],
                    body: b"{\"a\":1}".to_vec(),
                    final_url: url.to_string(),
                    redirected: false,
                }),
                "http://other.com/api/data" => Ok(FetchResult {
                    status: 200,
                    headers: vec![(
                        "Content-Type".to_string(),
                        "application/json".to_string(),
                    )],
                    body: b"{\"a\":1}".to_vec(),
                    final_url: url.to_string(),
                    redirected: true,
                }),
                _ => Err("network down".to_string()),
            }
        },
    ));
    eval(
        &mut rt,
        r#"
        window.__out = '';
        (async () => {
            const r = await fetch('/api/redir');
            const c = r.clone();
            const cc = c.clone();
            // M152 note: Veyra's `Headers` has only `get` /
            // `has` (M83 Tier 1) — there is no `Headers.set`
            // to mutate with, so header independence is
            // asserted as fresh-object identity + equal
            // contents (each `build_response_object` call
            // builds a NEW `Headers` object from the list).
            window.__out = [
                r.redirected, c.redirected, cc.redirected,
                r.url, c.url,
                r.type, c.type,
                r.status, c.status,
                r.headers.get('Content-Type'), c.headers.get('Content-Type'),
                r.headers !== c.headers, c.headers !== cc.headers,
                await r.text(), await c.text(), await cc.text(),
            ].join('|');
            const d = await fetch('/api/data');
            window.__out += ';' + [d.redirected, d.clone().redirected].join('|');
            const o = await fetch('http://other.com/api/data', { mode: 'no-cors' });
            const oc = o.clone();
            window.__out += ';' + [o.type, o.status, o.url, o.redirected, oc.redirected, oc.type].join('|');
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__out"),
        "true|true|true|http://example.com/api/redir|http://example.com/api/redir|basic|basic|200|200|application/json|application/json|true|true|{\"a\":1}|{\"a\":1}|{\"a\":1};false|false;opaque|0||false|false|opaque"
    );
}

/// M65: a non-string body rejects with a `TypeError` instead
/// of silently stringifying to `"[object Object]"` — and the
/// hook is never called. M83: a plain object still rejects;
/// the supported non-string bodies are `FormData` /
/// `URLSearchParams` / `Blob` / `ArrayBuffer` / views (see
/// `fetch_companions.rs`).
#[test]
fn fetch_post_non_string_body_rejects() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt = runtime_at_example("<html><body></body></html>");
    rt.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt,
        r#"
        window.__err = '';
        (async () => {
            try { await fetch('/api/data', { method: 'POST', body: { a: 1 } }); }
            catch (e) { window.__err = e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:fetch() body has an unsupported type"
    );
    assert!(seen.borrow().is_empty(), "the hook was never called");
}

#[test]
fn fetch_without_hook_or_document_url_rejects() {
    // No hook installed: same-origin URL still rejects.
    let mut rt = runtime_at_example("<html><body></body></html>");
    eval(
        &mut rt,
        r#"
        window.__err = '';
        (async () => {
            try { await fetch('/api/data'); }
            catch (e) { window.__err = e.name + ':' + e.message; }
        })();
        "#,
    );
    rt.drain_jobs();
    assert_eq!(
        eval_str(&mut rt, "window.__err"),
        "TypeError:fetch is not available: no fetch hook installed"
    );

    // No document URL: even with a hook, there is no origin to
    // match, so the fetch rejects (fail closed).
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut rt2 = BoaRuntime::new_empty().unwrap();
    rt2.set_fetch_hook(canned_hook(seen.clone()));
    eval(
        &mut rt2,
        r#"
        window.__err = '';
        (async () => {
            try { await fetch('https://example.com/api/data'); }
            catch (e) { window.__err = e.name + ':' + e.message; }
        })();
        "#,
    );
    rt2.drain_jobs();
    assert_eq!(
        eval_str(&mut rt2, "window.__err"),
        "TypeError:cross-origin fetch not supported"
    );
    assert!(seen.borrow().is_empty());
}

#[test]
fn event_capture_order_and_current_target() {
    let html = "<html><body><div id=\"d\"><button id=\"b\">x</button></div></body></html>";
    let doc = parse_document(html).document;
    let button = get_element_by_id(&doc.root, "b").unwrap();
    let mut rt = BoaRuntime::new(&doc).unwrap();
    eval(
        &mut rt,
        r#"
        window.__order = [];
        const log = (label) => (e) => { window.__order.push(label + ':' + e.currentTarget.tagName); };
        document.documentElement.addEventListener('click', log('html-cap'), true);
        document.getElementById('d').addEventListener('click', log('div-cap'), true);
        document.getElementById('b').addEventListener('click', log('btn'));
        document.getElementById('d').addEventListener('click', log('div-bub'));
        document.documentElement.addEventListener('click', log('html-bub'));
        "#,
    );
    assert!(rt.dispatch_click(&button));
    assert_eq!(
        eval_str(&mut rt, "window.__order.join(',')"),
        "html-cap:HTML,div-cap:DIV,btn:BUTTON,div-bub:DIV,html-bub:HTML"
    );
}

#[test]
fn event_stop_propagation_and_prevent_default() {
    let html = "<html><body><div id=\"d\"><button id=\"b\">x</button></div></body></html>";
    let doc = parse_document(html).document;
    let button = get_element_by_id(&doc.root, "b").unwrap();
    let mut rt = BoaRuntime::new(&doc).unwrap();
    eval(
        &mut rt,
        r#"
        window.__ran = [];
        document.getElementById('d').addEventListener('click', (e) => {
            window.__ran.push('div-cap');
            e.stopPropagation();
        }, true);
        document.getElementById('b').addEventListener('click', () => window.__ran.push('btn'));
        "#,
    );
    assert!(rt.dispatch_click(&button));
    assert_eq!(eval_str(&mut rt, "window.__ran.join(',')"), "div-cap");

    // preventDefault: dispatch returns false.
    let mut rt2 = BoaRuntime::new(&doc).unwrap();
    eval(
        &mut rt2,
        "document.getElementById('b').addEventListener('click', (e) => e.preventDefault());",
    );
    assert!(!rt2.dispatch_click(&button));
}

#[test]
fn event_remove_listener_and_click_method() {
    let html = "<html><body><button id=\"b\">x</button></body></html>";
    let doc = parse_document(html).document;
    let button = get_element_by_id(&doc.root, "b").unwrap();
    let mut rt = BoaRuntime::new(&doc).unwrap();
    eval(
        &mut rt,
        r#"
        window.__n = 0;
        window.__h = () => { window.__n += 1; };
        document.getElementById('b').addEventListener('click', window.__h);
        "#,
    );
    eval(&mut rt, "document.getElementById('b').click();");
    assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
    eval(
        &mut rt,
        "document.getElementById('b').removeEventListener('click', window.__h);",
    );
    eval(&mut rt, "document.getElementById('b').click();");
    assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
    // Rust-side dispatch reaches the same JS listener.
    assert!(rt.dispatch_click(&button));
    assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
}

#[test]
fn event_target_and_bubbles_flags() {
    let html = "<html><body><div id=\"d\"><button id=\"b\">x</button></div></body></html>";
    let doc = parse_document(html).document;
    let button = get_element_by_id(&doc.root, "b").unwrap();
    let mut rt = BoaRuntime::new(&doc).unwrap();
    eval(
        &mut rt,
        r#"
        window.__info = '';
        document.getElementById('d').addEventListener('click', (e) => {
            window.__info = e.target.tagName + '/' + e.type + '/' + e.bubbles + '/' + e.cancelable;
        });
        "#,
    );
    assert!(rt.dispatch_click(&button));
    assert_eq!(eval_str(&mut rt, "window.__info"), "BUTTON/click/true/true");
}

#[test]
fn rust_and_js_listeners_both_run() {
    use std::cell::Cell;
    use std::rc::Rc as StdRc;
    let html = "<html><body><button id=\"b\">x</button></body></html>";
    let doc = parse_document(html).document;
    let button = get_element_by_id(&doc.root, "b").unwrap();
    let rust_ran = StdRc::new(Cell::new(false));
    let rust_ran2 = rust_ran.clone();
    veyra_dom::add_event_listener(
        &button,
        "click",
        false,
        StdRc::new(move |_| rust_ran2.set(true)),
    );
    let mut rt = BoaRuntime::new(&doc).unwrap();
    eval(
        &mut rt,
        "window.__n = 0; document.getElementById('b').addEventListener('click', () => { window.__n += 1; });",
    );
    assert!(rt.dispatch_click(&button));
    assert!(rust_ran.get());
    assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
}

// -- M10: ES modules ------------------------------------------------

use crate::loader::ModuleFetchHook;

/// A runtime at `http://example.com/page.html` with a canned
/// module hook serving `map` (absolute URL → source) and
/// recording every URL it is asked for in `seen`.
fn module_runtime(
    map: HashMap<String, String>,
    seen: Rc<RefCell<Vec<String>>>,
) -> BoaRuntime {
    let mut doc = parse_document("<html><body></body></html>").document;
    doc.url = Some("http://example.com/page.html".to_string());
    let mut rt = BoaRuntime::new(&doc).unwrap();
    let hook: ModuleFetchHook = Rc::new(move |url: &str, _mode: crate::CredentialsMode| {
        seen.borrow_mut().push(url.to_string());
        map.get(url)
            .cloned()
            .ok_or_else(|| format!("could not find module `{url}`"))
    });
    rt.set_module_fetch_hook(hook);
    rt
}

fn seen_urls() -> Rc<RefCell<Vec<String>>> {
    Rc::new(RefCell::new(Vec::new()))
}

#[test]
fn module_dynamic_import_from_classic_uses_same_origin_mode() {
    // M142 (§2.2): a dynamic `import()` from a CLASSIC
    // script has no importing module, so its mode is the
    // default `same-origin` (`Referrer::Script` — no map
    // lookup). The specifier resolves against the document
    // URL (the classic referrer has no URL of its own).
    use crate::loader::ModuleFetchHook;
    let mut doc = parse_document("<html><body></body></html>").document;
    doc.url = Some("http://example.com/page.html".to_string());
    let mut rt = BoaRuntime::new(&doc).unwrap();
    let seen: Rc<RefCell<Vec<(String, crate::CredentialsMode)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let seen2 = Rc::clone(&seen);
    let hook: ModuleFetchHook =
        Rc::new(move |url: &str, mode: crate::CredentialsMode| {
            seen2.borrow_mut().push((url.to_string(), mode));
            match url {
                "http://example.com/lib.js" => {
                    Ok("export const v = 'lib-ok';".to_string())
                }
                other => Err(format!("could not find module `{other}`")),
            }
        });
    rt.set_module_fetch_hook(hook);
    rt.eval(
        "window.__p = import('./lib.js').then(m => { window.__m = m.v; });",
        "test",
    )
    .unwrap();
    let _ = rt.drain_jobs();
    assert_eq!(
        seen.borrow().as_slice(),
        &[(
            "http://example.com/lib.js".to_string(),
            crate::CredentialsMode::SameOrigin
        )]
    );
    assert_eq!(eval_str(&mut rt, "window.__m"), "lib-ok");
}

#[test]
fn module_worker_import_uses_default_same_origin_mode() {
    // M142 (§2.8): a worker runtime shares the document's
    // origin (`document_url` from the SAME `SharedDocState`)
    // and its loader reads the same hook, so a worker import
    // goes through the seam — with the DEFAULT `same-origin`
    // mode, because no `WorkerOptions.credentials` plumbing
    // exists (which IS the spec default).
    use crate::loader::ModuleFetchHook;
    let shared = Rc::new(RefCell::new(crate::runtime::SharedDocState {
        document_url: Some("http://example.com/page.html".to_string()),
        ..crate::runtime::SharedDocState::default()
    }));
    let mut worker = BoaRuntime::new_worker(&shared).unwrap();
    let seen: Rc<RefCell<Vec<(String, crate::CredentialsMode)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let seen2 = Rc::clone(&seen);
    let hook: ModuleFetchHook =
        Rc::new(move |url: &str, mode: crate::CredentialsMode| {
            seen2.borrow_mut().push((url.to_string(), mode));
            match url {
                "http://example.com/lib.js" => {
                    Ok("export const v = 'wlib';".to_string())
                }
                other => Err(format!("could not find module `{other}`")),
            }
        });
    worker.set_module_fetch_hook(hook);
    let (res, _) = worker.eval_module(
        "import { v } from './lib.js'; globalThis.__w = v;",
        "http://example.com/worker.js",
    );
    res.unwrap();
    assert_eq!(
        seen.borrow().as_slice(),
        &[(
            "http://example.com/lib.js".to_string(),
            crate::CredentialsMode::SameOrigin
        )]
    );
    assert_eq!(eval_str(&mut worker, "globalThis.__w"), "wlib");
}

#[test]
fn module_two_module_graph_named_default_and_dedupe() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(
            "http://example.com/b.js".to_string(),
            "export const x = 41; export default function greet() { return 'hi'; }"
                .to_string(),
        )]),
        seen.clone(),
    );
    // Two imports of the same URL from one entry = one fetch.
    let loaded = rt
        .eval_module(
            "import { x } from './b.js'; import def from './b.js'; import * as ns from './b.js'; window.__out = x + 1; window.__greet = def(); window.__ns = ns.x;",
            "http://example.com/page.html",
        )
        .0.unwrap();
    assert_eq!(loaded, 2, "entry + one dep");
    assert_eq!(eval_num(&mut rt, "window.__out"), 42.0);
    assert_eq!(eval_str(&mut rt, "window.__greet"), "hi");
    assert_eq!(eval_num(&mut rt, "window.__ns"), 41.0);
    assert_eq!(seen.borrow().as_slice(), ["http://example.com/b.js"]);
    assert_eq!(rt.module_count(), 1, "only the dep is cached");
}

#[test]
fn module_cycle_live_bindings() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([
            (
                "http://example.com/cycle-a.js".to_string(),
                "import { bVal } from './cycle-b.js'; export const aVal = 'A' + bVal; export function getA() { return aVal; }"
                    .to_string(),
            ),
            (
                "http://example.com/cycle-b.js".to_string(),
                "import { aVal } from './cycle-a.js'; export const bVal = 'B'; export function getB() { return 'B' + aVal; }"
                    .to_string(),
            ),
        ]),
        seen,
    );
    let loaded = rt
        .eval_module(
            "import { getA } from './cycle-a.js'; import { getB } from './cycle-b.js'; window.__cyc = getA() + '/' + getB();",
            "http://example.com/page.html",
        )
        .0.unwrap();
    assert_eq!(loaded, 3, "entry + a + b");
    assert_eq!(eval_str(&mut rt, "window.__cyc"), "AB/BAB");
}

#[test]
fn module_self_import_evaluates_once_and_tdz_throws() {
    // Regression test (Test262 `eval-self-once`,
    // `instn-named-bndng-*`): an entry that imports itself must
    // resolve to the SAME module identity, not a second parse
    // of the same URL. Before the entry was registered in the
    // loader cache, the self-import became a second module
    // that evaluated first — the entry body then ran a second
    // time (`__runs == 2`) and `typeof selfX` saw an already
    // initialized binding instead of throwing ReferenceError.
    let seen = seen_urls();
    let source = "import { x as selfX } from './self.js';\n\
        window.__tdz = (() => { try { typeof selfX; return 'no-throw'; } catch (e) { return e.name; } })();\n\
        export let x = 23;\n\
        window.__runs = (window.__runs || 0) + 1;\n\
        window.__x = x;"
        .to_string();
    let mut rt = module_runtime(
        HashMap::from([("http://example.com/self.js".to_string(), source.clone())]),
        seen.clone(),
    );
    let loaded = rt
        .eval_module(&source, "http://example.com/self.js")
        .0.unwrap();
    assert_eq!(loaded, 1, "entry only: the self-import is the entry itself");
    assert_eq!(seen.borrow().as_slice(), [] as [&str; 0], "self-import fetched nothing");
    assert_eq!(eval_num(&mut rt, "window.__runs"), 1.0, "evaluated exactly once");
    assert_eq!(eval_str(&mut rt, "window.__tdz"), "ReferenceError");
    assert_eq!(eval_num(&mut rt, "window.__x"), 23.0);
}

#[test]
fn module_re_exports_and_side_effect_import() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([
            (
                "http://example.com/b.js".to_string(),
                "export const x = 41;".to_string(),
            ),
            (
                "http://example.com/re.js".to_string(),
                "export * from './b.js'; export { x as ex } from './b.js';".to_string(),
            ),
            (
                "http://example.com/side.js".to_string(),
                "window.__side = (window.__side || 0) + 1;".to_string(),
            ),
        ]),
        seen,
    );
    rt.eval_module(
        "import { x, ex } from './re.js'; window.__re = x + ex;",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(eval_num(&mut rt, "window.__re"), 82.0);
    rt.eval_module("import './side.js';", "http://example.com/page.html")
        .0.unwrap();
    assert_eq!(eval_num(&mut rt, "window.__side"), 1.0);
}

#[test]
fn module_top_level_await_settles() {
    let seen = seen_urls();
    let mut rt = module_runtime(HashMap::new(), seen);
    rt.eval_module(
        "await Promise.resolve(5); window.__tla = 5;",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(eval_num(&mut rt, "window.__tla"), 5.0);
}

#[test]
fn module_dynamic_import_from_module_and_classic() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(
            "http://example.com/dyn.js".to_string(),
            "export const z = 7;".to_string(),
        )]),
        seen,
    );
    rt.eval_module(
        "const m = await import('./dyn.js'); window.__dyn = m.z;",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(eval_num(&mut rt, "window.__dyn"), 7.0);
    // Dynamic import from a classic script with a URL path.
    eval(
        &mut rt,
        "import('./dyn.js').then(m => { window.__dyn2 = m.z; });",
    );
    rt.drain_jobs();
    assert_eq!(eval_num(&mut rt, "window.__dyn2"), 7.0);
}

#[test]
fn module_import_meta_url_and_resolve() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(
            "http://example.com/meta.js".to_string(),
            "export const u = import.meta.url; export const hasResolve = typeof import.meta.resolve; export const rel = import.meta.resolve('./b.js'); export const parent = import.meta.resolve('../up.js'); export const root = import.meta.resolve('/root.js'); export const abs = import.meta.resolve('https://other.com/x.js'); function throws(s) { try { import.meta.resolve(s); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } } export const bare = throws('lodash'); export const scheme = throws('data:text/javascript,export{}'); export const jsScheme = throws('javascript:alert(1)'); export const empty = throws('');"
                .to_string(),
        )]),
        seen,
    );
    rt.eval_module(
        "import { u, hasResolve, rel, parent, root, abs, bare, scheme, jsScheme, empty } from './meta.js'; window.__u = u; window.__hr = hasResolve; window.__rel = rel; window.__parent = parent; window.__root = root; window.__abs = abs; window.__bare = bare; window.__scheme = scheme; window.__jsScheme = jsScheme; window.__empty = empty;",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(eval_str(&mut rt, "window.__u"), "http://example.com/meta.js");
    assert_eq!(eval_str(&mut rt, "window.__hr"), "function");
    assert_eq!(eval_str(&mut rt, "window.__rel"), "http://example.com/b.js");
    assert_eq!(eval_str(&mut rt, "window.__parent"), "http://example.com/up.js");
    assert_eq!(eval_str(&mut rt, "window.__root"), "http://example.com/root.js");
    // Syntactic only (§2.2): a cross-origin absolute URL
    // resolves to its string — importing it would still fail
    // at fetch time, but `resolve` does not check origin.
    assert_eq!(eval_str(&mut rt, "window.__abs"), "https://other.com/x.js");
    assert_eq!(
        eval_str(&mut rt, "window.__bare"),
        "TypeError:bare specifier not supported (no import maps): lodash"
    );
    assert_eq!(
        eval_str(&mut rt, "window.__scheme"),
        "TypeError:unsupported module scheme: data"
    );
    assert_eq!(
        eval_str(&mut rt, "window.__jsScheme"),
        "TypeError:unsupported module scheme: javascript"
    );
    assert_eq!(
        eval_str(&mut rt, "window.__empty"),
        "TypeError:empty module specifier"
    );
}

#[test]
fn module_import_meta_resolve_without_base_url_throws() {
    // No module path that parses as a URL ("test") and no
    // document URL (`new_empty`): there is nothing to resolve
    // against, so `resolve` throws TypeError.
    let mut rt = BoaRuntime::new_empty().unwrap();
    rt.eval_module(
        "globalThis.__r = (() => { try { import.meta.resolve('./b.js'); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })();",
        "test",
    )
    .0.unwrap();
    assert_eq!(
        eval_str(&mut rt, "globalThis.__r"),
        "TypeError:import.meta.resolve: no base URL for this module"
    );
}

#[test]
fn module_import_map_bare_import_and_resolve() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([
            (
                "http://example.com/lib.js".to_string(),
                "export const v = 'lib-ok';".to_string(),
            ),
            (
                "http://example.com/lib/sub.js".to_string(),
                "export const v = 'sub-ok';".to_string(),
            ),
        ]),
        seen,
    );
    // The map is registered before the entry module evaluates
    // (the engine does this at collection time); the loader
    // consults it for bare imports and `import.meta.resolve`
    // captures a clone of it in the native fn.
    let map = crate::import_map::ImportMap::parse(
        r#"{"imports": {
            "my-lib": "./lib.js",
            "my-lib/": "./lib/",
            "blocked": null
        }}"#,
        "http://example.com/page.html",
    )
    .unwrap();
    rt.set_import_map(Some(map));
    rt.eval_module(
        "import { v as libV } from 'my-lib'; import { v as subV } from 'my-lib/sub.js'; window.__lib = libV; window.__sub = subV; window.__resolved = import.meta.resolve('my-lib'); function throws(s) { try { import.meta.resolve(s); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } } window.__blocked = throws('blocked'); window.__unmapped = throws('unmapped');",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(eval_str(&mut rt, "window.__lib"), "lib-ok");
    assert_eq!(eval_str(&mut rt, "window.__sub"), "sub-ok");
    assert_eq!(
        eval_str(&mut rt, "window.__resolved"),
        "http://example.com/lib.js"
    );
    assert_eq!(
        eval_str(&mut rt, "window.__blocked"),
        "TypeError:bare specifier blocked by import map: blocked"
    );
    assert_eq!(
        eval_str(&mut rt, "window.__unmapped"),
        "TypeError:bare specifier not in import map: unmapped"
    );
}

/// M173: a scoped module graph — the entry module under
/// `/scope2/` resolves `a` from its scope, `b`/`c` from
/// top-level `"imports"`; `import.meta.resolve` respects
/// the scope through the same seam; a `null` entry in the
/// scope blocks with no fallback to top-level.
#[test]
fn module_import_map_scopes_referrer_aware_graph() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([
            (
                "http://example.com/dir/scope2-a.js".to_string(),
                "export const v = 'scope2-a';".to_string(),
            ),
            (
                "http://example.com/dir/top-a.js".to_string(),
                "export const v = 'top-a';".to_string(),
            ),
            (
                "http://example.com/dir/top-b.js".to_string(),
                "export const v = 'top-b';".to_string(),
            ),
            (
                "http://example.com/dir/top-c.js".to_string(),
                "export const v = 'top-c';".to_string(),
            ),
        ]),
        seen,
    );
    let map = crate::import_map::ImportMap::parse(
        r#"{"imports": {
            "a": "./top-a.js",
            "b": "./top-b.js",
            "c": "./top-c.js",
            "x": "./top-x.js"
        }, "scopes": {
            "/scope2/": {"a": "./scope2-a.js", "x": null}
        }}"#,
        "http://example.com/dir/page.html",
    )
    .unwrap();
    rt.set_import_map(Some(map));
    rt.eval_module(
        "import { v as a } from 'a'; import { v as b } from 'b'; import { v as c } from 'c'; globalThis.__a = a; globalThis.__b = b; globalThis.__c = c; globalThis.__resolved = import.meta.resolve('a');",
        "http://example.com/scope2/r.mjs",
    )
    .0.unwrap();
    assert_eq!(eval_str(&mut rt, "globalThis.__a"), "scope2-a");
    assert_eq!(eval_str(&mut rt, "globalThis.__b"), "top-b");
    assert_eq!(eval_str(&mut rt, "globalThis.__c"), "top-c");
    assert_eq!(
        eval_str(&mut rt, "globalThis.__resolved"),
        "http://example.com/dir/scope2-a.js"
    );
    // Same specifier from outside the scope: top-level.
    rt.eval_module(
        "import { v as a } from 'a'; globalThis.__a1 = a;",
        "http://example.com/scope1/r.mjs",
    )
    .0.unwrap();
    assert_eq!(eval_str(&mut rt, "globalThis.__a1"), "top-a");
    // A `null` entry in the scope blocks, even though
    // top-level maps the specifier.
    let err = rt
        .eval_module(
            "import { v as x } from 'x'; globalThis.__x = x;",
            "http://example.com/scope2/r.mjs",
        )
        .0
        .unwrap_err();
    assert!(
        err.message.contains("blocked by import map: x"),
        "message: {}",
        err.message
    );
}

/// M173 §1.2 (HTML §8.1.5.1 step 5): a worker's import map
/// is EMPTY — the document's map is NOT inherited, even
/// though the worker shares the document's `SharedDocState`.
/// The M136 §5.5 wording was true only in the narrow sense
/// that `set_import_map` is never called on a worker runtime;
/// a probe on the M172 binary showed the shared state
/// leaking the map into the worker's loader (a worker bare
/// `import()` RESOLVED through it). The worker gate lives in
/// `VeyraModuleLoader::import_map`, not in the shared state.
#[test]
fn module_worker_import_map_is_empty() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([
            (
                "http://example.com/lib.js".to_string(),
                "export const v = 'lib-ok';".to_string(),
            ),
            (
                "http://example.com/lib2.js".to_string(),
                "export const v = 'lib2-ok';".to_string(),
            ),
        ]),
        seen,
    );
    let map = crate::import_map::ImportMap::parse(
        r#"{"imports": {"my-lib": "./lib.js"}}"#,
        "http://example.com/page.html",
    )
    .unwrap();
    rt.set_import_map(Some(map));
    // Sanity: the bare specifier resolves in the MAIN runtime.
    rt.eval_module(
        "import { v } from 'my-lib'; globalThis.__lib = v;",
        "http://example.com/page.html",
    )
    .0
    .unwrap();
    assert_eq!(eval_str(&mut rt, "globalThis.__lib"), "lib-ok");
    // The worker runtime shares the document's state — but
    // its loader sees an empty map.
    let shared = rt.shared_doc();
    let mut worker = BoaRuntime::new_worker(&shared).unwrap();
    worker.set_worker_id(1);
    let err = worker
        .eval_module(
            "import { v } from 'my-lib'; globalThis.__bare = v;",
            "http://example.com/w.js",
        )
        .0
        .unwrap_err();
    assert!(
        err.message
            .contains("bare specifier not supported (no import maps): my-lib"),
        "message: {}",
        err.message
    );
    // …while a URL-like import in the same worker still works.
    worker
        .eval_module(
            "import { v } from './lib2.js'; globalThis.__rel = v;",
            "http://example.com/w.js",
        )
        .0
        .unwrap();
    assert_eq!(eval_str(&mut worker, "globalThis.__rel"), "lib2-ok");
}

/// M139 (M135 §5.4 CORRECTED): `import.meta.resolve()` with
/// zero arguments does NOT throw an arity error — the live
/// HTML Standard builds `resolve` as a plain builtin
/// (`CreateBuiltinFunction`, no WebIDL interface), whose
/// first step is `ToString(specifier)`. The missing argument
/// converts like `undefined` and resolution of
/// `"undefined"` fails with the resolver's TypeError. This
/// pins that behavior: the message names the `"undefined"`
/// specifier and contains no arity wording.
#[test]
fn module_resolve_zero_args_converts_like_undefined() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    rt.eval_module(
        "globalThis.__r = (() => { try { import.meta.resolve(); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })();",
        "http://example.com/page.html",
    )
    .0.unwrap();
    let got = eval_str(&mut rt, "globalThis.__r");
    assert!(
        got.starts_with("TypeError:"),
        "0-arg resolve must throw TypeError, got: {got}"
    );
    assert!(got.contains("undefined"), "message: {got}");
    assert!(
        !got.contains("1 argument required"),
        "no WebIDL arity error exists for this builtin: {got}"
    );
}

/// M139: explicit `undefined` behaves identically to zero
/// arguments (same conversion, same message), and a 1-arg
/// relative specifier still resolves (no regression from
/// the 0-arg pin).
#[test]
fn module_resolve_explicit_undefined_matches_zero_args() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    rt.eval_module(
        "globalThis.__r = (() => { try { import.meta.resolve(undefined); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })(); \
         globalThis.__s = (() => { try { return import.meta.resolve('./x.js'); } catch (e) { return e.name + ':' + e.message; } })();",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(
        eval_str(&mut rt, "globalThis.__r"),
        "TypeError:bare specifier not supported (no import maps): undefined"
    );
    assert_eq!(
        eval_str(&mut rt, "globalThis.__s"),
        "http://example.com/x.js"
    );
}

#[test]
fn module_import_map_unmapped_keeps_old_message_without_map() {
    // No map registered: the bare-specifier failure keeps the
    // M135 message verbatim (M135 gates pin it).
    let mut rt = BoaRuntime::new_empty().unwrap();
    rt.eval_module(
        "globalThis.__r = (() => { try { import.meta.resolve('lodash'); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })();",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(
        eval_str(&mut rt, "globalThis.__r"),
        "TypeError:bare specifier not supported (no import maps): lodash"
    );
}

#[test]
fn module_bare_specifier_fails() {
    let seen = seen_urls();
    let mut rt = module_runtime(HashMap::new(), seen);
    let err = rt
        .eval_module("import 'lodash';", "http://example.com/page.html")
        .0.unwrap_err();
    assert!(err.message.contains("bare specifier"), "message: {}", err.message);
}

// M137: the cross-origin half of this test moved out — a
// cross-origin import now LOADS (see
// `module_cross_origin_import_loads`); only the bad-scheme
// half stays here.
#[test]
fn module_bad_scheme_fails() {
    let seen = seen_urls();
    let mut rt = module_runtime(HashMap::new(), seen);
    let err = rt
        .eval_module("import 'veyra:internal';", "http://example.com/page.html")
        .0.unwrap_err();
    assert!(
        err.message.contains("unsupported module scheme"),
        "message: {}",
        err.message
    );
}

#[test]
fn module_cross_origin_import_loads() {
    // M137: the loader no longer gates on origin — the
    // resolved cross-origin URL goes to the fetch hook.
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(
            "https://other.com/x.js".to_string(),
            "export const v = 'x-ok';".to_string(),
        )]),
        seen.clone(),
    );
    rt.eval_module(
        "import { v } from 'https://other.com/x.js'; window.__x = v;",
        "http://example.com/page.html",
    )
    .0
    .unwrap();
    assert_eq!(eval_str(&mut rt, "window.__x"), "x-ok");
    assert_eq!(
        seen.borrow().as_slice(),
        ["https://other.com/x.js".to_string()]
    );
}

#[test]
fn module_cross_origin_transitive_import_loads() {
    // other.com/mid.js imports './leaf.js' — relative to the
    // cross-origin module itself, so the leaf is other.com too.
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([
            (
                "https://other.com/mid.js".to_string(),
                "import { v } from './leaf.js'; export const w = 'mid-' + v;"
                    .to_string(),
            ),
            (
                "https://other.com/leaf.js".to_string(),
                "export const v = 'leaf-ok';".to_string(),
            ),
        ]),
        seen,
    );
    rt.eval_module(
        "import { w } from 'https://other.com/mid.js'; window.__w = w;",
        "http://example.com/page.html",
    )
    .0
    .unwrap();
    assert_eq!(eval_str(&mut rt, "window.__w"), "mid-leaf-ok");
}

#[test]
fn module_cross_origin_missing_fails_through_fetch_error() {
    // M137: a cross-origin import that cannot be fetched fails
    // through the EXISTING fetch-error path — the message is
    // the hook's error, never the deleted "not supported" one.
    let seen = seen_urls();
    let mut rt = module_runtime(HashMap::new(), seen);
    let err = rt
        .eval_module(
            "import 'https://other.com/gone.js';",
            "http://example.com/page.html",
        )
        .0
        .unwrap_err();
    assert!(
        !err.message.contains("not supported"),
        "message: {}",
        err.message
    );
    assert!(
        err.message.contains("could not find module"),
        "message: {}",
        err.message
    );
}

#[test]
fn module_cross_origin_import_map_entry_loads() {
    // M136 + M137 composition: a map entry pointing at a
    // cross-origin URL loads through the bare import and
    // through import.meta.resolve.
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(
            "https://other.com/x.js".to_string(),
            "export const v = 'x-ok';".to_string(),
        )]),
        seen,
    );
    let map = crate::import_map::ImportMap::parse(
        r#"{"imports": {"x-lib": "https://other.com/x.js"}}"#,
        "http://example.com/page.html",
    )
    .unwrap();
    rt.set_import_map(Some(map));
    rt.eval_module(
        "import { v } from 'x-lib'; window.__x = v; window.__r = import.meta.resolve('x-lib');",
        "http://example.com/page.html",
    )
    .0
    .unwrap();
    assert_eq!(eval_str(&mut rt, "window.__x"), "x-ok");
    assert_eq!(eval_str(&mut rt, "window.__r"), "https://other.com/x.js");
}

#[test]
fn module_cross_origin_import_meta_url() {
    // A cross-origin module's import.meta.url is its own
    // cross-origin URL (mirrors gate check 5).
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(
            "https://other.com/u.js".to_string(),
            "export const u = import.meta.url;".to_string(),
        )]),
        seen,
    );
    rt.eval_module(
        "import { u } from 'https://other.com/u.js'; window.__u = u;",
        "http://example.com/page.html",
    )
    .0
    .unwrap();
    assert_eq!(
        eval_str(&mut rt, "window.__u"),
        "https://other.com/u.js"
    );
}

#[test]
fn module_missing_export_and_syntax_error_fail() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([
            (
                "http://example.com/b.js".to_string(),
                "export const x = 41;".to_string(),
            ),
            (
                "http://example.com/bad.js".to_string(),
                "export const broken = ;".to_string(),
            ),
        ]),
        seen,
    );
    let err = rt
        .eval_module(
            "import { nope } from './b.js'; window.__link = 1;",
            "http://example.com/page.html",
        )
        .0.unwrap_err();
    assert!(!err.message.is_empty(), "link error is recorded");
    assert_eq!(eval(&mut rt, "typeof window.__link"), JsValue::String("undefined".to_string()));
    let err = rt
        .eval_module(
            "import { broken } from './bad.js'; window.__bad = 1;",
            "http://example.com/page.html",
        )
        .0.unwrap_err();
    assert!(!err.message.is_empty(), "syntax error is recorded");
    assert_eq!(eval(&mut rt, "typeof window.__bad"), JsValue::String("undefined".to_string()));
}

#[test]
fn module_missing_specifier_fails() {
    let seen = seen_urls();
    let mut rt = module_runtime(HashMap::new(), seen);
    let err = rt
        .eval_module(
            "import { q } from './nope.js';",
            "http://example.com/page.html",
        )
        .0.unwrap_err();
    assert!(err.message.contains("could not find module"), "message: {}", err.message);
}

#[test]
fn module_no_hook_import_fails_but_entry_parses() {
    let mut doc = parse_document("<html><body></body></html>").document;
    doc.url = Some("http://example.com/page.html".to_string());
    let mut rt = BoaRuntime::new(&doc).unwrap();
    // No hook installed: the entry itself runs, its import fails.
    rt.eval_module("window.__entry = 1;", "http://example.com/page.html")
        .0.unwrap();
    assert_eq!(eval_num(&mut rt, "window.__entry"), 1.0);
    let err = rt
        .eval_module(
            "import { x } from './b.js';",
            "http://example.com/page.html",
        )
        .0.unwrap_err();
    assert!(err.message.contains("no fetch hook"), "message: {}", err.message);
}

#[test]
fn module_classic_global_readable_module_let_scoped() {
    let seen = seen_urls();
    let mut rt = module_runtime(HashMap::new(), seen);
    eval(&mut rt, "var classicVar = 10; window.classicWin = 20;");
    rt.eval_module(
        "window.__fromMod = classicVar + window.classicWin; let modLet = 99; window.__modLet = modLet;",
        "http://example.com/page.html",
    )
    .0.unwrap();
    assert_eq!(eval_num(&mut rt, "window.__fromMod"), 30.0);
    assert_eq!(eval_num(&mut rt, "window.__modLet"), 99.0);
    // A classic script cannot read the module's top-level `let`.
    assert_eq!(
        eval_str(&mut rt, "typeof modLet"),
        "undefined"
    );
    let err = rt.eval("modLet;", "test").unwrap_err();
    assert!(
        err.message.contains("ReferenceError") || err.message.contains("not defined"),
        "message: {}",
        err.message
    );
}

#[test]
fn module_exports_listing() {
    let seen = seen_urls();
    let mut rt = module_runtime(HashMap::new(), seen);
    let exports = rt
        .eval_module_exports(
            "export const a = 1; export default function f() { return 2; } export const b = 'x';",
            "http://example.com/page.html",
        )
        .unwrap();
    // The namespace also carries Symbol.toStringTag ("Module");
    // export names are the string keys (order is Boa's).
    let mut by_name: HashMap<String, JsValue> = HashMap::new();
    for (name, value) in &exports {
        if !name.starts_with("Symbol(") {
            by_name.insert(name.clone(), value.clone());
        }
    }
    assert_eq!(by_name.len(), 3);
    assert_eq!(by_name["a"], JsValue::Number(1.0));
    assert_eq!(by_name["b"], JsValue::String("x".to_string()));
    assert!(matches!(by_name["default"], JsValue::Object(_)));
    // Side-effect-only module: empty namespace, still runs.
    let exports = rt
        .eval_module_exports("window.__se = 1;", "http://example.com/page.html")
        .unwrap();
    assert!(exports.is_empty());
    assert_eq!(eval_num(&mut rt, "window.__se"), 1.0);
}

#[test]
fn module_eval_module_cached_reuses_parsed_module() {
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(
            "http://example.com/m.js".to_string(),
            "window.__m = (window.__m || 0) + 1; export const v = 1;".to_string(),
        )]),
        seen,
    );
    let first = rt
        .eval_module_cached("window.__m = (window.__m || 0) + 1;", "http://example.com/m.js")
        .0.unwrap();
    assert_eq!(first, 1);
    assert_eq!(eval_num(&mut rt, "window.__m"), 1.0);
    // Second evaluation of the same URL: no re-run, 0 newly loaded.
    let second = rt
        .eval_module_cached("window.__m = (window.__m || 0) + 1;", "http://example.com/m.js")
        .0.unwrap();
    assert_eq!(second, 0);
    assert_eq!(eval_num(&mut rt, "window.__m"), 1.0);
}

/// M118 §2.1: module namespace identity across realms. The
/// same module URL evaluated in the main runtime and in a
/// sandbox runtime (same shared document state) must give
/// DISTINCT namespace objects, run its body once PER realm,
/// and keep exported mutable state isolated per realm. (The
/// spec rule: each realm has its own module map — a module
/// instance is per-realm, never shared.)
#[test]
fn module_identity_distinct_across_realms() {
    const MOD_URL: &str = "http://example.com/m.js";
    const MOD_SRC: &str = "window.__runs = (window.__runs || 0) + 1; export let x = 1; export function setX(v) { x = v; } export function getX() { return x; }";
    let seen = seen_urls();
    let mut main = module_runtime(
        HashMap::from([(MOD_URL.to_string(), MOD_SRC.to_string())]),
        seen.clone(),
    );
    // Main realm: body runs once.
    assert_eq!(main.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 1);
    assert_eq!(eval_num(&mut main, "window.__runs"), 1.0);
    // Sandbox realm (same shared doc state, own loader):
    // body runs once HERE too — not zero (shared instance)
    // and not two (double evaluation).
    let mut sbx = BoaRuntime::new_sandbox(&main.shared_doc()).expect("sandbox builds");
    assert_eq!(sbx.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 1);
    assert_eq!(eval_num(&mut sbx, "window.__runs"), 1.0);
    assert_eq!(eval_num(&mut main, "window.__runs"), 1.0);
    // Distinct namespaces: `GetModuleNamespace` is cached
    // per module instance (Boa 0.22 `Module::namespace`), so
    // two calls on the SAME module give the SAME object —
    // and the two realms' objects must differ.
    let ns_main = main
        .module_loader
        .cached(MOD_URL)
        .expect("main cached the module")
        .namespace(&mut main.context);
    let ns_main_again = main
        .module_loader
        .cached(MOD_URL)
        .expect("main cached the module")
        .namespace(&mut main.context);
    assert_eq!(ns_main, ns_main_again, "namespace() is stable per module");
    let ns_sbx = sbx
        .module_loader
        .cached(MOD_URL)
        .expect("sandbox cached the module")
        .namespace(&mut sbx.context);
    assert_ne!(ns_main, ns_sbx, "namespaces differ across realms");
    // Mutable state is isolated: mutate via dynamic import
    // in main, read back in the sandbox.
    let after_set = main
        .eval_awaited(
            "import('http://example.com/m.js').then(ns => { ns.setX(42); return ns.getX(); })",
            "test",
            None,
        )
        .expect("dynamic import in main settles");
    assert_eq!(after_set, JsValue::Number(42.0));
    let sbx_x = sbx
        .eval_awaited(
            "import('http://example.com/m.js').then(ns => ns.getX())",
            "test",
            None,
        )
        .expect("dynamic import in sandbox settles");
    assert_eq!(sbx_x, JsValue::Number(1.0), "sandbox still sees x = 1");
    // Neither mutation nor the dynamic imports re-ran the body.
    assert_eq!(eval_num(&mut main, "window.__runs"), 1.0);
    assert_eq!(eval_num(&mut sbx, "window.__runs"), 1.0);
    // The entry modules were parsed from the given source;
    // no fetch hook call was needed (both loaders had the
    // entry cached by the time `import()` ran).
    assert!(seen.borrow().is_empty(), "no module fetch: {:?}", seen.borrow());
}

/// M118 §2.1(4) control: within ONE realm, the same URL
/// gives the SAME namespace object and does NOT re-run the
/// body — `import()` twice returns `===` identical
/// namespaces.
#[test]
fn module_identity_same_realm_reuses_namespace() {
    const MOD_URL: &str = "http://example.com/m.js";
    const MOD_SRC: &str = "window.__runs = (window.__runs || 0) + 1; export const v = 7;";
    let seen = seen_urls();
    let mut rt = module_runtime(
        HashMap::from([(MOD_URL.to_string(), MOD_SRC.to_string())]),
        seen,
    );
    assert_eq!(rt.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 1);
    assert_eq!(rt.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 0);
    assert_eq!(eval_num(&mut rt, "window.__runs"), 1.0);
    let ns_a = rt
        .module_loader
        .cached(MOD_URL)
        .expect("module cached")
        .namespace(&mut rt.context);
    let ns_b = rt
        .module_loader
        .cached(MOD_URL)
        .expect("module cached")
        .namespace(&mut rt.context);
    assert_eq!(ns_a, ns_b, "same realm, same module: one namespace object");
    let same = rt
        .eval_awaited(
            "(async () => { const a = await import('http://example.com/m.js'); const b = await import('http://example.com/m.js'); return a === b; })()",
            "test",
            None,
        )
        .expect("dynamic imports settle");
    assert_eq!(same, JsValue::Bool(true));
    assert_eq!(eval_num(&mut rt, "window.__runs"), 1.0, "body ran once");
}

/// M119 §3: engine-driven `load` delivery into a sandbox
/// realm. `dispatch_load_in_sandbox` fires the sandbox
/// runtime's OWN window `load` entries — `window.onload`
/// and `addEventListener("load")` — against the sandbox
/// global, and does NOT fire the main runtime's
/// `window.onload` (the realms are independent; the main
/// `load` is a separate dispatch). It also does NOT run the
/// body's `onload` attribute: the attribute belongs to the
/// document realm and lives in main's window slot, never in
/// a sandbox's — the sandbox walk has nothing to sync. The
/// document here carries the attribute, so that last
/// assertion is a real one (a leak would set the counter).
#[test]
fn sandbox_load_delivery_fires_sandbox_window_handlers_only() {
    let mut doc =
        parse_document("<html><body onload=\"window.__bodyOnload = (window.__bodyOnload || 0) + 1\"></body></html>")
            .document;
    doc.url = Some("http://example.com/page.html".to_string());
    let mut main = BoaRuntime::new(&doc).unwrap();
    let mut sbx = BoaRuntime::new_sandbox(&main.shared_doc()).expect("sandbox builds");
    eval(
        &mut main,
        "window.onload = () => { window.__mainLoad = (window.__mainLoad || 0) + 1; };",
    );
    eval(
        &mut sbx,
        "window.__sbxLoad = 0; window.__sbxListener = 0; \
         window.onload = () => { window.__sbxLoad = window.__sbxLoad + 1; }; \
         window.addEventListener('load', () => { window.__sbxListener = window.__sbxListener + 1; });",
    );
    assert!(sbx.dispatch_load_in_sandbox());
    assert_eq!(eval_num(&mut sbx, "window.__sbxLoad"), 1.0);
    assert_eq!(eval_num(&mut sbx, "window.__sbxListener"), 1.0);
    assert_eq!(
        eval_num(&mut main, "window.__mainLoad || 0"),
        0.0,
        "sandbox delivery must not fire main's onload"
    );
    assert_eq!(
        eval_num(&mut sbx, "window.__bodyOnload || 0"),
        0.0,
        "the body's onload attribute must not run in the sandbox"
    );
}

/// M31: `enumerable_keys` (the `Object.keys` step behind
/// `object_properties`) must NOT invoke getters. This is
/// tested at the Rust level, calling the helper directly:
/// at the CDP level the value-read step of `getProperties`
/// (pre-existing M27 behaviour) invokes getters too, so a
/// CDP-level `called == false` assertion could never
/// separate the two steps. The helper itself only calls
/// `Object.keys`, which never runs getter code.
#[test]
fn enumerable_keys_does_not_invoke_getters() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let value = eval(
        &mut rt,
        r#"(() => {
            const o = {};
            let called = false;
            Object.defineProperty(o, "g", {
                get() { called = true; return 1; },
                enumerable: true,
            });
            o.plain = 2;
            Object.defineProperty(o, "hidden", {
                value: 3, enumerable: false,
            });
            globalThis.__m31_called = () => called;
            return o;
        })()"#,
    );
    let JsValue::Object(id) = value else {
        panic!("expected an object handle, got {value:?}");
    };
    let obj_value = rt.resolve_object(id).expect("handle resolves");
    let obj = obj_value.as_object().expect("handle is an object");
    let keys = rt.enumerable_keys(&obj).expect("Object.keys succeeds");
    assert!(keys.contains("g"), "enumerable getter key listed: {keys:?}");
    assert!(keys.contains("plain"), "plain key listed: {keys:?}");
    assert!(
        !keys.contains("hidden"),
        "non-enumerable key NOT listed: {keys:?}"
    );
    assert!(
        !eval_bool(&mut rt, "globalThis.__m31_called()"),
        "getter was not invoked by enumerable_keys"
    );
}

/// M31: `enumerable_keys` on a real array lists the indices
/// but not `length` — the exact distinction Playwright's
/// `page.$$` needs.
#[test]
fn enumerable_keys_array_lists_indices_not_length() {
    let mut rt = BoaRuntime::new_empty().unwrap();
    let value = eval(&mut rt, "[10, 20, 30]");
    let JsValue::Object(id) = value else {
        panic!("expected an array handle, got {value:?}");
    };
    let obj_value = rt.resolve_object(id).expect("handle resolves");
    let obj = obj_value.as_object().expect("handle is an object");
    let keys = rt.enumerable_keys(&obj).expect("Object.keys succeeds");
    assert!(keys.contains("0"), "index 0 listed: {keys:?}");
    assert!(keys.contains("1"), "index 1 listed: {keys:?}");
    assert!(keys.contains("2"), "index 2 listed: {keys:?}");
    assert!(!keys.contains("length"), "length NOT listed: {keys:?}");
}

// M47 Phase 2: `release_document` must drop the style hook
// (and with it the captured snapshot), the listeners, and the
// document root — a plain drop does not (Boa's thread-local
// heap keeps the native closures alive).
#[test]
fn release_document_drops_hooks_and_root() {
    let doc = parse_document("<html><body><p>hi</p></body></html>").document;
    let orig_root_ptr = Rc::as_ptr(&doc.root) as usize;
    let mut rt = BoaRuntime::new(&doc).expect("runtime creation");
    let sentinel = Rc::new(42u32);
    let probe = sentinel.clone();
    let hook: StyleHook = Rc::new(move |_node: &NodeRef| {
        let _ = &sentinel;
        None
    });
    rt.set_style_hook(hook);
    let _ = eval(&mut rt, "document.body.addEventListener('click', () => {}); 1");
    assert!(rt.state.borrow().shared.borrow().style_hook.is_some());
    assert!(!rt.state.borrow().listeners.is_empty());
    assert_eq!(Rc::strong_count(&probe), 2);
    rt.release_document();
    assert!(rt.state.borrow().shared.borrow().style_hook.is_none());
    assert!(rt.state.borrow().listeners.is_empty());
    assert!(rt.state.borrow().shared.borrow().layout_hook.is_none());
    assert!(rt.state.borrow().shared.borrow().fetch_hook.is_none());
    assert_eq!(Rc::strong_count(&probe), 1, "hook dropped");
    assert_ne!(
        Rc::as_ptr(&rt.state.borrow().shared.borrow().document_root) as usize,
        orig_root_ptr,
        "document root reset to a fresh empty document"
    );
}

// M66 Gate 0 (runtime level): the click default action,
// the `submit`-event chain, and the Enter rule.
const FORM_RT_HTML: &str = r##"<html><body>
  <form id="f" action="/form-echo" method="post">
    <input type="text" id="q" name="q" value="hi">
    <input type="checkbox" id="agree" name="agree" value="yes">
    <input type="radio" id="r1" name="color" value="red">
    <input type="radio" id="r2" name="color" value="blue">
    <input type="submit" id="go" name="send" value="Go">
  </form>
  <form id="g" action="/form-echo" method="get">
    <input type="text" id="only" name="only" value="x">
  </form>
  <form id="h" action="/form-echo" method="get">
    <input type="text" id="two1" name="a" value="1">
    <input type="text" id="two2" name="b" value="2">
  </form>
  <a id="nav" href="/page2.html">Go</a>
  <a id="frag" href="#top">Frag</a>
  <a id="blank" href="/page2.html" target="_blank">Blank</a>
  <a id="wrap" href="/page3.html"><span id="wrap-span">Wrapped</span></a>
  <a id="mail" href="mailto:a@b.c">Mail</a>
</body></html>"##;

fn form_runtime() -> BoaRuntime {
    let mut doc = parse_document(FORM_RT_HTML).document;
    doc.url = Some("http://127.0.0.1/page-form.html".to_string());
    BoaRuntime::new(&doc).expect("runtime creation")
}

#[test]
fn click_toggles_checkbox_and_fires_input_change() {
    let mut rt = form_runtime();
    let agree = get_element_by_id(&rt.state.borrow().shared.borrow().document_root.clone(), "agree").unwrap();
    eval(
        &mut rt,
        r#"
        window.__log = [];
        const a = document.getElementById('agree');
        a.addEventListener('input', () => window.__log.push('input'));
        a.addEventListener('change', () => window.__log.push('change'));
        "#,
    );
    assert!(rt.dispatch_click(&agree));
    assert_eq!(eval_bool(&mut rt, "document.getElementById('agree').checked"), true);
    assert_eq!(eval_str(&mut rt, "window.__log.join(',')"), "input,change");
    assert!(rt.dispatch_click(&agree));
    assert_eq!(eval_bool(&mut rt, "document.getElementById('agree').checked"), false);
}

#[test]
fn click_radio_sets_group() {
    let mut rt = form_runtime();
    let root = rt.state.borrow().shared.borrow().document_root.clone();
    let r1 = get_element_by_id(&root, "r1").unwrap();
    let r2 = get_element_by_id(&root, "r2").unwrap();
    assert!(rt.dispatch_click(&r2));
    assert_eq!(eval_bool(&mut rt, "document.getElementById('r2').checked"), true);
    assert_eq!(eval_bool(&mut rt, "document.getElementById('r1').checked"), false);
    assert!(rt.dispatch_click(&r1));
    assert_eq!(eval_bool(&mut rt, "document.getElementById('r1').checked"), true);
    assert_eq!(eval_bool(&mut rt, "document.getElementById('r2').checked"), false);
}

#[test]
fn click_submit_queues_post_and_prevented_submit_queues_nothing() {
    let mut rt = form_runtime();
    let root = rt.state.borrow().shared.borrow().document_root.clone();
    let go = get_element_by_id(&root, "go").unwrap();
    assert!(rt.dispatch_click(&go));
    let actions = rt.take_submit_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].method, "POST");
    assert_eq!(actions[0].url, "http://127.0.0.1/form-echo");
    assert_eq!(
        String::from_utf8(actions[0].body.clone().unwrap()).unwrap(),
        "q=hi&send=Go"
    );
    // A prevented `submit` queues nothing (the checkbox /
    // radio state is untouched by the submit path).
    eval(
        &mut rt,
        "document.getElementById('f').addEventListener('submit', (e) => e.preventDefault());",
    );
    assert!(rt.dispatch_click(&go));
    assert!(rt.take_submit_actions().is_empty());
}

#[test]
fn form_submit_skips_submit_event_and_request_submit_fires_it() {
    let mut rt = form_runtime();
    eval(
        &mut rt,
        r#"
        window.__submits = 0;
        window.__submitter = 'none';
        document.getElementById('f').addEventListener('submit', (e) => {
          window.__submits += 1;
          window.__submitter = e.submitter ? e.submitter.id : 'null';
        });
        "#,
    );
    eval(&mut rt, "document.getElementById('f').submit();");
    assert_eq!(eval_num(&mut rt, "window.__submits"), 0.0);
    assert_eq!(rt.take_submit_actions().len(), 1);
    eval(
        &mut rt,
        "document.getElementById('f').requestSubmit(document.getElementById('go'));",
    );
    assert_eq!(eval_num(&mut rt, "window.__submits"), 1.0);
    assert_eq!(eval_str(&mut rt, "window.__submitter"), "go");
    assert_eq!(rt.take_submit_actions().len(), 1);
    // A non-submit-button submitter is a TypeError.
    let err = rt.eval(
        "document.getElementById('f').requestSubmit(document.getElementById('q'));",
        "test",
    );
    assert!(err.is_err());
}

#[test]
fn enter_rule_button_single_input_two_inputs() {
    let mut rt = form_runtime();
    // Form `f` HAS a submit button: Enter submits with it.
    eval(&mut rt, "document.getElementById('q').focus();");
    rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
    let actions = rt.take_submit_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].method, "POST");
    // Form `g` has exactly ONE single-line text input and
    // no button: Enter submits (GET, no submitter pair).
    eval(&mut rt, "document.getElementById('only').focus();");
    rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
    let actions = rt.take_submit_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].method, "GET");
    assert_eq!(actions[0].url, "http://127.0.0.1/form-echo?only=x");
    // Form `h` has TWO text inputs and no button: Enter
    // submits nothing.
    eval(&mut rt, "document.getElementById('two1').focus();");
    rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
    assert!(rt.take_submit_actions().is_empty());
}

#[test]
fn shift_applies_to_lowercase_letter() {
    // M67: Shift + 'a' reports key "A" and inserts "A"
    // (Chrome behaviour) — the runtime used to pass `key`
    // / `text` through unchanged, so the BiDi Gate 1 step
    // 10 pin (and the same CDP path) saw key "a".
    let mut rt = form_runtime();
    eval(
        &mut rt,
        "window.__keys = []; document.getElementById('q').addEventListener('keydown', (e) => window.__keys.push(e.key + '/' + e.code + '/' + e.shiftKey));",
    );
    eval(&mut rt, "document.getElementById('q').value = '';");
    eval(&mut rt, "document.getElementById('q').focus();");
    // No shift: 'a' stays 'a'.
    rt.dispatch_key_event(KeyEventKind::KeyDown, "a", "KeyA", "a", 65, 0, 0);
    assert_eq!(
        eval_str(&mut rt, "window.__keys.join(',')"),
        "a/KeyA/false"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('q').value"),
        "a"
    );
    // Shift held (modifiers 8, as the BiDi server computes
    // them once Shift is in the held set): 'a' becomes 'A'.
    rt.dispatch_key_event(KeyEventKind::KeyDown, "Shift", "ShiftLeft", "", 16, 1, 8);
    rt.dispatch_key_event(KeyEventKind::KeyDown, "a", "KeyA", "a", 65, 0, 8);
    assert_eq!(
        eval_str(&mut rt, "window.__keys.join(',')"),
        "a/KeyA/false,Shift/ShiftLeft/true,A/KeyA/true"
    );
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('q').value"),
        "aA"
    );
    rt.dispatch_key_event(KeyEventKind::KeyUp, "a", "KeyA", "", 65, 0, 8);
    rt.dispatch_key_event(KeyEventKind::KeyUp, "Shift", "ShiftLeft", "", 16, 1, 8);
    // Shift released: 'b' stays lowercase again.
    rt.dispatch_key_event(KeyEventKind::KeyDown, "b", "KeyB", "b", 66, 0, 0);
    assert_eq!(
        eval_str(&mut rt, "document.getElementById('q').value"),
        "aAb"
    );
}

#[test]
fn click_on_anchor_queues_get_navigation() {
    // M67: the click default action on `<a href>` queues
    // a plain GET navigation for the engine drain.
    let mut rt = form_runtime();
    let nav = get_element_by_id(&rt.state.borrow().shared.borrow().document_root.clone(), "nav").unwrap();
    assert!(rt.dispatch_click(&nav));
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page2.html");
    assert!(rt.take_navigate_actions().is_empty());
}

#[test]
fn anchor_click_edge_cases_queue_nothing() {
    let mut rt = form_runtime();
    let root = rt.state.borrow().shared.borrow().document_root.clone();
    // M214: target=_blank queues a popup navigation.
    let blank = get_element_by_id(&root, "blank").unwrap();
    assert!(rt.dispatch_click(&blank));
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].target.as_deref(), Some("_blank"));
    // mailto:: never fetched, never faked.
    let mail = get_element_by_id(&root, "mail").unwrap();
    assert!(rt.dispatch_click(&mail));
    assert!(rt.take_navigate_actions().is_empty());
}

#[test]
fn anchor_click_fragment_only_queues_for_drain() {
    // M100: a fragment-only click DOES queue a
    // `NavigateAction` now — the old handler-side
    // same-document gate is gone (it compared a
    // fragment-free resolved URL against a
    // fragment-carrying `document_url`, which broke once
    // fragments arrived). The decision moved to the
    // engine drain (`apply_fragment_only`): same display
    // form → update `document_url` + the history entry
    // in place, no refetch, no new entry. The handler
    // cannot do that itself — the tab URL and the history
    // entry live in the engine, not the runtime — so the
    // action must reach the drain. The in-place outcome
    // is proven at the engine level by
    // `location_anchor_clicks` (engine-api).
    let mut rt = form_runtime();
    let root = rt.state.borrow().shared.borrow().document_root.clone();
    let frag = get_element_by_id(&root, "frag").unwrap();
    assert!(rt.dispatch_click(&frag));
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html#top");
}

#[test]
fn location_hash_setter_queues_fragment_navigation() {
    // M174: `location.hash = "section2"` queues a push
    // `NavigateAction` to the fragment URL for the drain.
    let mut rt = form_runtime();
    eval(&mut rt, "location.hash = 'section2';");
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html#section2");
    assert!(!actions[0].replace);
    assert!(rt.take_navigate_actions().is_empty());
}

#[test]
fn location_hash_same_fragment_queues_nothing() {
    // M174: spec step 8 bailout — setting the hash to the
    // current fragment queues nothing (no push, no
    // hashchange).
    let mut rt = form_runtime();
    rt.set_document_url("http://127.0.0.1/page-form.html#section1".to_string());
    eval(&mut rt, "location.hash = location.hash;");
    assert!(rt.take_navigate_actions().is_empty());
    eval(&mut rt, "location.hash = '#section1';");
    assert!(rt.take_navigate_actions().is_empty());
}

#[test]
fn location_hash_empty_removes_fragment() {
    // M174: empty string is NOT special-cased — it removes
    // the fragment and navigates (fires hashchange at the
    // drain).
    let mut rt = form_runtime();
    rt.set_document_url("http://127.0.0.1/page-form.html#section1".to_string());
    eval(&mut rt, "location.hash = '';");
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html");
    assert!(!actions[0].replace);
}

#[test]
fn location_hash_encodes_spaces() {
    // M174: the setter parses its input in fragment state
    // — `"a b"` becomes `"a%20b"`, not a relative path.
    // (The runtime's `document_url` only moves at the
    // engine drain, so the getter is checked after
    // applying the queued URL, as the drain would.)
    let mut rt = form_runtime();
    eval(&mut rt, "location.hash = 'a b';");
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html#a%20b");
    rt.set_document_url(actions[0].url.clone());
    assert_eq!(eval_str(&mut rt, "location.hash"), "#a%20b");
}

#[test]
fn location_assign_replace_reload_queue() {
    // M174: `assign` queues a push navigation, `replace`
    // queues a replace navigation, `reload` queues a reload
    // action — all for the engine drain, never inline.
    let mut rt = form_runtime();
    eval(&mut rt, "location.assign('/page2');");
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page2");
    assert!(!actions[0].replace);
    eval(&mut rt, "location.replace('/page3');");
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page3");
    assert!(actions[0].replace);
    eval(&mut rt, "location.reload();");
    assert_eq!(rt.take_reload_actions().len(), 1);
    assert!(rt.take_reload_actions().is_empty());
    eval(&mut rt, "location.reload(true);");
    assert_eq!(rt.take_reload_actions().len(), 1);
}

/// M203 A200-H7: 10k reloads coalesce to one pending
/// reload; 10k navigations cap at the pending limit
/// with the last destination kept; consecutive history
/// traversals coalesce by summing.
#[test]
fn m203_navigation_queues_coalesce_and_cap() {
    let mut rt = form_runtime();
    eval(&mut rt, "for (let i = 0; i < 10000; i++) location.reload();");
    assert_eq!(rt.take_reload_actions().len(), 1);

    eval(
        &mut rt,
        "for (let i = 0; i < 10000; i++) location.assign('/p' + i);",
    );
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), MAX_PENDING_NAVIGATIONS);
    assert_eq!(actions.last().unwrap().url, "http://127.0.0.1/p9999");

    // Consecutive duplicates coalesce entirely.
    eval(
        &mut rt,
        "for (let i = 0; i < 100; i++) location.assign('/same');",
    );
    assert_eq!(rt.take_navigate_actions().len(), 1);

    // Traversals never coalesce (each fires its own
    // popstate); the queue cap bounds them and excess
    // calls throw SecurityError inside the loop.
    eval(
        &mut rt,
        "let n = 0; try { for (let i = 0; i < 10000; i++) { history.back(); n++; } } catch (e) {} window.__n = n;",
    );
    let actions = rt.take_history_actions();
    assert_eq!(actions.len(), MAX_PENDING_HISTORY_ACTIONS);
    assert!(actions.iter().all(|a| matches!(a, HistoryAction::Traverse { delta: -1 })));

    eval(&mut rt, "history.back(); history.forward();");
    assert_eq!(rt.take_history_actions().len(), 2);
}

/// M203 A200-H6: clipboard store origin/grant rules.
#[test]
fn m203_clipboard_store_origin_rules() {
    let mut store = ClipboardStore::new();
    assert!(store.can_read(Some("https://b.example"))); // empty
    store.text = "secret".to_string();
    store.writer_origin = Some("https://a.example".to_string());
    assert!(store.can_read(Some("https://a.example")));
    assert!(!store.can_read(Some("https://b.example")));
    assert!(!store.can_read(None));
    store.grant("clipboard-read", Some("https://b.example"));
    assert!(store.can_read(Some("https://b.example")));
    assert!(!store.can_read(Some("https://c.example")));
    store.reset_permissions();
    assert!(!store.can_read(Some("https://b.example")));
    store.grant("clipboard-read", None);
    assert!(store.can_read(Some("https://c.example")));
    store.clear();
    assert!(store.text.is_empty());
    assert!(store.writer_origin.is_none());
}

#[test]
fn location_assign_invalid_throws_syntaxerror() {
    // M174: an unparseable value throws `SyntaxError` and
    // queues nothing (the M125 `href` setter rule, shared
    // via `location_navigate`).
    let mut rt = form_runtime();
    let name = eval_str(
        &mut rt,
        "(() => { try { location.assign('http://'); return 'no-throw'; } catch (e) { return e.name; } })()",
    );
    assert_eq!(name, "SyntaxError");
    assert!(rt.take_navigate_actions().is_empty());
    let name = eval_str(
        &mut rt,
        "(() => { try { location.replace('http://'); return 'no-throw'; } catch (e) { return e.name; } })()",
    );
    assert_eq!(name, "SyntaxError");
    assert!(rt.take_navigate_actions().is_empty());
}

#[test]
fn location_assign_javascript_queues_nothing() {
    // M174: `javascript:` never queues (the engine has no
    // `javascript:` execution path) — same rule as the M125
    // `href` setter.
    let mut rt = form_runtime();
    eval(&mut rt, "location.assign('javascript:window.__x = 1');");
    assert!(rt.take_navigate_actions().is_empty());
    eval(&mut rt, "location.replace('javascript:window.__x = 1');");
    assert!(rt.take_navigate_actions().is_empty());
    assert_eq!(eval_str(&mut rt, "typeof window.__x"), "undefined");
}

#[test]
fn click_on_descendant_of_anchor_navigates() {
    // The hit-test returns the span; the activation
    // behaviour walks up to the enclosing anchor.
    let mut rt = form_runtime();
    let span =
        get_element_by_id(&rt.state.borrow().shared.borrow().document_root.clone(), "wrap-span").unwrap();
    assert!(rt.dispatch_click(&span));
    let actions = rt.take_navigate_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].url, "http://127.0.0.1/page3.html");
}

#[test]
fn enter_rule_prevented_keypress_submits_nothing() {
    let mut rt = form_runtime();
    eval(
        &mut rt,
        "document.getElementById('only').addEventListener('keypress', (e) => e.preventDefault());",
    );
    eval(&mut rt, "document.getElementById('only').focus();");
    rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
    assert!(rt.take_submit_actions().is_empty());
}

#[test]
fn reset_button_restores_defaults() {
    let html = r#"<html><body>
      <form id="f" action="/x" method="get">
        <input type="text" id="q" name="q" value="hi">
        <input type="checkbox" id="agree" name="agree" checked>
        <select id="pick" name="pick">
          <option value="a">A</option>
          <option value="b" selected>B</option>
        </select>
        <input type="reset" id="rst" value="Reset">
      </form>
    </body></html>"#;
    let mut doc = parse_document(html).document;
    doc.url = Some("http://127.0.0.1/page-form.html".to_string());
    let mut rt = BoaRuntime::new(&doc).expect("runtime creation");
    eval(
        &mut rt,
        r#"
        document.getElementById('q').value = 'changed';
        document.getElementById('agree').checked = false;
        document.getElementById('pick').value = 'a';
        "#,
    );
    let root = rt.state.borrow().shared.borrow().document_root.clone();
    let rst = get_element_by_id(&root, "rst").unwrap();
    assert!(rt.dispatch_click(&rst));
    assert_eq!(eval_str(&mut rt, "document.getElementById('q').value"), "hi");
    assert_eq!(
        eval_bool(&mut rt, "document.getElementById('agree').checked"),
        true
    );
    assert_eq!(eval_str(&mut rt, "document.getElementById('pick').value"), "b");
}

// M161: `document.write` state machine — pure tests, no
// engine drain involved.
#[test]
fn document_write_state_multi_arg_join() {
    let mut s = DocumentWriteState::default();
    s.write("<h1>");
    s.write("a");
    s.write("</h1>");
    assert!(s.parser_active());
    assert_eq!(s.buffer(), "<h1>a</h1>");
    assert!(s.close("about:blank"));
    assert_eq!(
        s.take_rewrite(),
        Some(("about:blank".to_string(), "<h1>a</h1>".to_string()))
    );
}

#[test]
fn document_write_state_writeln_adds_lf() {
    let mut s = DocumentWriteState::default();
    s.writeln("line1");
    s.writeln("line2");
    assert_eq!(s.buffer(), "line1\nline2\n");
    assert!(s.close("about:blank"));
    assert_eq!(
        s.take_rewrite().map(|(_, html)| html),
        Some("line1\nline2\n".to_string())
    );
}

#[test]
fn document_write_state_implicit_open() {
    // No `open()` first: the first `write()` opens
    // implicitly (§8.4.3 step 9).
    let mut s = DocumentWriteState::default();
    assert!(!s.parser_active());
    s.write("<p>x</p>");
    assert!(s.parser_active());
    assert_eq!(s.buffer(), "<p>x</p>");
}

#[test]
fn document_write_state_close_without_parser_is_noop() {
    let mut s = DocumentWriteState::default();
    assert!(!s.close("about:blank"));
    assert_eq!(s.take_rewrite(), None);
    // ...and the state is untouched, so a later write
    // still implicitly opens.
    s.write("x");
    assert!(s.parser_active());
}

#[test]
fn document_write_state_take_once_guard() {
    let mut s = DocumentWriteState::default();
    s.write("a");
    assert!(s.close("about:blank"));
    assert!(s.take_rewrite().is_some());
    // A second drain in the same evaluate finds nothing.
    assert_eq!(s.take_rewrite(), None);
    // A second close() overwrites the queued rewrite
    // (same end state as Chrome: the second open cleared
    // the first document).
    s.write("b");
    assert!(s.close("about:blank"));
    assert_eq!(
        s.take_rewrite().map(|(_, html)| html),
        Some("b".to_string())
    );
}

// M161: JS-level pins — the bindings exist, `open()` flips
// readiness to "loading", and WITHOUT an engine drain the
// document is untouched (drain semantics: the rewrite only
// lands in `after_js_for_in_realm`).
#[test]
fn document_write_bindings_exist_and_open_sets_loading() {
    let mut rt = runtime_for("<html><head><title>Old</title></head><body><p>old</p></body></html>");
    assert_eq!(
        eval_str(
            &mut rt,
            "typeof document.write + ',' + typeof document.writeln + ',' + typeof document.open + ',' + typeof document.close"
        ),
        "function,function,function,function"
    );
    assert_eq!(eval_str(&mut rt, "document.readyState"), "loading");
    eval(&mut rt, "document.open()");
    assert_eq!(eval_str(&mut rt, "document.readyState"), "loading");
    // No engine drain here: the old DOM is still visible.
    assert_eq!(
        eval_str(&mut rt, "document.body.textContent"),
        "old"
    );
    assert_eq!(eval_str(&mut rt, "document.title"), "Old");
}

#[test]
fn document_write_close_without_engine_leaves_dom() {
    let mut rt = runtime_for("<html><body><p>old</p></body></html>");
    eval(
        &mut rt,
        "document.open(); document.write('<h1>baru</h1>'); document.close();",
    );
    // No drain ran: the rewrite is queued, the old DOM
    // stands (the drain-semantics pin, gate check 10).
    assert_eq!(
        eval_str(&mut rt, "document.body.textContent"),
        "old"
    );
    // And `close()` with no parser is a no-op.
    let mut rt2 = runtime_for("<html><body><p>old</p></body></html>");
    eval(&mut rt2, "document.close()");
    assert_eq!(
        eval_str(&mut rt2, "document.body.textContent"),
        "old"
    );
}

// M161: `console.debug` exists and records a `Debug`
// entry (the Playwright `setContent` tag needs the CDP
// type `"debug"`).
#[test]
fn console_debug_records_debug_level() {
    let mut rt = runtime_for("<html><body></body></html>");
    eval(&mut rt, "console.debug('--playwright--set--content--x--')");
    let logs = rt.console_logs();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].level, ConsoleLevel::Debug);
    assert_eq!(logs[0].message, "--playwright--set--content--x--");
}

