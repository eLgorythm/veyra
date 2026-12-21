#!/usr/bin/env python3
"""Driver-staleness check (re-run 8 T8-12).

Run BEFORE the first suite of a milestone/testing run, against
the copied driver log dir:

    python3 tests/smoke/check-driver-staleness.py ~/workspace/m{n}-logs-v

Checks (lessons M80/M165 + re-run 8 phase 2 recount staleness):
1. Every run-*.sh in the dir has L= pointing at THIS dir
   (a copied driver with the previous milestone's L= silently
   overwrites the old logs).
2. Every run-*.sh carries a sha-abort guard for the binary
   (command, not comment).
3. No driver/recount script hardcodes a source line region
   (e.g. lines=1554-6333) — regions must be derived from a
   source anchor; hardcoded regions go stale as server.rs grows.
Exit 0 = clean; 1 = stale items listed.
"""
import pathlib
import re
import sys

def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    logdir = pathlib.Path(sys.argv[1]).expanduser().resolve()
    if not logdir.is_dir():
        print(f"STALE-CHECK: not a directory: {logdir}")
        return 1
    problems = []
    drivers = sorted(logdir.glob("run-*.sh"))
    if not drivers:
        problems.append(f"no run-*.sh drivers in {logdir}")
    for d in drivers:
        text = d.read_text(errors="replace")
        for m in re.finditer(r"^L=(\S+)", text, re.M):
            target = pathlib.Path(m.group(1)).expanduser().resolve()
            if target != logdir:
                problems.append(f"{d.name}: L={m.group(1)} != {logdir}")
        if "sha256sum" not in text or "abort" not in text:
            problems.append(f"{d.name}: no sha-abort guard (sha256sum + abort)")
    for script in sorted(list(logdir.glob("*.sh")) + list(logdir.glob("*.py"))):
        text = script.read_text(errors="replace")
        for m in re.finditer(r"(?:lines?|region)[^\n]{0,20}?(\d{3,})-(\d{3,})", text):
            problems.append(
                f"{script.name}: hardcoded source line region {m.group(1)}-{m.group(2)}"
                " — derive from anchor instead"
            )
    if problems:
        for p in problems:
            print(f"STALE: {p}")
        print(f"STALE-CHECK: FAIL ({len(problems)} problem(s)) in {logdir}")
        return 1
    print(f"STALE-CHECK: OK ({len(drivers)} drivers, L= + sha-abort + no hardcoded regions) in {logdir}")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
