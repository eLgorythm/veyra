# Veyra benchmark suite

Deterministic local benchmark scenarios (JS, DOM, engine phases via
`veyra bench`, peak RSS). Run from repo root with a release build:

```sh
cargo build --release --offline
python3 tools/benchmark/run.py
```

Results land in `tools/benchmark/results.json` and are recorded to the
Benchmark Veyra dashboard. Numbers are this-machine baselines for
regression comparison, not cross-browser claims. Run alone — never
beside a milestone builder; CPU contention corrupts medians.
