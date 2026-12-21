//! `VeyraModuleLoader` — Boa 0.22 `ModuleLoader` backed by a URL
//! fetch hook (M10).
//!
//! The loader is URL-based, never path-based: Boa's built-in
//! filesystem loader (`SimpleModuleLoader`, rooted at `"."`) is NOT
//! used. Module sources come from the host hook installed by the
//! engine (`BoaRuntime::set_module_fetch_hook`), which is backed by
//! the veyra-resource loader — the same client, cache, cookies,
//! redirect/TLS rules, MIME gate and caps as classic scripts. The
//! loader itself never touches the network.
//!
//! Rules enforced here (spike-proven in `/tmp`/`~/module-spike`):
//!
//! * Specifier resolution against the importing module's absolute
//!   URL (`VeyraUrl::resolve`): relative (`./`, `../`) and absolute
//!   (`/x.js`, `https://…`) specifiers resolve; bare specifiers
//!   (`import 'lodash'`) resolve through the document's import
//!   map when one is registered (M136) and fail the link phase
//!   with a recorded error otherwise.
//! * Cross-origin allowed with CORS (M142, closing the M137
//!   deviation): an import may come from any `http(s)` origin,
//!   but the response must pass the Fetch §4.10 CORS check
//!   (`cors_check_module_fetch`, per-hop, sticky taint) against
//!   the document origin, with the credentials mode inherited
//!   from the importing module (HTML §8.1.6.7.3 — a module
//!   referrer inherits its recorded fetch options, default
//!   `same-origin`; a classic/realm referrer uses the default
//!   with no lookup). The mode is decided here and handed to
//!   the fetch hook; the ENGINE-side closure enforces the check
//!   next to the response headers. Note the origin for
//!   resolution is the *importing module's* URL, not the
//!   document URL — a cross-origin entry module may import
//!   modules from its own origin. `fetch()`/XHR stay
//!   same-origin-only (their own policy, enforced in
//!   bindings.rs, untouched by M137/M142).
//! * Dedupe: each absolute URL is parsed ONCE per document (the
//!   parsed `Module` is cached by URL). This is load-bearing, not
//!   an optimization: without it, a cycle re-parses the same URL
//!   into a fresh `Module` on every load and Boa's graph DFS never
//!   terminates (spike: 97% CPU hot loop, killed by timeout).
//! * `import.meta.url` is set to the module's absolute URL
//!   (`init_import_meta`). `import.meta.resolve` IS provided
//!   since M135 (one native fn per module, closing over the
//!   module's URL, calling `resolve_specifier` — see
//!   `init_import_meta`); bare specifiers resolve through the
//!   document's import map when one is registered (M136) and
//!   fail otherwise — the native fn consults the map for free,
//!   because it calls `resolve_specifier`.
//! * No `veyra:` or internal scheme: only `http`/`https` URLs are
//!   served; anything else fails in the loader before the hook is
//!   called. `javascript:`/`data:` specifiers fail the same way.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use veyra_core::{parse_url, CredentialsMode};

/// The host side of module fetching: absolute URL + the
/// credentials mode the fetch must use → source text, or an error
/// string (which the loader turns into a link-phase `TypeError`).
/// Installed by `Engine` (`BoaRuntime::set_module_fetch_hook`),
/// backed by the resource loader. The mode is decided by the
/// LOADER (per §2.2: the importing module's mode, inherited — see
/// `mode_for_referrer`) and enforced by the ENGINE-side closure,
/// which runs the CORS check next to the response headers. Without
/// a hook, every import fails with a recorded error — module
/// entries themselves still parse (inline modules need no fetch).
pub type ModuleFetchHook = Rc<dyn Fn(&str, CredentialsMode) -> Result<String, String>>;

