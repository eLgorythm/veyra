//! Test262 `test/language/module-code/` subset runner (M10).
//!
//! Vendored corpus: `tests/test262/module-code/` (755 files) +
//! `tests/test262/harness/` (34 files, only `sta.js`, `assert.js`
//! and the files named in a test's `includes:` are loaded) +
//! `tests/test262/LICENSE` (BSD, from the test262 repo root).
//! Source: tc39/test262, HEAD `e4fbf57745c6aae3d1f12f181ecef78b1665d812`
//! (sparse checkout, 2026-11-07). The corpus is BSD-licensed;
//!
//! How it works, mirroring the official test262-harness runner:
//! - Files whose name ends `_FIXTURE.js` are imported by other
//!   tests, never run standalone → skipped.
//! - `sta.js` + `assert.js` are always evaluated first (classic
//!   scripts), then the test's own `includes:` in order.
//! - `$DONE` is provided by the harness (not by the vendored
//!   files — no module-code test includes `doneprintHandle.js`):
//!   it records completion and any async error on
//!   `globalThis.__test262_done` / `__test262_error`.
//! - `flags: [module]` → run as a module (`eval_module`); no
//!   `module` flag → run as a classic script (`eval`). The one
//!   script-mode file in this directory
//!   (`top-level-await/new-await-script-code.js`) tests that
//!   `await` is not a keyword in scripts — as a module it would
//!   be a syntax error, so the mode distinction matters.
//! - A test whose source calls `$DONOTEVALUATE()` is only parsed
//!   + linked (`parse_link_module`), never evaluated — that is
//!   what the call means (sta.js implements it as a throw).
//! - `negative: {phase: parse|resolution}` → `parse_link_module`
//!   must fail; `phase: runtime` → full evaluation must fail.
//!   Phase check is lenient: ANY error at the expected stage
//!   counts (Boa's parse/link error kinds are not distinguished
//!   by message — see `docs/MODULE_EVALUATION.md` §Test262).
//! - Relative imports resolve against `http://test262/...` and
//!   are served from the vendored tree by a test-only hook.
//! - `flags: [async]` → the test must call `$DONE()` (checked
//!   after draining jobs); `$DONE(error)` fails the test.
//! - Skipped, with a recorded reason: fixtures, `raw` flag,
//!   `import-attributes` and `source-phase-import` (JSON modules
//!   and the source-phase proposal are out of M10 scope).
//!
//! The test prints a per-file failure list and a summary, then
//!! asserts the pass rate stays at or above `MIN_PASS_RATE` — a
//! regression gate in the style of the M1 WPT gate
//! (`BASELINE_PASS_RATE`). The floor is set from the measured
//! rate (see `docs/MODULE_EVALUATION.md`); it is a floor, never
//! a target to inflate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use veyra_js::{BoaRuntime, JsValue, ModuleFetchHook};

/// Regression floor: measured 581/582 = 99.8% on the first full
/// run (2026-11-07); the floor sits just below it. Do not raise
/// it without a real conformance fix, and never lower it to hide
/// a regression.
const MIN_PASS_RATE: f64 = 0.99;

const PREAMBLE: &str = r#"
globalThis.__test262_done = false;
globalThis.__test262_error = null;
globalThis.__test262_print = '';
function print(msg) { globalThis.__test262_print += String(msg) + '\n'; }
function $DONE(error) {
  globalThis.__test262_done = true;
  if (error) {
    globalThis.__test262_error = (error && error.message) ? String(error.message) : String(error);
  }
}
"#;

#[derive(Default, Debug)]
struct Meta {
    flags: Vec<String>,
    includes: Vec<String>,
    features: Vec<String>,
    negative_phase: Option<String>,
    #[allow(dead_code)]
    negative_type: Option<String>,
}

