#!/usr/bin/env python3
"""One-command Veyra benchmark: orchestrates the existing harnesses
sequentially (never in parallel — CPU contention corrupts medians).

  python3 tools/benchmark/all.py --note "fedora charger balanced"
  python3 tools/benchmark/all.py --only suite,protocol
  python3 tools/benchmark/all.py --skip soak,standards
  python3 tools/benchmark/all.py --jit-binary PATH --interp-binary PATH

Phases (each is its own script, called as-is):
  suite     run.py          JS/DOM/engine, 125 scenarios
  protocol  protocol.py     CDP + BiDi command latency
  react     react-bench.mjs framework mount/interaction
  jit       jit.py          interpreter vs JIT (needs both binaries)
  soak      soak.mjs        stability + memory per context
  security  security.mjs    context isolation probes
  standards standards.py    WPT tree-construction subset + inventory

Before each phase the CPU is checked (load1 < 0.6, no cargo/rustc);
a dirty phase waits, and a blocked phase is reported as skipped
with its reason instead of crashing the whole run. Combined JSON
summary + a compact table at the end."""
import argparse, datetime, json, os, pathlib, signal, subprocess, sys, time
ROOT = pathlib.Path(__file__).resolve().parents[2]
HERE = ROOT / "tools/benchmark"
PHASES = ["suite", "protocol", "react", "jit", "soak", "security", "standards"]

def cpu_clean():
    load1 = os.getloadavg()[0]
    busy = subprocess.run(["pgrep", "-x", "cargo"], capture_output=True).returncode == 0 or \
           subprocess.run(["pgrep", "-x", "rustc"], capture_output=True).returncode == 0
    return load1 < 0.6 and not busy, load1

def wait_clean(max_wait=1800):
    waited = 0
    while True:
        clean, load1 = cpu_clean()
        if clean: return True, load1
        if waited >= max_wait: return False, load1
        print(f"  cpu dirty (load {load1:.2f}), waiting 30s...")
        time.sleep(30); waited += 30

def run_cmd(cmd, timeout=3600):
    """Run one phase in its own process group; ALWAYS kill the whole
    group afterwards (SIGTERM, then SIGKILL) so no veyra/node child
    survives a finished, failed, timed-out, or interrupted phase."""
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         text=True, cwd=ROOT, start_new_session=True)
    try:
        deadline = time.time() + timeout
        while p.poll() is None:
            if time.time() > deadline:
                raise subprocess.TimeoutExpired(cmd, timeout)
            time.sleep(0.2)
    finally:
        try: os.killpg(p.pid, signal.SIGTERM)
        except (ProcessLookupError, PermissionError): pass
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: pass
        try: os.killpg(p.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError): pass
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: pass
    out, err = p.communicate()
    return subprocess.CompletedProcess(cmd, p.returncode, out, err)

def phase_cmd(name, a, outdir):
    py = sys.executable
    if name == "suite":
        return [py, str(HERE/"run.py"), "--note", a.note, "--out", str(outdir/"suite.json")]
    if name == "protocol":
        return [py, str(HERE/"protocol.py"), "--note", a.note, "--out", str(outdir/"protocol.json")]
    if name == "react":
        return ["node", str(HERE/"react-bench.mjs")]
    if name == "jit":
        if not (a.jit_binary and a.interp_binary):
            return None  # blocked: reported as skipped
        return [py, str(HERE/"jit.py"), "--jit-binary", a.jit_binary,
                "--interp-binary", a.interp_binary, "--note", a.note,
                "--out", str(outdir/"jit.json")]
    if name == "soak":
        return ["node", str(HERE/"soak.mjs"), str(ROOT/"target/release/veyra"),
                str(a.soak_seconds), str(a.soak_contexts)]
    if name == "security":
        return ["node", str(HERE/"security.mjs")]
    if name == "standards":
        return [py, str(HERE/"standards.py"), "--out", str(outdir/"standards.json")]

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--note", default="this-machine baseline only")
    ap.add_argument("--only", default=""); ap.add_argument("--skip", default="")
    ap.add_argument("--jit-binary", default=""); ap.add_argument("--interp-binary", default="")
    ap.add_argument("--soak-seconds", type=int, default=600)
    ap.add_argument("--soak-contexts", type=int, default=8)
    ap.add_argument("--outdir", default="tools/benchmark/all-results")
    ap.add_argument("--no-wait", action="store_true", help="skip CPU cleanliness wait")
    a = ap.parse_args()
    phases = [p for p in PHASES if (not a.only or p in a.only.split(","))
              and p not in a.skip.split(",")]
    outdir = ROOT / a.outdir; outdir.mkdir(parents=True, exist_ok=True)
    summary = {"meta": {"date": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
                        "note": a.note, "phases": phases}, "phases": {}}
    for name in phases:
        print(f"== {name} ==")
        cmd = phase_cmd(name, a, outdir)
        if cmd is None:
            summary["phases"][name] = {"status": "skipped",
                "reason": "needs --jit-binary and --interp-binary"}
            print("  skipped: needs --jit-binary and --interp-binary"); continue
        if not a.no_wait:
            clean, load1 = wait_clean()
            if not clean:
                summary["phases"][name] = {"status": "skipped",
                    "reason": f"cpu dirty after wait (load {load1:.2f})"}
                print("  skipped: cpu dirty"); continue
        t0 = time.time()
        try:
            r = run_cmd(cmd)
            tail = (r.stdout.strip().splitlines() or [""])[-1][:300]
            status = "ok" if r.returncode == 0 else "failed"
            summary["phases"][name] = {"status": status, "exit": r.returncode,
                "seconds": round(time.time() - t0, 1), "last_line": tail,
                "stderr_tail": r.stderr.strip()[-300:]}
            print(f"  {status} in {summary['phases'][name]['seconds']}s: {tail}")
            (outdir / f"{name}.log").write_text(r.stdout + "\n--- stderr ---\n" + r.stderr)
        except Exception as e:
            summary["phases"][name] = {"status": "failed", "reason": str(e)[:300]}
            print(f"  failed: {e}")
    (outdir / "summary.json").write_text(json.dumps(summary, indent=1))
    print("\nphase      status   seconds")
    for name, s in summary["phases"].items():
        print(f"{name:<10} {s['status']:<8} {s.get('seconds','-')}")
    print("wrote", outdir / "summary.json")
if __name__ == "__main__": main()
