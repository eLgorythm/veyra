//! Script collection + execution order (M7–M10).
//!
//! `collect_scripts` returns inline scripts only, in **run order**
//! (classic non-defer first, then module entries in document
//! order, then classic defer, then classic async — each group in
//! document order; the `order` field keeps the original document
//! position). `collect_scripts_with_sources` additionally joins
//! external scripts whose source the caller already fetched (M8):
//! the caller passes the fetched sources keyed by resolved absolute
//! URL, and the function resolves each `<script src>` against the
//! document URL itself. Module scripts (M10) are entries now, not
//! skipped: inline modules carry the document URL as their `url`
//! (their import base), external modules carry their resolved
//! absolute URL. Other `type=` values are NOT in the returned `Vec`
//! — they are counted by `count_skipped_scripts`, which
//! `Engine::run_scripts` folds into the outcome. An external script
//! whose source is missing from the map (fetch failed) is omitted
//! from the `Vec` and counted in the returned failure count — the
//! failure itself is recorded by the caller's resource errors, and
//! later scripts still run.
//!
//! Execution order: classic non-defer → modules (document order)
//! → classic defer → classic async. Module scripts are deferred
//! by nature (HTML spec), so they run after classic non-defer
//! scripts; with synchronous loading their `async`/`defer`
//! attributes collapse to document order among modules (the same
//! honest collapse M7 documents for classic async). Loading is
//! synchronous in M8, so the same collapse still applies.

use std::collections::HashMap;

use veyra_core::parse_url;
use veyra_dom::{descendants_inclusive, text_content, Document, NodeRef};

use crate::runtime::{BoaRuntime, JsError};

/// Whether a script entry runs as a classic script or as a
/// module (M10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptKind {
    Classic,
    Module,
}

/// One script, in document order.
#[derive(Debug, Clone)]
pub struct ScriptEntry {
    pub source: String,
    pub kind: ScriptKind,
    pub defer: bool,
    pub async_: bool,
    pub order: usize,
    /// M108: when true, the classic evaluation's completion
    /// value is called if it is callable (BiDi preload-script
    /// contract, WD §7.6.2 steps 11-18 — a non-invoked arrow
    /// function declaration must RUN). False for document
    /// scripts and CDP init scripts (execute-as-script, exactly
    /// as before).
    pub invoke_if_callable: bool,
    /// Resolved absolute URL for an external script (used as the
    /// error filename when it throws or exceeds the size cap, and
    /// as the module's path for imports); the document URL for an
    /// inline module; `None` for inline classic scripts.
    pub url: Option<String>,
    /// M142: the credentials mode for a MODULE entry, from the
    /// `<script crossorigin>` attribute (HTML §2.5.4 + §4.12.1.1
    /// step 27 — absent/anonymous/empty/invalid → `same-origin`,
    /// `use-credentials` → `include`; there is no `omit`).
    /// The executor records it in the loader before evaluation
    /// so the entry's imports inherit it (§2.2). `None` for
    /// classic entries (never a module mode) and for entries not
    /// built from a document element (init scripts).
    pub credentials_mode: Option<crate::CredentialsMode>,
    /// M201 H3: inline script (no src) + its nonce attribute,
    /// for CSP script-src enforcement.
    pub inline: bool,
    pub nonce: Option<String>,
    /// M246: the script element (`document.currentScript`
    /// during classic execution); None for init scripts.
    pub element: Option<NodeRef>,
}

/// How many scripts were skipped, by reason.
#[derive(Debug, Clone, Copy, Default)]
pub struct SkippedCounts {
    /// Module scripts are entries since M10 — always 0. Kept for
    /// API stability; the executor reports skipped modules in
    /// `ScriptRunOutcome.skipped_modules` instead (non-zero only
    /// when JavaScript is disabled in the build).
    pub modules: usize,
    pub types: usize,
    pub external: usize,
}

/// Outcome of one `run_scripts` call.
#[derive(Debug, Default)]
pub struct ScriptRunOutcome {
    pub ran: usize,
    pub errors: Vec<JsError>,
    /// Module entries skipped because JavaScript is disabled in
    /// this build — 0 in practice in the `js` build (modules run).
    /// Kept for API stability.
    pub skipped_modules: usize,
    pub skipped_types: usize,
    /// External `<script src>` elements: never fetched in M7 (the
    /// resource loader is M8). Additive field — the plan's struct
    /// has no slot for them; filled by `Engine::run_scripts` from
    /// `count_skipped_scripts`.
    pub skipped_external: usize,
    /// Distinct modules loaded (entry + imports, deduped by URL).
    pub modules_loaded: usize,
    /// Module entries that failed (fetch/parse/link/eval error).
    pub modules_failed: usize,
}

/// `type` values that run as classic scripts (`""` = absent).
const CLASSIC_TYPES: &[&str] = &[
    "",
    "text/javascript",
    "application/javascript",
    "text/ecmascript",
    "application/ecmascript",
];

fn script_type_attr(node: &veyra_dom::NodeRef) -> String {
    node.borrow()
        .get_attribute("type")
        .unwrap_or("")
        .to_string()
}

fn has_src(node: &veyra_dom::NodeRef) -> bool {
    node.borrow()
        .get_attribute("src")
        .map(|s| !s.is_empty())
        .unwrap_or(false)
}