/// True when `a` and `b` share scheme + host + effective port
/// (default ports count: `http://host` == `http://host:80`).
/// Same rule as `veyra_resource::same_origin`, duplicated here
/// because this crate must not depend on `veyra-resource`.
pub fn same_origin(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (parse_url(a), parse_url(b)) else {
        return false;
    };
    ua.scheme.eq_ignore_ascii_case(&ub.scheme)
        && ua.host.eq_ignore_ascii_case(&ub.host)
        && ua.effective_port() == ub.effective_port()
}

/// Resolve a module `specifier` against the importing module's
/// absolute URL `referrer`. Returns the absolute URL, or a plain
/// error string for the loader to report.
///
/// * `http(s)://…` — absolute, returned as-is (origin checked by
///   the caller against the referrer).
/// * `./x`, `../x`, `/x` — resolved via `VeyraUrl::resolve`.
/// * anything else — a bare specifier: when `map` is `Some`, the
///   import map is consulted first (M136) — a mapped specifier
///   returns the mapped URL, a `null` mapping fails blocked, an
///   unmapped specifier fails "not in import map". The lookup is
///   referrer-aware (M173): the most-specific scope matching
///   `referrer` wins, then top-level `"imports"`. When `map` is
///   `None` the old message is kept verbatim (M135 gates pin it).
///   Workers always pass `None` here (M173 §1.2: the HTML
///   Standard §8.1.5.1 step 5 gives workers an EMPTY import
///   map, so a bare specifier in a worker fails even when the
///   creating document has a map).
pub fn resolve_specifier(
    referrer: &str,
    specifier: &str,
    map: Option<&crate::import_map::ImportMap>,
) -> Result<String, String> {
    let spec = specifier.trim();
    if spec.is_empty() {
        return Err("empty module specifier".to_string());
    }
    // Absolute URL (has a scheme before any '/', '?' or '#').
    if let Some(colon) = spec.find(':') {
        if !spec[..colon].contains(['/', '?', '#']) {
            let scheme = spec[..colon].to_ascii_lowercase();
            if scheme != "http" && scheme != "https" {
                return Err(format!("unsupported module scheme: {scheme}"));
            }
            return parse_url(spec)
                .map(|u| u.to_display())
                .map_err(|e| e.to_string());
        }
    }
    if spec.starts_with("./") || spec.starts_with("../") || spec.starts_with('/') {
        let base = parse_url(referrer).map_err(|e| e.to_string())?;
        return base
            .resolve(spec)
            .map(|u| u.to_display())
            .map_err(|e| e.to_string());
    }
    if let Some(map) = map {
        return match map.lookup(spec, referrer) {
            Ok(Some(url)) => Ok(url),
            Ok(None) => Err(format!("bare specifier not in import map: {specifier}")),
            Err(msg) => Err(msg),
        };
    }
    Err(format!(
        "bare specifier not supported (no import maps): {specifier}"
    ))
}

/// The absolute URL of `referrer` for resolution: the module's own
/// path when it is a URL, else the document URL (classic-script
/// referrers carry the script's URL as their eval filename when the
/// engine ran them, but inline scripts carry `script:<order>` and
/// CLI evals carry `test`/`js-eval` — none of those are URLs, so
/// they fall back to the document URL; `about:blank` has no origin,
/// so relative imports from it fail).
#[cfg(feature = "js")]
fn referrer_url(
    referrer: &boa_engine::module::Referrer,
    document_url: Option<&str>,
) -> String {
    referrer
        .path()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| parse_url(s).is_ok())
        .or_else(|| document_url.map(|u| u.to_string()))
        .unwrap_or_default()
}

#[cfg(feature = "js")]
use boa_engine::module::{ModuleLoader, ModuleRequest, Referrer};
#[cfg(feature = "js")]
use boa_engine::object::{FunctionObjectBuilder, JsObject};
#[cfg(feature = "js")]
use boa_engine::{
    js_string, Context, JsNativeError, JsResult, JsString, JsValue, Module, NativeFunction, Source,
};
#[cfg(feature = "js")]
use std::future::Future;
#[cfg(feature = "js")]
use std::path::Path;

