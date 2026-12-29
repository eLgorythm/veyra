# Veyra benchmark plan — all 16 categories

Principle: **measure first, optimize second, claim compatibility only
after reproducible testing.** The 417-item checklist (Benchmark Veyra
space) is the scope; this plan is the order harnesses get built.
Every run: release build, local fixtures, warmup + median-of-7,
machine + power condition recorded, series never mixed across
conditions. No mocks, no engine changes to flatter numbers.
Never probe Shopee/Tokopedia/TikTok/banks.

Status key: DONE = harness runs and baselines recorded;
PARTIAL = some scenarios measured; TODO = no harness yet.

| # | Category | Status | Harness | Primary metric |
|---|----------|--------|---------|----------------|
| 1 | JavaScript Engine | DONE | `tools/benchmark/run.py` suite v2 (12 JS scenarios) | median ms, stdev, RSS |
| 2 | DOM & Web API | PARTIAL | run.py page scenarios (DOM, WAAPI, CSS anim, canvas2d, selector) | median ms |
| 3 | Framework Compatibility | TODO | React TodoMVC bundle already in both client-test fixtures; needs a driver page + timing harness. Vue/Svelte bundles not yet vendored | mount + interaction ms |
| 4 | CSS & Style Engine | PARTIAL | `veyra bench` css/style rows + selector scenario | median ms |
| 5 | Layout, Paint & Rendering | PARTIAL | `veyra bench` layout/paint/compositor/scroll rows | median ms, raster bytes |
| 6 | Networking & Resource Loader | PARTIAL | `veyra bench` loopback rows only (floor, not internet) | median ms, MB/s |
| 7 | Playwright CDP Compatibility | TODO | `crates/veyra-devtools/tests/client/latency-bench.mjs` + `goto-timing.mjs` exist; wrap into suite with command-latency percentiles + standard-script corpus pass rate | p50/p95 cmd ms, corpus % |
| 8 | Puppeteer BiDi Compatibility | TODO | `crates/veyra-bidi/tests/client/latency-bench.mjs`; same wrapping as CDP | p50/p95 cmd ms, corpus % |
| 9 | Cross-Protocol Compatibility | TODO | same corpus over CDP and BiDi, diff results | parity % |
| 10 | Web Standards & Conformance | PARTIAL | `tests/wpt`, `tests/test262` exist; needs a scored, repeatable run recorded per milestone | pass % |
| 11 | Memory & Resource Efficiency | PARTIAL | peak RSS per scenario in run.py; binary size in meta. Missing: per-context cost, leak soak | MB, bytes |
| 12 | Stability & Reliability | TODO | soak harness: long session, many navigations/contexts, crash count | crashes, RSS drift |
| 13 | Security & Privacy | TODO | context-isolation probes (state leakage across contexts), loopback-only server checks; evidence exists from isolation milestones, not yet a measured suite | leak pass/fail |
| 14 | Real-World Website Testing | TODO | curated allowed-site list only (never Shopee/Tokopedia/TikTok/banks); load + interaction timing | load ms, errors |
| 15 | Performance Comparison | TODO | comparator engines as mechanism study only; no cross-browser claims until methodology is identical-machine, identical-fixture | ratio, labelled |
| 16 | Benchmark Report Requirements | PARTIAL | Benchmark Veyra space (checklist, run history, baseline); missing: generated per-milestone report | report completeness |

## Build order (value per cost)

1. **CDP + BiDi latency/corpus (7, 8, then 9)** — Veyra's
   differentiator; command latency has never been officially
   measured, and the raw benches already exist.
2. **Framework React (3)** — bundle already vendored; one harness.
3. **Stability soak (12) + memory per-context (11)** — one harness,
   feeds the thesis isolation measurements.
4. **Security/isolation probes (13)** — formalizes existing evidence.
5. **Standards scoring (10)** — repeatable WPT/test262 recording.
6. **Real-world (14), comparison (15), report generation (16)** —
   last, because claims need the methodology above to be solid first.

## Baselines on record

- M259 suite v1: sandbox + Fedora no-charge + Fedora charger
  (2026-12-28).
- M266 suite v2 (125 scenarios): sandbox clean + Fedora no-charge
  ×2 repeatable (median ratio 0.996), 2026-12-30. Warmup removes
  most of the governor penalty (function calls 288.60 → 178.90 ms
  no-charge). Known finding: WAAPI/CSS-animation seek +
  getComputedStyle ≈ 0.67 ms/seek (full style flush per seek).
- JIT has **no benchmark yet**: it lives on branch `veyra-jit`
  (feature `jit`, off by default). Its harness is separate:
  same binary built jit on/off, hot arithmetic loops past the
  tier-up threshold, steady-state speedup + compile cost + cold
  code must not regress. Build it after the lib.rs module split
  passes audit.