/// Inline `<script>` elements in run order: classic non-defer
/// first, then module entries in document order, then classic
/// defer, then classic async. External scripts (non-empty `src`)
/// and non-classic, non-module `type` values are excluded — see
/// `count_skipped_scripts`. An inline module's `url` is the
/// document URL (its import base).
pub fn collect_scripts(doc: &Document) -> Vec<ScriptEntry> {
    let mut plain = Vec::new();
    let mut modules = Vec::new();
    let mut deferred = Vec::new();
    let mut async_scripts = Vec::new();
    let mut order = 0;
    for node in descendants_inclusive(&doc.root) {
        if node.borrow().tag_name() != Some("script") {
            continue;
        }
        if has_src(&node) {
            continue;
        }
        let type_attr = script_type_attr(&node);
        let kind = if type_attr.eq_ignore_ascii_case("module") {
            ScriptKind::Module
        } else if CLASSIC_TYPES
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&type_attr))
        {
            ScriptKind::Classic
        } else {
            continue;
        };
        let defer = node.borrow().get_attribute("defer").is_some();
        let async_ = node.borrow().get_attribute("async").is_some();
        let source = text_content(&node);
        let url = if kind == ScriptKind::Module {
            doc.url.clone()
        } else {
            None
        };
        // M142: a module entry's credentials mode, from its
        // `crossorigin` attribute (same site that reads `src` /
        // `type`); classic entries carry none.
        let credentials_mode = if kind == ScriptKind::Module {
            Some(crate::credentials_mode_from_crossorigin(
                node.borrow().get_attribute("crossorigin").as_deref(),
            ))
        } else {
            None
        };
        let entry = ScriptEntry {
            source,
            kind,
            defer,
            async_,
            order,
            invoke_if_callable: false,
            url,
            credentials_mode,
            inline: true,
            nonce: node.borrow().get_attribute("nonce").map(|n| n.to_string()),
            element: Some(node.clone()),
        };
        order += 1;
        // Modules are deferred by nature: they form their own
        // group after classic non-defer scripts, in document
        // order, regardless of their `async`/`defer` attributes
        // (synchronous loading collapses those, honestly).
        match kind {
            ScriptKind::Module => modules.push(entry),
            // A classic script with both `defer` and `async` is async, per spec.
            ScriptKind::Classic if async_ => async_scripts.push(entry),
            ScriptKind::Classic if defer => deferred.push(entry),
            ScriptKind::Classic => plain.push(entry),
        }
    }
    plain.extend(modules);
    plain.extend(deferred);
    plain.extend(async_scripts);
    plain
}

/// Scripts joined with their fetched sources (M8, extended M10).
/// `sources` maps a script's RESOLVED absolute URL to its fetched
/// source text. Returns the run-ordered entries plus the number of
/// external scripts whose source was NOT in the map (fetch failed
/// or the `src` could not be resolved against the document URL —
/// those are omitted, never run, and counted by the caller as
/// `skipped_external`). Module scripts are entries exactly like
/// classic scripts now (inline modules carry the document URL;
/// external modules carry their resolved URL). Non-classic,
/// non-module types are excluded exactly as in `collect_scripts`.
pub fn collect_scripts_with_sources(
    doc: &Document,
    sources: &HashMap<String, String>,
) -> (Vec<ScriptEntry>, usize) {
    let mut plain = Vec::new();
    let mut modules = Vec::new();
    let mut deferred = Vec::new();
    let mut async_scripts = Vec::new();
    let mut failed_external = 0usize;
    let mut order = 0;
    for node in descendants_inclusive(&doc.root) {
        if node.borrow().tag_name() != Some("script") {
            continue;
        }
        let type_attr = script_type_attr(&node);
        let kind = if type_attr.eq_ignore_ascii_case("module") {
            ScriptKind::Module
        } else if CLASSIC_TYPES
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&type_attr))
        {
            ScriptKind::Classic
        } else {
            continue;
        };
        let defer = node.borrow().get_attribute("defer").is_some();
        let async_ = node.borrow().get_attribute("async").is_some();
        let (source, url, inline) = match node.borrow().get_attribute("src") {
            Some(src) if !src.is_empty() => {
                let resolved = doc
                    .url
                    .as_deref()
                    .and_then(|base| parse_url(base).ok())
                    .and_then(|b| b.resolve(&src).ok())
                    .map(|u| u.to_display())
                    .or_else(|| parse_url(&src).ok().map(|u| u.to_display()));
                let Some(abs) = resolved else {
                    failed_external += 1;
                    continue;
                };
                match sources.get(&abs) {
                    Some(source) => (source.clone(), Some(abs), false),
                    None => {
                        failed_external += 1;
                        continue;
                    }
                }
            }
            // Inline: a module's base URL is the document URL.
            _ => (
                text_content(&node),
                if kind == ScriptKind::Module {
                    doc.url.clone()
                } else {
                    None
                },
                true,
            ),
        };
        // M142: a module entry's credentials mode, from its
        // `crossorigin` attribute (same site that reads `src` /
        // `type`); classic entries carry none.
        let credentials_mode = if kind == ScriptKind::Module {
            Some(crate::credentials_mode_from_crossorigin(
                node.borrow().get_attribute("crossorigin").as_deref(),
            ))
        } else {
            None
        };
        let entry = ScriptEntry {
            source,
            kind,
            defer,
            async_,
            order,
            invoke_if_callable: false,
            url,
            credentials_mode,
            inline,
            nonce: node.borrow().get_attribute("nonce").map(|n| n.to_string()),
            element: Some(node.clone()),
        };
        order += 1;
        match kind {
            ScriptKind::Module => modules.push(entry),
            // A classic script with both `defer` and `async` is async, per spec.
            ScriptKind::Classic if async_ => async_scripts.push(entry),
            ScriptKind::Classic if defer => deferred.push(entry),
            ScriptKind::Classic => plain.push(entry),
        }
    }
    plain.extend(modules);
    plain.extend(deferred);
    plain.extend(async_scripts);
    (plain, failed_external)
}

/// Count the scripts `collect_scripts` skips, by reason. Module
/// scripts are entries since M10, so `modules` is always 0 here;
/// the executor reports skipped modules in the outcome when
/// JavaScript is disabled instead.
pub fn count_skipped_scripts(doc: &Document) -> SkippedCounts {
    let mut counts = SkippedCounts::default();
    for node in descendants_inclusive(&doc.root) {
        if node.borrow().tag_name() != Some("script") {
            continue;
        }
        if has_src(&node) {
            counts.external += 1;
            continue;
        }
        let type_attr = script_type_attr(&node);
        if type_attr.eq_ignore_ascii_case("module") {
            // Entries now, not skipped — counted in the outcome
            // only when the `js` feature is off (see run_scripts).
        } else if !CLASSIC_TYPES
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&type_attr))
        {
            counts.types += 1;
        }
    }
    counts
}