#[cfg(feature = "js")]
use crate::runtime::HostState;

/// URL-based module loader (Boa 0.22 `ModuleLoader`).
///
/// Holds the shared `HostState` (to read the module fetch hook at
/// load time — the hook is installed by `Engine` after runtime
/// creation) and the per-document cache of parsed modules by
/// absolute URL. Installed on the `Context` at runtime creation
/// (`Context::builder().module_loader(...)`); `Context::default()`
/// would install Boa's path-based `SimpleModuleLoader` instead.
#[cfg(feature = "js")]
pub struct VeyraModuleLoader {
    state: Rc<RefCell<HostState>>,
    /// Parsed modules by absolute URL. See the module docs: the
    /// cache is what makes cycles terminate.
    parsed: RefCell<HashMap<String, Module>>,
    /// M173: `true` for dedicated-worker runtimes. A worker's
    /// import map is EMPTY by spec (HTML §8.1.5.1 step 5 — the
    /// map is set only when the global object implements
    /// `Window`), so a worker loader never consults the
    /// document's map (see `import_map()` below).
    is_worker: bool,
    /// M142: the credentials mode each module was fetched with,
    /// keyed by MODULE IDENTITY (`boa_engine::Module` is `Hash` +
    /// `Eq` by GC-pointer identity) — the mode a module's imports
    /// inherit (§2.2). The loader records a module's mode when it
    /// fetches it (imports) or when the runtime records an entry
    /// module's mode after parsing it, before evaluation
    /// (`record_mode`); a descendant import inherits its
    /// importer's mode from here. Keyed by identity, NEVER by
    /// URL: the spec's module map is keyed by (URL, type), but
    /// the mode is a property of the MODULE RECORD, and two
    /// inline modules share one document URL — URL-keying made
    /// the last recording win (M144 item 5). Identity-keying
    /// also means a duplicate external entry keeps the FIRST
    /// fetch's mode (the cached module is never re-recorded) —
    /// the spec-correct shape, where M142 re-recorded the second
    /// entry's mode. Holding a `Module` key pins that module
    /// until the loader (per-document runtime) drops; inline
    /// modules were already reachable through their realm's
    /// module graph while the document lives.
    modes: RefCell<HashMap<Module, CredentialsMode>>,
}

#[cfg(feature = "js")]
impl VeyraModuleLoader {
    pub fn new(state: Rc<RefCell<HostState>>) -> Self {
        VeyraModuleLoader {
            state,
            parsed: RefCell::new(HashMap::new()),
            modes: RefCell::new(HashMap::new()),
            is_worker: false,
        }
    }

    /// A loader for a dedicated-worker runtime (M173): identical
    /// to `new` except the worker's import map is EMPTY — the
    /// loader never consults the document's map (the HTML
    /// Standard §8.1.5.1 step 5 Window gate). URL-like imports
    /// still resolve normally through the shared fetch hook.
    pub fn new_worker(state: Rc<RefCell<HostState>>) -> Self {
        VeyraModuleLoader {
            state,
            parsed: RefCell::new(HashMap::new()),
            modes: RefCell::new(HashMap::new()),
            is_worker: true,
        }
    }

    /// Record the credentials mode a module was fetched with
    /// (entry modules: the runtime calls this right after parsing,
    /// before evaluation, with the mode from the `<script
    /// crossorigin>` attribute; imported modules: the loader
    /// records it itself after a successful fetch). Keyed by the
    /// module's identity — a duplicate entry module (same URL,
    /// cached) is NOT re-recorded: its fetch options are the
    /// first fetch's.
    pub fn record_mode(&self, module: &Module, mode: CredentialsMode) {
        self.modes.borrow_mut().insert(module.clone(), mode);
    }

