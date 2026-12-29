#!/usr/bin/env python3
"""Veyra protocol benchmark: CDP (Playwright lane) + BiDi (Puppeteer lane)
command latency, wrapping the existing client latency benches.
Usage: python3 tools/benchmark/protocol.py [--out protocol-results.json]
       [--note "sandbox"] [--skip-cdp] [--skip-bidi]
Each bench spawns the release binary on an ephemeral loopback port,
7 server starts x 7 iterations. Reports p50/p95/p99 per command.
Local fixture only; no external network."""
import argparse, datetime, json, os, platform, socket, statistics, subprocess, pathlib
ROOT = pathlib.Path(__file__).resolve().parents[2]
BENCHES = {
 "cdp": ROOT/"crates/veyra-devtools/tests/client/latency-bench.mjs",
 "bidi": ROOT/"crates/veyra-bidi/tests/client/latency-bench.mjs",
}
COMMANDS = {"startupMs":"server-startup","evaluateMs":"evaluate","screenshotMs":"screenshot"}

def pct(xs, q):
    s = sorted(xs); return round(s[min(len(s)-1, int(q*len(s)))], 2)

def run_bench(name, script, binary):
    r = subprocess.run(["node", str(script), binary], capture_output=True,
                       text=True, cwd=script.parent, timeout=600)
    if r.returncode != 0:
        raise RuntimeError(f"{name} bench failed: {r.stderr[-500:]}")
    data = json.loads(r.stdout.strip().splitlines()[-1])
    rows = []
    for key, label in COMMANDS.items():
        xs = data[key]["all"]
        rows.append({"category": name, "name": f"{name}-{label}",
                     "median_ms": round(statistics.median(xs), 2),
                     "p50_ms": pct(xs, .50), "p95_ms": pct(xs, .95),
                     "p99_ms": pct(xs, .99), "min_ms": round(min(xs), 2),
                     "max_ms": round(max(xs), 2), "samples": len(xs)})
    return rows

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--binary", default="target/release/veyra")
    ap.add_argument("--out", default="tools/benchmark/protocol-results.json")
    ap.add_argument("--note", default="")
    ap.add_argument("--skip-cdp", action="store_true")
    ap.add_argument("--skip-bidi", action="store_true")
    a = ap.parse_args()
    binary = str(ROOT/a.binary); results = []
    for name, script in BENCHES.items():
        if getattr(a, f"skip_{name}"): continue
        rows = run_bench(name, script, binary); results += rows
        for r in rows: print(r["name"], "p50", r["p50_ms"], "p95", r["p95_ms"], "ms")
    meta = {"schema": 1, "binary": a.binary, "binary_bytes": os.path.getsize(binary),
            "commit": subprocess.run(["git","rev-parse","--short","HEAD"],
                        capture_output=True, text=True, cwd=ROOT).stdout.strip(),
            "date": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
            "host": socket.gethostname(), "platform": platform.platform(),
            "note": a.note or "this-machine baseline only"}
    pathlib.Path(ROOT/a.out).write_text(json.dumps({"meta": meta, "results": results}, indent=1))
    print("wrote", a.out, len(results), "commands")
if __name__ == "__main__": main()