/// Run `scripts` in the runtime: classic non-defer first, then
/// module entries in document order, then classic defer, then
/// classic async. A script that throws records its `JsError` and
/// does NOT stop later scripts. A script larger than the runtime's
/// cap is skipped and recorded as an error, never truncated.
/// A failed module (parse/link/eval) is recorded in
/// `errors`/`modules_failed` and does not stop later scripts.
/// Microtask jobs are drained after each script. Returns early
/// with the module entries counted as skipped when JavaScript is
/// disabled in this build (scripts stay inert, with no errors).
/// Run page/init scripts in document order (classic plain,
/// modules, defer, async). `report_errors` (M128) reports each
/// throw as a window `error` event (`window.onerror` + `error`
/// listeners): `true` for PAGE scripts, `false` for init
/// (preload) scripts and for tests that do not test dispatch.
/// Driver evaluates never reach this function, so they never
/// fire `window.onerror` — Chrome does not fire it for DevTools
/// evaluate errors.
pub fn run_scripts(
    runtime: &mut BoaRuntime,
    scripts: &[ScriptEntry],
    report_errors: bool,
) -> ScriptRunOutcome {
    let mut outcome = ScriptRunOutcome::default();
    if !runtime.js_enabled() {
        outcome.skipped_modules = scripts
            .iter()
            .filter(|e| e.kind == ScriptKind::Module)
            .count();
        return outcome;
    }
    let max = runtime.max_script_bytes();
    let doc_url = runtime.document_url();
    // Group 0: classic plain, group 1: modules (document order),
    // group 2: classic defer, group 3: classic async (a classic
    // script with both `defer` and `async` is async, per spec).
    let mut groups: [Vec<&ScriptEntry>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for entry in scripts {
        let group = match entry.kind {
            ScriptKind::Module => 1,
            ScriptKind::Classic if entry.async_ => 3,
            ScriptKind::Classic if entry.defer => 2,
            ScriptKind::Classic => 0,
        };
        groups[group].push(entry);
    }
    for group in groups {
        for entry in group {
            // The error filename is the script's URL for external
            // scripts, `script:<order>` for inline ones.
            let filename = entry
                .url
                .clone()
                .unwrap_or_else(|| format!("script:{}", entry.order));
            if entry.source.len() > max {
                let err = JsError::new(format!(
                    "script {filename} skipped: {} bytes exceeds the {} byte cap",
                    entry.source.len(),
                    max
                ))
                .with_filename(filename);
                outcome.errors.push(err.clone());
                runtime.record_script_error(err);
                if entry.kind == ScriptKind::Module {
                    outcome.modules_failed += 1;
                }
                continue;
            }
            match entry.kind {
                ScriptKind::Classic => {
                    // M246: document.currentScript during the
                    // classic entry (modules keep null).
                    let previous = {
                        let shared = runtime.shared_doc();
                        let mut shared = shared.borrow_mut();
                        std::mem::replace(&mut shared.current_script, entry.element.clone())
                    };
                    let result = runtime.eval_with_thrown(&entry.source, &filename);
                    {
                        let shared = runtime.shared_doc();
                        shared.borrow_mut().current_script = previous;
                    }
                    match result
                {
                    (Ok(value), _) => {
                        outcome.ran += 1;
                        // M108: a BiDi preload script's
                        // declaration is evaluated and, if the
                        // completion value is callable, invoked.
                        // A call throw is recorded exactly once
                        // by `call_value_if_callable` (like
                        // `eval` above) — push it to the outcome
                        // only, never record it again.
                        if entry.invoke_if_callable {
                            if let Err(err) =
                                runtime.call_value_if_callable(value, &filename)
                            {
                                outcome.errors.push(err);
                            }
                        }
                    }
                    (Err(err), thrown) => {
                        // M96: `runtime.eval` already recorded
                        // the throw in `script_errors`; recording
                        // it here too would double it.
                        outcome.errors.push(err.clone());
                        // M128: report the throw as a window
                        // `error` event — page scripts only.
                        if report_errors {
                            runtime.report_window_error(&err, thrown);
                        }
                    }
                    }
                }
                ScriptKind::Module => {
                    // M144 item 5: the entry's credentials mode
                    // travels INTO the eval call and is recorded
                    // keyed by the parsed module's IDENTITY (not
                    // its URL) right after parsing, before
                    // evaluation — the entry's imports (static +
                    // dynamic) inherit it (§2.2), and two inline
                    // modules sharing the document URL never
                    // collide. A duplicate external entry reuses
                    // the cached module and is NOT re-recorded.
                    // An external module (URL != document URL) is
                    // deduped through the loader's parse cache; an
                    // inline module (URL == document URL, or no
                    // URL at all) is always parsed fresh — two
                    // inline modules share the document URL but
                    // are different modules.
                    let (result, thrown) = match &entry.url {
                        Some(url) if Some(url) != doc_url.as_ref() => {
                            runtime.eval_module_cached_with_mode(
                                &entry.source,
                                url,
                                entry.credentials_mode,
                            )
                        }
                        _ => runtime.eval_module_with_mode(
                            &entry.source,
                            entry.url.as_deref().unwrap_or("about:blank"),
                            entry.credentials_mode,
                        ),
                    };
                    match result {
                        Ok(loaded) => {
                            outcome.ran += 1;
                            outcome.modules_loaded += loaded;
                        }
                        Err(err) => {
                            outcome.modules_failed += 1;
                            outcome.errors.push(err.clone());
                            runtime.record_script_error(err.clone());
                            // M128: report the throw as a window
                            // `error` event — page scripts only.
                            if report_errors {
                                runtime.report_window_error(&err, thrown);
                            }
                        }
                    }
                }
            }
            let _ = runtime.drain_jobs();
        }
    }
    outcome
}

/// Result of scanning a document for `<script type="importmap">`
/// (M136). The engine calls this from `run_scripts` before any
/// script runs; the map is registered at collection time, not
/// run time, so every module entry and dynamic import in the run
/// sees it.
pub struct ImportMapRegistration {
    /// The first valid map found before any module script element,
    /// or `None` when the document has no usable map.
    pub map: Option<crate::import_map::ImportMap>,
    /// Errors for ignored maps (invalid JSON, a second map, a
    /// map after a module element, an external map). Recorded in
    /// the run outcome; never thrown into the page.
    pub errors: Vec<JsError>,
}

/// Scan `doc` in document order for `<script type="importmap">`
/// elements. The FIRST VALID map wins: an invalid first map does
/// not consume the slot (a later valid one before any module
/// element still registers); a registered map makes every later
/// importmap an error ("only one import map per document"); a map
/// after the first module element is ignored (spec: a map added
/// after module script load); an importmap with a `src` is
/// ignored (external import maps are not supported — the resource
/// scanner never fetches them either). A map with no usable
/// `"imports"` entries still registers (it is valid JSON with a
/// valid shape — an empty map, which makes every bare specifier
/// fail "not in import map").
pub fn collect_import_map(doc: &Document) -> ImportMapRegistration {
    use crate::import_map::ImportMap;
    let mut map = None;
    let mut errors = Vec::new();
    let mut registered = false;
    let mut saw_module = false;
    for node in descendants_inclusive(&doc.root) {
        if node.borrow().tag_name() != Some("script") {
            continue;
        }
        let type_attr = script_type_attr(&node);
        if type_attr.eq_ignore_ascii_case("module") {
            saw_module = true;
            continue;
        }
        if !type_attr.eq_ignore_ascii_case("importmap") {
            continue;
        }
        if registered {
            errors.push(JsError::new(
                "import map ignored: only one import map per document is allowed",
            ));
            continue;
        }
        if saw_module {
            errors.push(JsError::new(
                "import map ignored: import maps must appear before any module script",
            ));
            continue;
        }
        if has_src(&node) {
            errors.push(JsError::new(
                "import map ignored: external import maps are not supported",
            ));
            continue;
        }
        let base = doc.url.clone().unwrap_or_default();
        match ImportMap::parse(&text_content(&node), &base) {
            Ok(parsed) => {
                map = Some(parsed);
                registered = true;
            }
            Err(msg) => errors.push(JsError::new(format!("import map ignored: {msg}"))),
        }
    }
    ImportMapRegistration { map, errors }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "js")]
    use crate::JsValue;
    use veyra_html::parse_document;

    fn doc(html: &str) -> Document {
        parse_document(html).document
    }

    #[test]
    fn collect_scripts_classifies_and_orders() {
        let document = doc(
            r#"<html><head>
            <script>window.__m = ['a'];</script>
            <script type="module">window.__m.push('mod');</script>
            <script type="application/json">{}</script>
            <script src="https://example.com/x.js"></script>
            <script defer>window.__m.push('d');</script>
            <script async>window.__m.push('s');</script>
            <script>window.__m.push('b');</script>
            </head><body></body></html>"#,
        );
        let scripts = collect_scripts(&document);
        // M10: the module is an entry (group 1), not skipped.
        assert_eq!(scripts.len(), 5);
        assert!(!scripts[0].defer && !scripts[0].async_);
        assert_eq!(scripts[0].kind, ScriptKind::Classic);
        assert!(!scripts[1].defer && !scripts[1].async_);
        assert_eq!(scripts[1].kind, ScriptKind::Classic);
        assert_eq!(scripts[2].kind, ScriptKind::Module);
        assert!(scripts[3].defer && !scripts[3].async_);
        assert!(!scripts[4].defer && scripts[4].async_);
        let skipped = count_skipped_scripts(&document);
        assert_eq!(skipped.modules, 0);
        assert_eq!(skipped.types, 1);
        assert_eq!(skipped.external, 1);
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_order_and_throwing_script_does_not_stop() {
        let document = doc(
            r#"<html><head>
            <script>window.__m = ['a'];</script>
            <script>window.__m.push('b'); throw new Error('kaboom');</script>
            <script defer>window.__m.push('d');</script>
            <script async>window.__m.push('s');</script>
            <script type="module">window.__m.push('mod');</script>
            </head><body></body></html>"#,
        );
        let scripts = collect_scripts(&document);
        let mut rt = BoaRuntime::new(&document).unwrap();
        let outcome = run_scripts(&mut rt, &scripts, false);
        // M10: the module runs (group 1, after plain, before defer).
        assert_eq!(outcome.ran, 4);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].message.contains("kaboom"));
        assert_eq!(rt.script_errors().len(), 1);
        let marks = rt.eval("window.__m.join(',')", "test").unwrap();
        assert_eq!(marks, JsValue::String("a,b,mod,d,s".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_throwing_script_reports_window_onerror() {
        let document = doc(
            r#"<html><head>
            <script>window.__m = ['a'];</script>
            <script>window.__m.push('b'); throw new Error('kaboom');</script>
            <script>window.__m.push('c');</script>
            </head><body></body></html>"#,
        );
        let scripts = collect_scripts(&document);
        let mut rt = BoaRuntime::new(&document).unwrap();
        // Install the handler BEFORE the listener: registration
        // order must put the 5-arg handler call first.
        rt.eval(
            r#"window.__calls = [];
            window.onerror = function(m, s, l, c, e) {
                window.__calls.push([String(m), String(s), l, c, e instanceof Error]);
            };
            window.addEventListener('error', function(ev) {
                window.__calls.push(['listener', String(ev.message), ev.lineno, ev.colno]);
            });"#,
            "test",
        )
        .unwrap();
        let outcome = run_scripts(&mut rt, &scripts, true);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].message.contains("kaboom"));
        // Still recorded exactly once (M96) — the dispatch adds
        // no second record.
        assert_eq!(rt.script_errors().len(), 1);
        // The later script still ran.
        let marks = rt.eval("window.__m.join(',')", "test").unwrap();
        assert_eq!(marks, JsValue::String("a,b,c".to_string()));
        // Handler first, then the listener.
        let n = rt.eval("String(window.__calls.length)", "test").unwrap();
        assert_eq!(n, JsValue::String("2".to_string()));
        let msg = rt.eval("window.__calls[0][0]", "test").unwrap();
        assert!(matches!(msg, JsValue::String(ref s) if s.contains("kaboom")));
        // The harness document has no URL, so the source falls
        // back to "" (the driver gates assert the real URL).
        let src = rt.eval("window.__calls[0][1]", "test").unwrap();
        assert_eq!(src, JsValue::String(String::new()));
        let lineno = rt.eval("String(window.__calls[0][2])", "test").unwrap();
        assert_eq!(lineno, JsValue::String("1".to_string()));
        let colno = rt.eval("window.__calls[0][3] > 0", "test").unwrap();
        assert_eq!(colno, JsValue::Bool(true));
        let is_err = rt.eval("String(window.__calls[0][4])", "test").unwrap();
        assert_eq!(is_err, JsValue::String("true".to_string()));
        // The listener saw the same position.
        let tag = rt.eval("window.__calls[1][0]", "test").unwrap();
        assert_eq!(tag, JsValue::String("listener".to_string()));
        let llineno = rt.eval("String(window.__calls[1][2])", "test").unwrap();
        assert_eq!(llineno, JsValue::String("1".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_outer_html_and_xml_serializer_round_trip() {
        let document = doc(
            r#"<!DOCTYPE html><html><head><title>T</title></head><body><p id="para" data-note="a&amp;b">Hi <b>there</b></p><!-- c --></body></html>"#,
        );
        let scripts = collect_scripts(&document);
        let mut rt = BoaRuntime::new(&document).unwrap();
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.errors.len(), 0);
        // M129: outerHTML on the document element (getter-only,
        // same shape as the innerHTML getter).
        let outer = rt
            .eval("document.documentElement.outerHTML", "test")
            .unwrap();
        assert!(
            matches!(&outer, JsValue::String(s) if s.starts_with("<html")
                && s.contains("Hi") && s.contains("data-note=\"a&amp;b\"")),
            "outerHTML: {outer:?}"
        );
        // M129: XMLSerializer round-trips the whole document,
        // doctype included.
        let ser = rt
            .eval(
                "new XMLSerializer().serializeToString(document)",
                "test",
            )
            .unwrap();
        assert!(
            matches!(&ser, JsValue::String(s) if s.starts_with("<!DOCTYPE html>")
                && s.contains("<!-- c -->")),
            "serializeToString(document): {ser:?}"
        );
        // M129: document.doctype wraps the DocumentType node.
        let dt_name = rt.eval("document.doctype.nodeName", "test").unwrap();
        assert_eq!(dt_name, JsValue::String("html".to_string()));
        let dt_ser = rt
            .eval(
                "new XMLSerializer().serializeToString(document.doctype)",
                "test",
            )
            .unwrap();
        assert_eq!(dt_ser, JsValue::String("<!DOCTYPE html>".to_string()));
        // M129: a non-node argument is a TypeError, not a panic
        // and not `undefined`.
        let err = rt
            .eval(
                "try { new XMLSerializer().serializeToString(42); 'no-throw'; } catch (e) { e.name; }",
                "test",
            )
            .unwrap();
        assert_eq!(err, JsValue::String("TypeError".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_size_cap_skips_and_records() {
        let document = doc("<html><head><script>window.__x = 1;</script></head><body></body></html>");
        let scripts = collect_scripts(&document);
        assert_eq!(scripts.len(), 1);
        let mut rt = BoaRuntime::new(&document).unwrap();
        rt.set_max_script_bytes(5);
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.ran, 0);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].message.contains("exceeds"));
        assert_eq!(rt.script_errors().len(), 1);
    }

    #[test]
    fn collect_scripts_with_sources_joins_external_in_order() {
        let mut document = doc(
            r#"<html><head>
            <script>window.__m = ['inline-a'];</script>
            <script src="/app.js"></script>
            <script defer src="/deferred.js"></script>
            <script src="/missing.js"></script>
            <script type="module" src="/mod.js"></script>
            <script async src="/async.js"></script>
            <script>window.__m.push('inline-b');</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let mut sources = HashMap::new();
        sources.insert(
            "http://example.com/app.js".to_string(),
            "window.__m.push('app');".to_string(),
        );
        sources.insert(
            "http://example.com/deferred.js".to_string(),
            "window.__m.push('deferred');".to_string(),
        );
        sources.insert(
            "http://example.com/async.js".to_string(),
            "window.__m.push('async');".to_string(),
        );
        sources.insert(
            "http://example.com/mod.js".to_string(),
            "window.__m.push('mod');".to_string(),
        );
        let (scripts, failed) = collect_scripts_with_sources(&document, &sources);
        // /missing.js has no source (fetch failed); the module
        // script IS an entry now (M10).
        assert_eq!(failed, 1);
        assert_eq!(scripts.len(), 6);
        assert_eq!(scripts[0].url, None);
        assert_eq!(
            scripts[1].url.as_deref(),
            Some("http://example.com/app.js")
        );
        assert_eq!(scripts[2].url, None);
        assert_eq!(scripts[3].kind, ScriptKind::Module);
        assert_eq!(
            scripts[3].url.as_deref(),
            Some("http://example.com/mod.js")
        );
        assert!(scripts[4].defer);
        assert_eq!(
            scripts[4].url.as_deref(),
            Some("http://example.com/deferred.js")
        );
        assert!(scripts[5].async_);
        assert_eq!(
            scripts[5].url.as_deref(),
            Some("http://example.com/async.js")
        );
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_with_sources_executes_external_in_order() {
        let mut document = doc(
            r#"<html><head>
            <script>window.__m = ['inline-a'];</script>
            <script src="/app.js"></script>
            <script>throw new Error('inline boom');</script>
            <script src="/app2.js"></script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let mut sources = HashMap::new();
        sources.insert(
            "http://example.com/app.js".to_string(),
            "window.__m.push('app');".to_string(),
        );
        sources.insert(
            "http://example.com/app2.js".to_string(),
            "window.__m.push('app2');".to_string(),
        );
        let (scripts, failed) = collect_scripts_with_sources(&document, &sources);
        assert_eq!(failed, 0);
        let mut rt = BoaRuntime::new(&document).unwrap();
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.ran, 3);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].message.contains("inline boom"));
        let marks = rt.eval("window.__m.join(',')", "test").unwrap();
        assert_eq!(marks, JsValue::String("inline-a,app,app2".to_string()));
    }

    #[test]
    #[cfg(not(feature = "js"))]
    fn run_scripts_inert_without_js() {
        let document = doc("<html><head><script>window.__x = 1;</script><script type=\"module\">window.__y = 2;</script></head><body></body></html>");
        let scripts = collect_scripts(&document);
        let mut rt = BoaRuntime::new(&document).unwrap();
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.ran, 0);
        assert!(outcome.errors.is_empty());
        // The module entry is counted as skipped, not run.
        assert_eq!(outcome.skipped_modules, 1);
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_module_failure_does_not_stop_later_classic() {
        use crate::loader::ModuleFetchHook;
        let mut document = doc(
            r#"<html><head>
            <script>window.__m = ['a'];</script>
            <script type="module">import { q } from './nope.js'; window.__m.push('mod');</script>
            <script defer>window.__m.push('d');</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let scripts = collect_scripts(&document);
        assert_eq!(scripts.len(), 3);
        let mut rt = BoaRuntime::new(&document).unwrap();
        // Empty map: every import fails.
        let hook: ModuleFetchHook =
            std::rc::Rc::new(|url: &str, _mode: crate::CredentialsMode| Err(format!("could not find module `{url}`")));
        rt.set_module_fetch_hook(hook);
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.ran, 2, "plain + defer classic ran");
        assert_eq!(outcome.modules_failed, 1);
        assert_eq!(outcome.modules_loaded, 0);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].message.contains("could not find module"));
        let marks = rt.eval("window.__m.join(',')", "test").unwrap();
        assert_eq!(marks, JsValue::String("a,d".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_module_counts_and_imports() {
        use crate::loader::ModuleFetchHook;
        let mut document = doc(
            r#"<html><head>
            <script>window.__m = ['c'];</script>
            <script type="module">import { x } from './b.js'; window.__m.push('m' + x);</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let scripts = collect_scripts(&document);
        let mut rt = BoaRuntime::new(&document).unwrap();
        let hook: ModuleFetchHook = std::rc::Rc::new(|url: &str, _mode: crate::CredentialsMode| match url {
            "http://example.com/b.js" => Ok("export const x = 41;".to_string()),
            other => Err(format!("could not find module `{other}`")),
        });
        rt.set_module_fetch_hook(hook);
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.ran, 2);
        assert_eq!(outcome.modules_loaded, 2, "entry + dep");
        assert_eq!(outcome.modules_failed, 0);
        assert!(outcome.errors.is_empty());
        let marks = rt.eval("window.__m.join(',')", "test").unwrap();
        assert_eq!(marks, JsValue::String("c,m41".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn module_import_inherits_entry_use_credentials_mode() {
        // M142 (§2.2): a static import from an entry loaded
        // with `crossorigin="use-credentials"` is fetched with
        // the entry's mode (`include`) — the hook sees it.
        use crate::loader::ModuleFetchHook;
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut document = doc(
            r#"<html><head><script type="module" crossorigin="use-credentials" src="http://example.com/entry.js"></script></head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let mut sources = HashMap::new();
        sources.insert(
            "http://example.com/entry.js".to_string(),
            "import { v } from './lib.js'; window.__m = v;".to_string(),
        );
        let (scripts, failed) = collect_scripts_with_sources(&document, &sources);
        assert_eq!(failed, 0);
        assert_eq!(scripts.len(), 1);
        assert_eq!(
            scripts[0].credentials_mode,
            Some(crate::CredentialsMode::Include)
        );
        let seen: Rc<RefCell<Vec<(String, crate::CredentialsMode)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let seen2 = Rc::clone(&seen);
        let hook: ModuleFetchHook =
            std::rc::Rc::new(move |url: &str, mode: crate::CredentialsMode| {
                seen2.borrow_mut().push((url.to_string(), mode));
                match url {
                    "http://example.com/lib.js" => {
                        Ok("export const v = 'lib-ok';".to_string())
                    }
                    other => Err(format!("could not find module `{other}`")),
                }
            });
        let mut rt = BoaRuntime::new(&document).unwrap();
        rt.set_module_fetch_hook(hook);
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.modules_loaded, 2, "entry + dep");
        assert_eq!(
            seen.borrow().as_slice(),
            &[(
                "http://example.com/lib.js".to_string(),
                crate::CredentialsMode::Include
            )]
        );
        let m = rt.eval("window.__m", "test").unwrap();
        assert_eq!(m, JsValue::String("lib-ok".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn module_import_inherits_entry_default_same_origin_mode() {
        // M142 (§2.2): an entry WITHOUT `crossorigin` imports
        // with the default mode (`same-origin` — §2.1).
        use crate::loader::ModuleFetchHook;
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut document = doc(
            r#"<html><head><script type="module" src="http://example.com/entry.js"></script></head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let mut sources = HashMap::new();
        sources.insert(
            "http://example.com/entry.js".to_string(),
            "import { v } from './lib.js'; window.__m = v;".to_string(),
        );
        let (scripts, failed) = collect_scripts_with_sources(&document, &sources);
        assert_eq!(failed, 0);
        assert_eq!(scripts.len(), 1);
        assert_eq!(
            scripts[0].credentials_mode,
            Some(crate::CredentialsMode::SameOrigin)
        );
        let seen: Rc<RefCell<Vec<(String, crate::CredentialsMode)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let seen2 = Rc::clone(&seen);
        let hook: ModuleFetchHook =
            std::rc::Rc::new(move |url: &str, mode: crate::CredentialsMode| {
                seen2.borrow_mut().push((url.to_string(), mode));
                match url {
                    "http://example.com/lib.js" => {
                        Ok("export const v = 'lib-ok';".to_string())
                    }
                    other => Err(format!("could not find module `{other}`")),
                }
            });
        let mut rt = BoaRuntime::new(&document).unwrap();
        rt.set_module_fetch_hook(hook);
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(
            seen.borrow().as_slice(),
            &[(
                "http://example.com/lib.js".to_string(),
                crate::CredentialsMode::SameOrigin
            )]
        );
        let m = rt.eval("window.__m", "test").unwrap();
        assert_eq!(m, JsValue::String("lib-ok".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn inline_modules_with_different_modes_do_not_collide() {
        // M144 item 5: two inline modules on one page with
        // different `crossorigin` values keep their OWN modes —
        // the mode map is keyed by module identity, not by the
        // shared document URL (last-wins today). The collision
        // only bites on a DEFERRED import: a static import runs
        // during its own entry's evaluation, right after its own
        // recording, so the sequential executor masks it. Here the
        // first (anonymous) module only DEFINES the import, and a
        // defer classic script — which runs after BOTH entries
        // recorded — calls it; on the old tree the lookup reads
        // the SECOND module's mode (`include`).
        // (The two imports use DIFFERENT URLs: the parse cache
        // dedupes by URL, so the same URL would call the hook
        // only once and could not show the second mode.)
        use crate::loader::ModuleFetchHook;
        use crate::runtime::JsRuntime;
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut document = doc(
            r#"<html><head>
            <script type="module" crossorigin="anonymous">window.__importA = () => import('http://example.com/a.js');</script>
            <script type="module" crossorigin="use-credentials">import { v } from 'http://example.com/b.js'; window.__b = v;</script>
            <script defer>window.__p = window.__importA().then(m => { window.__a = m.v; return m.v; }).catch(e => { window.__aErr = e.message; });</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let scripts = collect_scripts(&document);
        assert_eq!(scripts.len(), 3);
        assert_eq!(
            scripts[0].credentials_mode,
            Some(crate::CredentialsMode::SameOrigin)
        );
        assert_eq!(
            scripts[1].credentials_mode,
            Some(crate::CredentialsMode::Include)
        );
        let seen: Rc<RefCell<Vec<(String, crate::CredentialsMode)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let seen2 = Rc::clone(&seen);
        let hook: ModuleFetchHook =
            std::rc::Rc::new(move |url: &str, mode: crate::CredentialsMode| {
                seen2.borrow_mut().push((url.to_string(), mode));
                match url {
                    "http://example.com/a.js" => {
                        Ok("export const v = 'a-ok';".to_string())
                    }
                    "http://example.com/b.js" => {
                        Ok("export const v = 'b-ok';".to_string())
                    }
                    other => Err(format!("could not find module `{other}`")),
                }
            });
        let mut rt = BoaRuntime::new(&document).unwrap();
        rt.set_module_fetch_hook(hook);
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        // b.js (module 2's static import, during its eval) then
        // a.js (the deferred import, after both entries recorded).
        assert_eq!(
            seen.borrow().as_slice(),
            &[
                (
                    "http://example.com/b.js".to_string(),
                    crate::CredentialsMode::Include
                ),
                (
                    "http://example.com/a.js".to_string(),
                    crate::CredentialsMode::SameOrigin
                ),
            ]
        );
        let b = rt.eval("window.__b", "test").unwrap();
        assert_eq!(b, JsValue::String("b-ok".to_string()));
        // The deferred import's promise settles through the job
        // drain; `eval_awaited` waits for it.
        let a = rt.eval_awaited("window.__p", "test", None).unwrap();
        assert_eq!(a, JsValue::String("a-ok".to_string()));
        let a2 = rt.eval("window.__a", "test").unwrap();
        assert_eq!(a2, JsValue::String("a-ok".to_string()));
    }

    #[test]
    fn collect_scripts_records_entry_module_credentials_mode() {
        // M142 (§2.1): the entry's mode comes from its
        // `crossorigin` attribute — absent / anonymous /
        // empty / invalid all mean `same-origin`,
        // `use-credentials` means `include`; a classic
        // script carries NO mode (never gated). External
        // entries come from `collect_scripts_with_sources`
        // (`collect_scripts` only collects inline scripts);
        // classics run first, then modules in document order.
        use crate::CredentialsMode::*;
        let mut document = doc(
            r#"<html><head>
            <script type="module" src="http://example.com/a.js"></script>
            <script type="module" crossorigin="anonymous" src="http://example.com/b.js"></script>
            <script type="module" crossorigin="use-credentials" src="http://example.com/c.js"></script>
            <script type="module" crossorigin="" src="http://example.com/d.js"></script>
            <script type="module" crossorigin="bogus" src="http://example.com/e.js"></script>
            <script src="http://example.com/classic.js"></script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let mut sources = HashMap::new();
        for name in ["a", "b", "c", "d", "e"] {
            sources.insert(
                format!("http://example.com/{name}.js"),
                String::new(),
            );
        }
        sources.insert(
            "http://example.com/classic.js".to_string(),
            String::new(),
        );
        let (scripts, failed) = collect_scripts_with_sources(&document, &sources);
        assert_eq!(failed, 0);
        assert_eq!(scripts.len(), 6);
        assert_eq!(scripts[0].credentials_mode, None);
        assert_eq!(scripts[1].credentials_mode, Some(SameOrigin));
        assert_eq!(scripts[2].credentials_mode, Some(SameOrigin));
        assert_eq!(scripts[3].credentials_mode, Some(Include));
        assert_eq!(scripts[4].credentials_mode, Some(SameOrigin));
        assert_eq!(scripts[5].credentials_mode, Some(SameOrigin));
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_duplicate_external_module_runs_once() {
        let mut document = doc(
            r#"<html><head>
            <script type="module" src="/m.js"></script>
            <script type="module" src="/m.js"></script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let mut sources = HashMap::new();
        sources.insert(
            "http://example.com/m.js".to_string(),
            "window.__m = (window.__m || 0) + 1;".to_string(),
        );
        let (scripts, failed) = collect_scripts_with_sources(&document, &sources);
        assert_eq!(failed, 0);
        assert_eq!(scripts.len(), 2);
        let mut rt = BoaRuntime::new(&document).unwrap();
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.ran, 2, "both entries succeed");
        assert_eq!(outcome.modules_loaded, 1, "one distinct module");
        assert_eq!(outcome.modules_failed, 0);
        let n = rt.eval("window.__m", "test").unwrap();
        assert_eq!(n, JsValue::Number(1.0), "side effect ran once");
    }

    #[test]
    fn collect_import_map_first_valid_wins() {
        let mut document = doc(
            r#"<html><head>
            <script type="importmap">{"imports": {"my-lib": "./lib.js"}}</script>
            <script type="importmap">{"imports": {"my-lib": "./other.js"}}</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let reg = collect_import_map(&document);
        assert_eq!(reg.errors.len(), 1);
        assert!(reg.errors[0].message.contains("only one import map"));
        let map = reg.map.expect("first map registers");
        assert_eq!(
            map.lookup("my-lib", "http://example.com/page.html").unwrap(),
            Some("http://example.com/lib.js".to_string())
        );
    }

    #[test]
    fn collect_import_map_invalid_first_map_does_not_consume_slot() {
        let mut document = doc(
            r#"<html><head>
            <script type="importmap">{not json</script>
            <script type="importmap">{"imports": {"my-lib": "./lib.js"}}</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let reg = collect_import_map(&document);
        assert_eq!(reg.errors.len(), 1);
        assert!(reg.errors[0].message.contains("not valid JSON"));
        assert!(reg.map.is_some(), "second valid map registers");
    }

    #[test]
    fn collect_import_map_after_module_is_ignored() {
        let mut document = doc(
            r#"<html><head>
            <script type="module">import './x.js';</script>
            <script type="importmap">{"imports": {"my-lib": "./lib.js"}}</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let reg = collect_import_map(&document);
        assert!(reg.map.is_none());
        assert_eq!(reg.errors.len(), 1);
        assert!(reg.errors[0].message.contains("before any module"));
    }

    #[test]
    fn collect_import_map_external_is_ignored() {
        let mut document = doc(
            r#"<html><head>
            <script type="importmap" src="/map.json"></script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let reg = collect_import_map(&document);
        assert!(reg.map.is_none());
        assert_eq!(reg.errors.len(), 1);
        assert!(reg.errors[0].message.contains("external"));
    }

    #[test]
    #[cfg(feature = "js")]
    fn run_scripts_import_map_resolves_bare_import() {
        let mut document = doc(
            r#"<html><head>
            <script type="importmap">{"imports": {"my-lib": "./lib.js"}}</script>
            <script type="module">import { v } from 'my-lib'; window.__lib = v;</script>
            </head><body></body></html>"#,
        );
        document.url = Some("http://example.com/page.html".to_string());
        let scripts = collect_scripts(&document);
        let reg = collect_import_map(&document);
        assert!(reg.errors.is_empty());
        assert!(reg.map.is_some());
        let mut rt = BoaRuntime::new(&document).unwrap();
        rt.set_import_map(reg.map);
        let hook = std::rc::Rc::new(|url: &str, _mode: crate::CredentialsMode| match url {
            "http://example.com/lib.js" => Ok("export const v = 'lib-ok';".to_string()),
            other => Err(format!("could not find module `{other}`")),
        });
        rt.set_module_fetch_hook(hook);
        let outcome = run_scripts(&mut rt, &scripts, false);
        assert_eq!(outcome.modules_failed, 0);
        assert!(outcome.errors.is_empty());
        let v = rt.eval("window.__lib", "test").unwrap();
        assert_eq!(v, JsValue::String("lib-ok".to_string()));
    }

    #[test]
    #[cfg(feature = "js")]
    fn dom_parser_html_xml_and_parsererror() {
        // M243: DOMParser 1b at the binding level (the gate
        // scripts prove the same over CDP/BiDi).
        let document = doc("<!doctype html><body><p>main</p></body>");
        let mut rt = BoaRuntime::new(&document).unwrap();
        let v = rt
            .eval(
                r#"
                const p = new DOMParser();
                const html = p.parseFromString(
                    '<script>window.__ran = 1;</script><p id="x">hi</p>',
                    'text/html');
                const xml = p.parseFromString(
                    '<r xmlns:p="urn:p"><p:c><![CDATA[a<b]]></p:c></r>',
                    'text/xml');
                const bad = p.parseFromString('<r><a></r>', 'application/xml');
                let enumErr = 'none';
                try { p.parseFromString('<r/>', 'text/plain'); }
                catch (e) { enumErr = e.name; }
                [
                    typeof window.__ran,
                    html.contentType, html.querySelector('#x').textContent,
                    html instanceof HTMLDocument, String(html.defaultView),
                    xml.contentType, xml.documentElement.tagName,
                    xml.documentElement.firstElementChild.firstChild.data,
                    xml.documentElement.firstElementChild.namespaceURI,
                    bad.documentElement.localName,
                    bad.documentElement.namespaceURI,
                    enumErr,
                ].join('|')
                "#,
                "test",
            )
            .unwrap();
        assert_eq!(
            v,
            JsValue::String(
                "undefined|text/html|hi|true|null|text/xml|r|a<b|urn:p|parsererror|http://www.mozilla.org/newlayout/xml/parsererror.xml|TypeError"
                    .to_string()
            )
        );
    }
}
