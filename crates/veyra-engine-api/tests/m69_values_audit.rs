//! M69 live measurement probe (audit only, NOT a gate).
//!
//! Loads the live Wikipedia article the M47 audit measured
//! (`https://en.wikipedia.org/wiki/Internet`), waits 5 s idle,
//! then prints the `StyleStats` report for the loaded document
//! plus this process's VmRSS/VmHWM.
//!
//! `#[ignore]`: live network must never run in the default suite
//! (battery, regressions, Gate 0). The M69 driver runs it
//! explicitly with `-- --ignored --nocapture`, twice, and diffs
//! the two reports (Gate 1: counts identical, RSS within ±5%).
//!
//! What this file does NOT do: it adds no production API, no
//! endpoint, no BiDi/CDP command. `StyleMap::audit()` is the
//! in-tree harness (`crates/veyra-style/src/audit.rs`); this test
//! is only the live-page driver for it. If live Wikipedia is
//! unreachable, the test fails loudly — it never substitutes a
//! small fixture's numbers for the live page's (plan §5).

#![cfg(feature = "network")]

use std::fs;
use std::thread;
use std::time::Duration;

use veyra_engine_api::{Config, Engine};

/// The exact page M47 measured (2026-11-09/10).
const URL: &str = "https://en.wikipedia.org/wiki/Internet";

/// (VmRSS, VmHWM) in KiB, from /proc/self/status.
fn read_rss() -> (u64, u64) {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mut rss = 0u64;
    let mut hwm = 0u64;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss = rest.trim().split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        }
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            hwm = rest.trim().split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        }
    }
    (rss, hwm)
}

#[test]
#[ignore]
fn live_wikipedia_values_audit() {
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(URL).expect("live Wikipedia navigation must succeed");
    assert!(!title.is_empty(), "loaded document must have a title");
    // Idle window: let post-load JS settle before measuring.
    thread::sleep(Duration::from_secs(5));
    let (rss_kib, hwm_kib) = read_rss();
    let stats = engine.computed_styles().audit();
    println!("M69-LIVE url={URL} title={title}");
    println!("M69-LIVE rss_kib={rss_kib} hwm_kib={hwm_kib}");
    println!("M69-LIVE report:\n{}", stats.report());
    // Structural invariants only — the counts are measurements,
    // not pins; the driver diffs them across runs.
    assert_eq!(stats.values_entries, stats.styled_elements * 72);
    assert!(
        stats.styled_elements > 1_000,
        "Wikipedia should style thousands of elements, got {}",
        stats.styled_elements
    );
    assert!(
        stats.distinct_styles >= 1 && stats.distinct_styles <= stats.styled_elements,
        "distinct styles out of range: {}/{}",
        stats.distinct_styles,
        stats.styled_elements
    );
    assert!(stats.heap_values <= stats.values_entries);
    assert!(stats.values_bytes_accounting > 0);
    // M70 §1.6: the stored (shared) accounting must be a small
    // fraction of the logical accounting on the live page.
    assert!(
        stats.stored_values_bytes_accounting <= 10_000_000,
        "stored accounting must be <= ~10 MB, got {}",
        stats.stored_values_bytes_accounting
    );
    assert!(
        stats.stored_values_bytes_accounting < stats.values_bytes_accounting,
        "stored accounting must be below logical accounting"
    );
}

/// M70 §1.6: the second navigation must share identically — the
/// recompute hashes and interns the same way, so the stored
/// accounting and the distinct count must equal the first
/// navigation's. Separate `#[ignore]` test fn (eval §5 deviation
/// (f)): the timing line varies per run, so it cannot live inside
/// `live_wikipedia_values_audit` — the driver diffs that test's
/// full report across runs. The driver runs with
/// `--test-threads=1` so this test's output never interleaves
/// with the first test's report.
#[test]
#[ignore]
fn second_navigate_shares_identically() {
    let mut engine = Engine::new(Config::default());
    let title = engine.navigate(URL).expect("live Wikipedia navigation must succeed");
    assert!(!title.is_empty(), "loaded document must have a title");
    thread::sleep(Duration::from_secs(5));
    let first = engine.computed_styles().audit();
    let t0 = std::time::Instant::now();
    let title2 = engine.navigate(URL).expect("second navigation must succeed");
    let second_navigate_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(!title2.is_empty(), "second load must have a title");
    thread::sleep(Duration::from_secs(5));
    let second = engine.computed_styles().audit();
    println!("M70-LIVE second_navigate_ms={second_navigate_ms:.3}");
    println!("M70-LIVE second_stored={}", second.stored_values_bytes_accounting);
    println!("M70-LIVE second_distinct={}", second.distinct_styles);
    println!("M70-LIVE first_stored={}", first.stored_values_bytes_accounting);
    println!("M70-LIVE first_distinct={}", first.distinct_styles);
    assert_eq!(
        second.stored_values_bytes_accounting, first.stored_values_bytes_accounting,
        "the recompute must share identically"
    );
    assert_eq!(
        second.distinct_styles, first.distinct_styles,
        "the recompute must find the same distinct styles"
    );
}
