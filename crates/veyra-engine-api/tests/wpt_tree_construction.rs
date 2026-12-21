//! WPT tree-construction harness: runs every test in
//! `tests/wpt/tree-construction/*.dat` (vendored from the html5lib 1.1
//! PyPI sdist — the canonical HTML5 tree-construction corpus) against
//! the hand-written parser and reports the pass rate.
//!
//! Format (see `crates/veyra-html/src/dump.rs` for the dump rules):
//! `#data` → input, `#errors` (ignored), `#document` → expected dump,
//! `#document-fragment` + context line → fragment test. `#script-on`
//! tests are skipped: the engine runs with scripting disabled.
//!
//! The gate is `BASELINE_PASS_RATE`: once a rate is measured, it is
//! recorded here so a future regression fails the test instead of
//! silently lowering the rate. Set it to the measured rate after the
//! first run; do not lower it to make the test pass.

use std::collections::BTreeMap;
use std::path::PathBuf;

use veyra_html::{dump_document, dump_nodes, parse_document, parse_fragment};

/// Minimum overall pass rate (0.0–1.0). Measured 2026-11-06:
/// 1316/1692 = 77.8% (8 script-on tests skipped). The gate is set just
/// under the measured rate; never lower it to force a pass.
const BASELINE_PASS_RATE: f64 = 0.77;

struct DatTest {
    input: String,
    expected: String,
    fragment_context: Option<String>,
    script_on: bool,
}

fn parse_dat(content: &str) -> Vec<DatTest> {
    let mut tests = Vec::new();
    let mut cur: Option<DatTest> = None;
    let mut section = "";
    for line in content.lines() {
        match line {
            "#data" => {
                if let Some(t) = cur.take() {
                    tests.push(t);
                }
                cur = Some(DatTest {
                    input: String::new(),
                    expected: String::new(),
                    fragment_context: None,
                    script_on: false,
                });
                section = "data";
            }
            "#errors" | "#new-errors" => section = "ignore",
            "#document" => section = "document",
            "#document-fragment" => section = "fragment-context",
            "#script-on" => {
                if let Some(t) = cur.as_mut() {
                    t.script_on = true;
                }
                section = "ignore";
            }
            _ => {
                let Some(t) = cur.as_mut() else {
                    continue;
                };
                match section {
                    "data" => {
                        if !t.input.is_empty() {
                            t.input.push('\n');
                        }
                        t.input.push_str(line);
                    }
                    "document" => {
                        if !t.expected.is_empty() {
                            t.expected.push('\n');
                        }
                        t.expected.push_str(line);
                    }
                    "fragment-context" => {
                        t.fragment_context = Some(line.to_string());
                        section = "document";
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(t) = cur.take() {
        tests.push(t);
    }
    tests
}

#[test]
fn wpt_tree_construction() {
    let dir: PathBuf = format!(
        "{}/../../tests/wpt/tree-construction",
        env!("CARGO_MANIFEST_DIR")
    )
    .into();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}"))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "dat").unwrap_or(false))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .dat files found in {dir:?}");

    let mut per_file: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut total = 0usize;
    let mut passed = 0usize;
    let mut skipped_script_on = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for path in &files {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let content = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("cannot read {path:?}: {e}"));
        let tests = parse_dat(&content);
        eprintln!("running {name} ({} tests)", tests.len());
        let mut file_pass = 0usize;
        let mut file_total = 0usize;
        for (i, test) in tests.iter().enumerate() {
            if test.script_on {
                skipped_script_on += 1;
                continue;
            }
            file_total += 1;
            total += 1;
            let actual = match &test.fragment_context {
                Some(ctx) => dump_nodes(&parse_fragment(&test.input, ctx)),
                None => dump_document(&parse_document(&test.input).document),
            };
            // The .dat dump section ends with a blank separator line,
            // which the section parser folds into `expected` as a
            // trailing newline; ignore trailing whitespace on both
            // sides (no dump line can legitimately end in whitespace).
            if actual.trim_end() == test.expected.trim_end() {
                file_pass += 1;
                passed += 1;
            } else if failures.len() < 10000 {
                failures.push(format!(
                    "{name}#{i} input={:?}\n--- expected ---\n{}\n--- actual ---\n{}",
                    test.input, test.expected, actual
                ));
            }
        }
        per_file.insert(name, (file_pass, file_total));
    }

    for (name, (p, t)) in &per_file {
        let pct = if *t == 0 { 100.0 } else { 100.0 * *p as f64 / *t as f64 };
        println!("{name:32} {p:4}/{t:<4} {pct:5.1}%");
    }
    let rate = if total == 0 {
        1.0
    } else {
        passed as f64 / total as f64
    };
    println!(
        "\nWPT tree-construction: {passed}/{total} passed ({:.1}%), {skipped_script_on} script-on skipped",
        100.0 * rate
    );
    for f in &failures {
        println!("\n===== FAILURE =====\n{f}");
    }

    assert!(
        rate >= BASELINE_PASS_RATE,
        "WPT pass rate {rate:.3} below baseline {BASELINE_PASS_RATE}"
    );
}