    /// The credentials mode for a load whose referrer is
    /// `referrer` (HTML §8.1.6.7.3 HostLoadImportedModule): a
    /// MODULE referrer inherits that module's recorded fetch
    /// options (its own identity's entry, default `same-origin` —
    /// the default script fetch options — when unrecorded); a
    /// SCRIPT (classic) or REALM referrer uses the default script
    /// fetch options (`same-origin`) with NO map lookup, so a
    /// classic script's dynamic `import()` can never inherit an
    /// inline module's mode.
    fn mode_for_referrer(&self, referrer: &Referrer) -> CredentialsMode {
        match referrer {
            Referrer::Module(module) => self
                .modes
                .borrow()
                .get(module)
                .copied()
                .unwrap_or(CredentialsMode::SameOrigin),
            _ => CredentialsMode::SameOrigin,
        }
    }

    /// Look up an already-parsed module by absolute URL (for entry
    /// modules: a duplicate external `<script type="module" src>`
    /// reuses the cached module instead of re-parsing — Boa returns
    /// the already-fulfilled evaluation promise for it, so it does
    /// not re-run).
    pub fn cached(&self, url: &str) -> Option<Module> {
        self.parsed.borrow().get(url).cloned()
    }

    /// Insert a parsed module into the cache (entry modules parsed
    /// by `BoaRuntime::eval_module`).
    pub fn insert(&self, url: &str, module: Module) {
        self.parsed.borrow_mut().insert(url.to_string(), module);
    }

    /// Number of distinct modules parsed for this document (entry
    /// + imports, deduped by URL). The executor diffs this around
    /// each entry to fill `ScriptRunOutcome.modules_loaded`.
    pub fn module_count(&self) -> usize {
        self.parsed.borrow().len()
    }

    /// The fetch hook currently installed in `HostState`, if any.
    fn fetch_hook(&self) -> Option<ModuleFetchHook> {
        self.state.borrow().shared.borrow().module_fetch_hook.clone()
    }

    fn document_url(&self) -> Option<String> {
        self.state.borrow().shared.borrow().document_url.clone()
    }

    /// The document's import map, if one was registered by the
    /// engine (M136: first valid `<script type="importmap">`
    /// before any module element). Per-realm, per-document: the
    /// map lives in `SharedDocState` next to `document_url`, so
    /// a fresh runtime (a navigation rebuilds it) starts with
    /// no map, and two tabs/contexts never share one.
    ///
    /// M173: a WORKER loader always returns `None` here, even
    /// though the worker shares the document's `SharedDocState`
    /// (M136 §5.5's "worker runtimes keep `import_map: None`"
    /// was true only in the narrow sense that `set_import_map`
    /// is never called on a worker runtime — the shared state
    /// leaked the document's map into the worker's loader, and
    /// a probe on the M172 binary showed a worker's bare
    /// `import()` RESOLVING through it). The spec (HTML
    /// §8.1.5.1 step 5) gives workers an empty import map, so
    /// the worker gate lives here, at the one reader, not in
    /// the shared state (which the document's loader still
    /// needs). `init_import_meta` reads through this same
    /// method, so `import.meta.resolve` in a worker is empty
    /// too.
    fn import_map(&self) -> Option<crate::import_map::ImportMap> {
        if self.is_worker {
            return None;
        }
        self.state.borrow().shared.borrow().import_map.clone()
    }
}