fn parse_list(value: &str) -> Vec<String> {
    let value = value.trim().trim_start_matches('[').trim_end_matches(']');
    value
        .split(',')
        .map(|s| {
            s.trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_frontmatter(source: &str) -> Meta {
    let mut meta = Meta::default();
    let Some(start) = source.find("/*---") else {
        return meta;
    };
    let rest = &source[start + 5..];
    let Some(end) = rest.find("---*/") else {
        return meta;
    };
    let fm = &rest[..end];
    let mut in_negative = false;
    for line in fm.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(v) = t.strip_prefix("negative:") {
            if v.trim().is_empty() {
                in_negative = true;
            }
            continue;
        }
        if in_negative {
            if let Some(v) = t.strip_prefix("phase:") {
                meta.negative_phase = Some(v.trim().to_string());
                continue;
            }
            if let Some(v) = t.strip_prefix("type:") {
                meta.negative_type = Some(v.trim().to_string());
                continue;
            }
        }
        if let Some(v) = t.strip_prefix("flags:") {
            meta.flags = parse_list(v);
            in_negative = false;
            continue;
        }
        if let Some(v) = t.strip_prefix("includes:") {
            meta.includes = parse_list(v);
            in_negative = false;
            continue;
        }
        if let Some(v) = t.strip_prefix("features:") {
            meta.features = parse_list(v);
            in_negative = false;
            continue;
        }
        // Any other `key:` line ends the negative block.
        if t.contains(':') {
            in_negative = false;
        }
    }
    meta
}

fn collect_js_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_js_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "js") {
            out.push(path);
        }
    }
}

enum Outcome {
    Pass,
    Fail(String),
    Skip(String),
}

fn run_one(
    path: &Path,
    rel: &str,
    root: &Path,
    harness_dir: &Path,
) -> Outcome {
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    if file_name.ends_with("_FIXTURE.js") {
        return Outcome::Skip("fixture (imported by other tests)".to_string());
    }
    let rel_path = path.strip_prefix(root).unwrap_or(path);
    if rel_path
        .components()
        .any(|c| c.as_os_str() == "import-attributes" || c.as_os_str() == "source-phase-import")
    {
        return Outcome::Skip(
            "out of M10 scope (import-attributes / source-phase-import)".to_string(),
        );
    }
    let Ok(source) = std::fs::read_to_string(path) else {
        return Outcome::Fail("cannot read file".to_string());
    };
    let meta = parse_frontmatter(&source);
    if meta.flags.iter().any(|f| f == "raw") {
        return Outcome::Skip("raw flag".to_string());
    }
    if meta.features.iter().any(|f| {
        f == "import-attributes" || f.starts_with("source-phase-import")
    }) {
        return Outcome::Skip(
            "out of M10 scope (feature import-attributes / source-phase-import*)".to_string(),
        );
    }

    let entry_url = format!("http://test262/module-code/{rel}");
    let is_module = meta.flags.iter().any(|f| f == "module");
    let is_async = meta.flags.iter().any(|f| f == "async");
    let donotevaluate = source.contains("$DONOTEVALUATE()");

    let mut rt = match BoaRuntime::new_empty() {
        Ok(rt) => rt,
        Err(e) => return Outcome::Fail(format!("runtime creation failed: {e}")),
    };

    // Test-only hook: serve vendored files under http://test262/.
    let root = root.to_path_buf();
    let hook: ModuleFetchHook = Rc::new(move |url: &str, _mode: veyra_js::CredentialsMode| {
        let rel = url.strip_prefix("http://test262/").ok_or_else(|| {
            format!("test262 hook got a non-test262 URL: {url}")
        })?;
        let file = root.join(rel);
        std::fs::read_to_string(&file)
            .map_err(|_| format!("test262 fixture not found: {url}"))
    });
    rt.set_module_fetch_hook(hook);

    // Harness: preamble ($DONE/print), then sta.js + assert.js,
    // then the test's own includes, in order.
    let mut harness_scripts: Vec<(String, String)> = vec![(
        "test262-preamble".to_string(),
        PREAMBLE.to_string(),
    )];
    for name in ["sta.js", "assert.js"] {
        match std::fs::read_to_string(harness_dir.join(name)) {
            Ok(src) => harness_scripts.push((name.to_string(), src)),
            Err(_) => {
                return Outcome::Fail(format!("harness file missing: {name}"));
            }
        }
    }
    for name in &meta.includes {
        match std::fs::read_to_string(harness_dir.join(name)) {
            Ok(src) => harness_scripts.push((name.clone(), src)),
            Err(_) => {
                return Outcome::Fail(format!("include missing: {name}"));
            }
        }
    }
    for (name, src) in &harness_scripts {
        if let Err(e) = rt.eval(src, name) {
            return Outcome::Fail(format!("harness eval failed ({name}): {e}"));
        }
    }

    let negative_phase = meta.negative_phase.as_deref();
    if donotevaluate {
        if !is_module {
            return Outcome::Skip("script $DONOTEVALUATE (no parse-only API)".to_string());
        }
        // Parse + link only; never evaluate.
        return match rt.parse_link_module(&source, &entry_url) {
            Ok(()) => match negative_phase {
                Some("parse") | Some("resolution") => {
                    Outcome::Fail("expected parse/link failure, but parse+link succeeded".to_string())
                }
                _ => Outcome::Pass,
            },
            Err(e) => match negative_phase {
                Some("parse") | Some("resolution") => Outcome::Pass,
                _ => Outcome::Fail(format!("parse+link failed unexpectedly: {e}")),
            },
        };
    }

    let result = match (is_module, negative_phase) {
        (true, Some("parse") | Some("resolution")) => {
            // Failure must happen at parse/link; evaluation is
            // never reached.
            match rt.parse_link_module(&source, &entry_url) {
                Ok(()) => Err("expected parse/link failure, but it succeeded".to_string()),
                Err(e) => {
                    let _ = e;
                    Ok(())
                }
            }
        }
        (true, _) => match rt.eval_module(&source, &entry_url).0 {
            Ok(_) => {
                if negative_phase == Some("runtime") {
                    Err("expected runtime failure, but evaluation succeeded".to_string())
                } else {
                    Ok(())
                }
            }
            Err(e) => {
                if negative_phase == Some("runtime") {
                    Ok(())
                } else {
                    Err(format!("module evaluation failed: {e}"))
                }
            }
        },
        (false, _) => match rt.eval(&source, &entry_url) {
            Ok(_) => {
                if negative_phase.is_some() {
                    Err("expected script failure, but it succeeded".to_string())
                } else {
                    Ok(())
                }
            }
            Err(e) => {
                if negative_phase.is_some() {
                    Ok(())
                } else {
                    Err(format!("script evaluation failed: {e}"))
                }
            }
        },
    };
    if let Err(reason) = result {
        return Outcome::Fail(reason);
    }

    // Async tests must call $DONE() (with no error) after draining.
    if is_async {
        let _ = rt.drain_jobs();
        match rt.eval("globalThis.__test262_done", "test262-check") {
            Ok(JsValue::Bool(true)) => {}
            Ok(other) => {
                return Outcome::Fail(format!(
                    "$DONE was not called (flag = {other:?})"
                ));
            }
            Err(e) => return Outcome::Fail(format!("cannot read $DONE flag: {e}")),
        }
        if let Ok(JsValue::String(msg)) = rt.eval("globalThis.__test262_error", "test262-check")
        {
            if !msg.is_empty() {
                return Outcome::Fail(format!("$DONE called with error: {msg}"));
            }
        }
    }
    Outcome::Pass
}

