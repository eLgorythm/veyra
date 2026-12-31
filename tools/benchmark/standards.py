#!/usr/bin/env python3
"""Standards scoring (category 10), honest subset: the WPT
tree-construction suite already in the repo (cargo test) plus a
test262 inventory. This is NOT a full WPT/test262 pass rate.
Usage: python3 tools/benchmark/standards.py [--out standards-results.json]"""
import argparse, datetime, json, os, pathlib, re, subprocess
ROOT = pathlib.Path(__file__).resolve().parents[2]
def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default="tools/benchmark/standards-results.json")
    ap.add_argument("--skip-cargo", action="store_true")
    a = ap.parse_args()
    test262 = len(list((ROOT / "tests/test262").rglob("*.js")))
    wpt_dat = len(list((ROOT / "tests/wpt").rglob("*.dat")))
    result = {"test262_files_vendored": test262, "wpt_dat_files_vendored": wpt_dat,
              "wpt_tree_construction": None}
    if not a.skip_cargo:
        env = dict(os.environ, PATH=os.path.expanduser("~/.cargo/bin") + ":" + os.environ["PATH"])
        r = subprocess.run(["cargo", "test", "--offline", "-p", "veyra-engine-api",
                            "--test", "wpt_tree_construction"],
                           capture_output=True, text=True, cwd=ROOT, env=env, timeout=1800)
        m = re.search(r"(\d+) passed; (\d+) failed", r.stdout)
        result["wpt_tree_construction"] = {
            "passed": int(m.group(1)) if m else None,
            "failed": int(m.group(2)) if m else None,
            "exit": r.returncode,
            "reproduce": "cargo test --offline -p veyra-engine-api --test wpt_tree_construction"}
    out = {"meta": {"schema": 1, "date": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
                    "note": "subset only: WPT tree-construction + vendored inventory, not full WPT/test262"},
           "results": result}
    pathlib.Path(ROOT / a.out if not os.path.isabs(a.out) else a.out).write_text(json.dumps(out, indent=1))
    print(json.dumps(result))
if __name__ == "__main__": main()