#[cfg(feature = "js")]
impl ModuleLoader for VeyraModuleLoader {
    fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        context: &RefCell<&mut Context>,
    ) -> impl Future<Output = JsResult<Module>> {
        let result = (|| {
            let spec = request.specifier().to_std_string_escaped();
            let referrer_url = referrer_url(&referrer, self.document_url().as_deref());
            let map = self.import_map();
            let abs = resolve_specifier(&referrer_url, &spec, map.as_ref()).map_err(|e| {
                JsNativeError::typ().with_message(e)
            })?;
            // M142: cross-origin modules load ONLY when the
            // response passes the Fetch §4.10 CORS check (the M137
            // deviation — "loads without CORS" — is closed). The
            // mode comes from the referrer (§2.2: a module referrer
            // inherits its recorded mode, default `same-origin`; a
            // classic/realm referrer uses the default with no map
            // lookup) and is handed to the hook, whose ENGINE-side
            // closure enforces the check next to the headers.
            // `fetch()`/XHR keep their own policies (bindings.rs),
            // untouched here. The parsed-module cache below is
            // keyed by absolute URL, so a cross-origin module
            // dedupes correctly — and per §2.2(b) the spec's module
            // map is keyed by (URL, type), never by mode, so no
            // mode in the key is required.
            if let Some(module) = self.parsed.borrow().get(&abs) {
                return Ok(module.clone());
            }
            let hook = self.fetch_hook().ok_or_else(|| {
                JsNativeError::typ()
                    .with_message("module loading is not available: no fetch hook installed")
            })?;
            let mode = self.mode_for_referrer(&referrer);
            let source = hook(&abs, mode).map_err(|e| {
                JsNativeError::typ().with_message(e)
            })?;
            let module = Module::parse(
                Source::from_bytes(source.as_bytes()).with_path(Path::new(&abs)),
                None,
                &mut context.borrow_mut(),
            )?;
            self.parsed.borrow_mut().insert(abs.clone(), module.clone());
            // M142: the mode this module was fetched with is what
            // ITS descendants inherit — record it now, next to the
            // parse cache (same lifetime, keyed by the module's
            // identity so two inline modules sharing a URL never
            // collide — M144 item 5).
            self.record_mode(&module, mode);
            Ok(module)
        })();
        async { result }
    }

    fn init_import_meta(
        self: Rc<Self>,
        import_meta: &JsObject,
        module: &Module,
        context: &mut Context,
    ) {
        if let Some(path) = module.path() {
            let url = path.to_string_lossy().into_owned();
            let _ = import_meta.set(
                js_string!("url"),
                JsValue::from(JsString::from(url)),
                false,
                context,
            );
        }
        // M135: `import.meta.resolve(specifier)` — one native fn
        // per module, closing over that module's URL: the module
        // path when it is a URL, else the document URL (the
        // loader's own referrer rule, `referrer_url` — not a new
        // one). The fn calls `resolve_specifier` and nothing else:
        // resolution is syntactic only (WHATWG HTML Standard) —
        // no fetch, no same-origin check — and the call is the
        // M136 seam: import maps hook into `resolve_specifier`,
        // never into this native fn. The map is read here (at
        // module-evaluation time, after the engine registered it
        // at collection time) and cloned into the closure as
        // plain data, so `import.meta.resolve` consults the map
        // for free.
        let base_url: Option<String> = module
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|s| parse_url(s).is_ok())
            .or_else(|| self.document_url());
        let map = self.import_map();
        // M139 (M135 §5.4 CORRECTED — the plan's WebIDL arity
        // premise was wrong, verified against the live HTML
        // Standard before the fixed-tree run): `import.meta.
        // resolve` is a plain builtin function, NOT a WebIDL
        // operation — HostGetImportMetaProperties builds it with
        // `CreateBuiltinFunction(steps, 1, "resolve", « »)`,
        // there is NO `ImportMeta` interface, and the steps do
        // `ToString(specifier)` as their FIRST operation. A
        // missing argument therefore converts like `undefined`
        // (spec-correct, NO arity error) and resolution of
        // `"undefined"` fails with a TypeError — which is
        // exactly what this closure already does. Chromium
        // evidence (nodejs/node#49516, quoting Chromium
        // verbatim) confirms the shape: `Failed to execute
        // 'resolve' on 'import.meta': Failed to resolve module
        // specifier …` — a builtin-call wrapper around the
        // resolution failure, never an arity message. NO engine
        // change here: the follow-up is closed by pinning the
        // spec-correct 0-arg behavior in tests (see
        // `module_resolve_zero_args_converts_like_undefined`),
        // not by inventing an arity error. The resolver's
        // message stays verbatim (M135/M136 gates pin it).
        let resolve = {
            let base_url = base_url;
            let map = map;
            move |_this: &JsValue, args: &[JsValue], ctx: &mut Context| -> JsResult<JsValue> {
                let base = base_url.as_deref().ok_or_else(|| {
                    JsNativeError::typ()
                        .with_message("import.meta.resolve: no base URL for this module")
                })?;
                // ToString on arg 0 (a Symbol throws TypeError from
                // the conversion itself, which is correct); a
                // missing argument converts like `undefined`
                // (spec: the steps' first operation is
                // ToString(specifier), with no arity check).
                let spec = match args.first() {
                    Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
                    None => "undefined".to_string(),
                };
                match resolve_specifier(base, &spec, map.as_ref()) {
                    Ok(abs) => Ok(JsValue::from(JsString::from(abs))),
                    Err(msg) => Err(JsNativeError::typ().with_message(msg).into()),
                }
            }
        };
        // SAFETY: `NativeFunction::from_closure` is `unsafe`
        // because Boa's GC does not trace closure bodies: a closure
        // capturing a GC-managed value (`JsValue`/`JsObject`/
        // `JsString`) could use it after collection. The closure
        // built here captures exactly two values, `Option<String>`
        // and `Option<ImportMap>` (a `Vec` of `String`s), both
        // plain data — the same invariant as `make_native`
        // (`bindings.rs`).
        let native = unsafe { NativeFunction::from_closure(resolve) };
        let func = FunctionObjectBuilder::new(context.realm(), native)
            .name("resolve")
            .length(1)
            .build();
        let _ = import_meta.set(js_string!("resolve"), func, false, context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_relative_and_absolute() {
        let base = "http://example.com/dir/page.js";
        assert_eq!(
            resolve_specifier(base, "./b.js", None).unwrap(),
            "http://example.com/dir/b.js"
        );
        assert_eq!(
            resolve_specifier(base, "../up.js", None).unwrap(),
            "http://example.com/up.js"
        );
        assert_eq!(
            resolve_specifier(base, "/root.js", None).unwrap(),
            "http://example.com/root.js"
        );
        assert_eq!(
            resolve_specifier(base, "https://other.com/x.js", None).unwrap(),
            "https://other.com/x.js"
        );
        assert_eq!(
            resolve_specifier(base, "http://example.com:80/a.js", None).unwrap(),
            "http://example.com:80/a.js"
        );
    }

    #[test]
    fn resolve_bare_and_bad_schemes_fail() {
        let base = "http://example.com/dir/page.js";
        assert!(resolve_specifier(base, "lodash", None)
            .unwrap_err()
            .contains("bare specifier"));
        assert!(resolve_specifier(base, "react/jsx-runtime", None)
            .unwrap_err()
            .contains("bare specifier"));
        assert!(resolve_specifier(base, "veyra:internal", None)
            .unwrap_err()
            .contains("unsupported module scheme"));
        assert!(resolve_specifier(base, "javascript:alert(1)", None)
            .unwrap_err()
            .contains("unsupported module scheme"));
        assert!(resolve_specifier(base, "data:text/javascript,export{}", None)
            .unwrap_err()
            .contains("unsupported module scheme"));
        assert!(resolve_specifier(base, "", None).is_err());
    }

    #[test]
    fn resolve_bare_consults_import_map() {
        use crate::import_map::ImportMap;
        let base = "http://example.com/dir/page.js";
        let map = ImportMap::parse(
            r#"{"imports": {
                "my-lib": "./lib.js",
                "my-lib/": "./lib/",
                "blocked": null
            }}"#,
            "http://example.com/dir/page.html",
        )
        .unwrap();
        // Mapped: exact, prefix, and the map-registered error for
        // unmapped specifiers (NOT the no-map message — M135 gates
        // pin the old message only when no map is registered).
        assert_eq!(
            resolve_specifier(base, "my-lib", Some(&map)).unwrap(),
            "http://example.com/dir/lib.js"
        );
        assert_eq!(
            resolve_specifier(base, "my-lib/sub.js", Some(&map)).unwrap(),
            "http://example.com/dir/lib/sub.js"
        );
        assert!(resolve_specifier(base, "blocked", Some(&map))
            .unwrap_err()
            .contains("blocked by import map"));
        assert_eq!(
            resolve_specifier(base, "unmapped", Some(&map)).unwrap_err(),
            "bare specifier not in import map: unmapped"
        );
        // Non-bare specifiers bypass the map entirely.
        assert_eq!(
            resolve_specifier(base, "./b.js", Some(&map)).unwrap(),
            "http://example.com/dir/b.js"
        );
        // No map at all keeps the M135 message verbatim.
        assert_eq!(
            resolve_specifier(base, "my-lib", None).unwrap_err(),
            "bare specifier not supported (no import maps): my-lib"
        );
    }

    #[test]
    fn resolve_bare_consults_scopes_by_referrer() {
        use crate::import_map::ImportMap;
        let map = ImportMap::parse(
            r#"{"imports": {
                "a": "./top-a.js",
                "b": "./top-b.js",
                "x": "./top-x.js"
            }, "scopes": {
                "/scope2/": {"a": "./scope2-a.js", "x": null},
                "/scope2/scope3/": {"b": "./scope3-b.js"}
            }}"#,
            "http://example.com/dir/page.html",
        )
        .unwrap();
        let s2 = "http://example.com/scope2/r.mjs";
        let s3 = "http://example.com/scope2/scope3/r.mjs";
        let s1 = "http://example.com/scope1/r.mjs";
        // Most-specific scope wins; fallback to top-level.
        assert_eq!(
            resolve_specifier(s2, "a", Some(&map)).unwrap(),
            "http://example.com/dir/scope2-a.js"
        );
        assert_eq!(
            resolve_specifier(s3, "a", Some(&map)).unwrap(),
            "http://example.com/dir/scope2-a.js"
        );
        assert_eq!(
            resolve_specifier(s3, "b", Some(&map)).unwrap(),
            "http://example.com/dir/scope3-b.js"
        );
        assert_eq!(
            resolve_specifier(s2, "b", Some(&map)).unwrap(),
            "http://example.com/dir/top-b.js"
        );
        assert_eq!(
            resolve_specifier(s1, "a", Some(&map)).unwrap(),
            "http://example.com/dir/top-a.js"
        );
        // A null entry in the matching scope throws with NO
        // fallback to top-level.
        assert!(resolve_specifier(s2, "x", Some(&map))
            .unwrap_err()
            .contains("blocked by import map"));
        assert_eq!(
            resolve_specifier(s1, "x", Some(&map)).unwrap(),
            "http://example.com/dir/top-x.js"
        );
        // URL-like specifiers never consult any scope map.
        assert_eq!(
            resolve_specifier(s2, "./local.js", Some(&map)).unwrap(),
            "http://example.com/scope2/local.js"
        );
    }

    #[test]
    fn same_origin_cases() {
        assert!(same_origin(
            "http://example.com/a.js",
            "http://example.com:80/b.js"
        ));
        assert!(same_origin(
            "https://example.com/a.js",
            "https://example.com:443/b.js"
        ));
        assert!(!same_origin("http://example.com/a.js", "https://example.com/b.js"));
        assert!(!same_origin("http://example.com/a.js", "http://other.com/b.js"));
        assert!(!same_origin(
            "http://example.com:81/a.js",
            "http://example.com/b.js"
        ));
        assert!(!same_origin("not a url", "http://example.com/b.js"));
        assert!(!same_origin("about:blank", "http://example.com/b.js"));
    }
}