#[test]
#[cfg(feature = "js")]
fn test262_module_code_subset() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../tests/test262/module-code");
    let harness_dir = manifest.join("../../tests/test262/harness");
    if !root.is_dir() {
        eprintln!("test262 corpus not vendored at {}; skipping", root.display());
        return;
    }
    let mut files = Vec::new();
    collect_js_files(&root, &mut files);
    files.sort();
    eprintln!("test262 module-code: {} files", files.len());

    let mut passed = 0usize;
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut skipped: HashMap<String, usize> = HashMap::new();
    let mut ran = 0usize;
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        match run_one(path, &rel, &manifest.join("../../tests/test262"), &harness_dir) {
            Outcome::Pass => {
                passed += 1;
                ran += 1;
            }
            Outcome::Fail(reason) => {
                failed.push((rel, reason));
                ran += 1;
            }
            Outcome::Skip(reason) => {
                *skipped.entry(reason).or_insert(0) += 1;
            }
        }
    }

    eprintln!("test262 module-code: ran={ran} passed={passed} failed={} skipped={}",
        failed.len(),
        skipped.values().sum::<usize>());
    for (reason, count) in &skipped {
        eprintln!("  skipped {count}: {reason}");
    }
    if !failed.is_empty() {
        eprintln!("  failures ({}):", failed.len());
        for (rel, reason) in failed.iter().take(100) {
            eprintln!("    FAIL {rel}: {reason}");
        }
        if failed.len() > 100 {
            eprintln!("    ... and {} more", failed.len() - 100);
        }
    }
    let pass_rate = if ran == 0 {
        1.0
    } else {
        passed as f64 / ran as f64
    };
    eprintln!(
        "test262 module-code pass rate: {passed}/{ran} = {:.1}% (floor {:.1}%)",
        pass_rate * 100.0,
        MIN_PASS_RATE * 100.0
    );
    assert!(
        pass_rate >= MIN_PASS_RATE,
        "test262 module-code pass rate {pass_rate:.3} below floor {MIN_PASS_RATE}"
    );
}
