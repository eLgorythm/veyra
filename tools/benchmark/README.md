# Veyra benchmark suite

Deterministic local benchmark scenarios (JS, DOM/page, engine phases via
`veyra bench`, peak RSS). Run from repo root with a release build:

```sh
cargo build --release
python3 tools/benchmark/run.py --note "fedora charger balanced"
```

Suite v2 (2026-12-30): 2 warmup reps discarded before 7 timed reps
(median/mean/min/max/stdev recorded), full engine scenario names
(v1 truncated to the first token), µs rows converted, meta records
host/platform/CPU count/binary size/date instead of a hardcoded note,
and scenarios for Intl, TextEncoder, structuredClone, WAAPI seek +
getComputedStyle, CSS animation seek, canvas2d, and :has/:is selectors.
Fixtures are written to a temp dir, never into the repo tree.

Results land in `tools/benchmark/results.json` and are recorded to the
Benchmark Veyra dashboard. Numbers are this-machine baselines for
regression comparison, not cross-browser claims. Always record the
power condition in `--note` (charger vs battery changes medians on
laptops — measured 1.59x on function calls) and never mix series
across conditions. Run alone — never beside a milestone builder;
CPU contention corrupts medians.

## One command for everything

```sh
python3 tools/benchmark/all.py --note "fedora charger balanced"
python3 tools/benchmark/all.py --only suite,protocol
python3 tools/benchmark/all.py --skip soak,standards
python3 tools/benchmark/all.py --jit-binary PATH --interp-binary PATH
```

`all.py` orchestrates the existing harnesses sequentially (suite
`run.py`, `protocol.py`, `react-bench.mjs`, `jit.py`, `soak.mjs`,
`security.mjs`, `standards.py`), checks CPU cleanliness before each
phase, reports blocked phases as skipped with a reason, and writes a
combined JSON summary plus per-phase logs. See
`docs/BENCHMARK_PLAN.md` for the 16-category map.

The `jit` phase (`jit.py`, needs `--jit-binary` + `--interp-binary`
built from the same basis) covers hot arithmetic/float, alloc,
property get/set, length, index, length+index, temp-object
set-create/literal/literal4, reentry, and cold code; both binaries
must print identical results per scenario.
