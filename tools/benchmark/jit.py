#!/usr/bin/env python3
"""Official JIT benchmark: interpreter vs JIT, same source basis.
Usage: python3 tools/benchmark/jit.py --jit-binary PATH --interp-binary PATH
       [--out jit-results.json] [--note "..."]
Scenarios run via `veyra js-eval` on both binaries: hot arithmetic,
alloc, property get/set, length/index (JIT27b tier-1), temp-object
set-create/literal (JIT25/26 helpers, scalar-replacement gate),
reentry (nested hot call), cold code below the tier-up threshold
(must not regress). Warmup 2 + median-of-7.
Correctness: both binaries must print the same result per scenario."""
import argparse, datetime, json, os, platform, socket, statistics, subprocess, pathlib
ROOT = pathlib.Path(__file__).resolve().parents[2]
SCENARIOS = {
 "jit-hot-arithmetic": "function f(n){let s=0;for(let i=0;i<n;i++)s+=i*2-1;return s} f(2000000)",
 "jit-hot-float": "function f(n){let s=0.0;for(let i=0;i<n;i++)s+=i*1.5;return s} f(2000000)",
 "jit-alloc": "function f(n){let s=0;for(let i=0;i<n;i++){const o={a:i,b:i+1};s+=o.a+o.b}return s} f(500000)",
 "jit-property-get": "const o={a:1,b:2,c:3,d:4}; function f(n){let s=0;for(let i=0;i<n;i++)s+=o.a+o.b+o.c+o.d;return s} f(1000000)",
 "jit-property-set": "const o={a:0}; function f(n){for(let i=0;i<n;i++)o.a=i;return o.a} f(1000000)",
 "jit-length": "const a=[];for(let i=0;i<1024;i++)a.push(i); function f(n){let s=0;for(let i=0;i<n;i++)s+=a.length;return s} f(1000000)",
 "jit-index": "const a=[];for(let i=0;i<1024;i++)a.push(i); function f(n){let s=0;for(let i=0;i<n;i++)s+=a[i%1024];return s} f(1000000)",
 "jit-length-index": "const a=[];for(let i=0;i<1024;i++)a.push(i); function f(n){let s=0;for(let k=0;k<n;k++)for(let i=0;i<a.length;i++)s+=a[i];return s} f(2000)",
 "jit-temp-set-create": "function f(n){let s=0;for(let i=0;i<n;i++){const o={};o.x=i;s+=o.x}return s} f(500000)",
 "jit-temp-literal": "function f(n){let s=0;for(let i=0;i<n;i++){const o={x:i};s+=o.x}return s} f(500000)",
 "jit-temp-literal4": "function f(n){let s=0;for(let i=0;i<n;i++){const o={a:i,b:i+1,c:i+2,d:i+3};s+=o.a+o.d}return s} f(500000)",
 "jit-reentry": "function g(x){return x*2+1} function f(n){let s=0;for(let i=0;i<n;i++)s+=g(i);return s} f(1000000)",
 "jit-cold": "let s=0; for(let i=0;i<100;i++)s+=i; s",
}
def timed(binary, expr, reps=7, warmup=2):
    out = None
    for _ in range(warmup):
        r = subprocess.run([binary, "js-eval", expr], capture_output=True, text=True, timeout=300)
        if r.returncode != 0: raise RuntimeError(f"{binary}: {r.stderr[:300]}")
        out = r.stdout.strip()
    times = []
    for _ in range(reps):
        t = __import__("time").perf_counter()
        r = subprocess.run([binary, "js-eval", expr], capture_output=True, text=True, timeout=300)
        times.append((__import__("time").perf_counter() - t) * 1000)
        if r.returncode != 0: raise RuntimeError(f"{binary}: {r.stderr[:300]}")
        if r.stdout.strip() != out: raise RuntimeError(f"nondeterministic result {binary}")
    return round(statistics.median(times), 2), round(statistics.pstdev(times), 2), out
def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--jit-binary", required=True); ap.add_argument("--interp-binary", required=True)
    ap.add_argument("--out", default="tools/benchmark/jit-results.json"); ap.add_argument("--note", default="")
    a = ap.parse_args(); results = []
    for name, expr in SCENARIOS.items():
        im, isd, iout = timed(a.interp_binary, expr)
        jm, jsd, jout = timed(a.jit_binary, expr)
        ok = iout == jout
        row = {"category": "jit", "name": name, "interp_ms": im, "jit_ms": jm,
               "speedup": round(im / jm, 2) if jm else None, "correct": ok,
               "interp_stdev": isd, "jit_stdev": jsd}
        results.append(row)
        print(name, "interp", im, "jit", jm, "speedup", row["speedup"], "correct", ok)
    meta = {"schema": 1, "date": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
            "host": socket.gethostname(), "platform": platform.platform(),
            "jit_binary": a.jit_binary, "interp_binary": a.interp_binary, "note": a.note}
    pathlib.Path(ROOT / a.out if not os.path.isabs(a.out) else a.out).write_text(
        json.dumps({"meta": meta, "results": results}, indent=1))
    print("wrote", a.out)
if __name__ == "__main__": main()
