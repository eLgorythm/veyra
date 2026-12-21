#!/usr/bin/env python3
"""Automatic capability gating (TESTING_STRATEGY.md §8).

State file: docs/TEST_CAPABILITY_STATE.json — one entry per matrix feature:
    {"feature": ..., "status": ..., "since": ..., "test": ...,
     "last_run": ..., "last_result": ...}

Transition rule: a feature flips NOT_IMPLEMENTED -> IMPLEMENTED only after
all seven steps in order (audit -> relevant tests -> prerequisites ->
activate -> run -> record -> update matrix + state). A second, separate
transition flips IMPLEMENTED -> VERIFIED, and only with a passing test log
as evidence (never from source alone). This script enforces the last two
steps mechanically:

  --check   Compare the matrix (§1-§7 Status column) against the state file;
            exit 1 and list every disagreement.
  --flip --feature <name> --log <path> --evidence <substring>
            Flip a feature to VERIFIED only if <path> exists and contains
            <substring> (the passing test's evidence, e.g. '"ok": true' for a
            gate script or the battery's final tally line). Refuses otherwise.
            The matrix row must be flipped to VERIFIED by hand as well —
            --check flags any mismatch.
  --init    Seed the state file from the matrix (statuses as audited,
            last_result empty). Run once; afterwards --flip/--check own it.

Never activate a test because a feature name appears in source code.
A PARTIAL feature activates only the tests for actually supported behavior.
"""

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MATRIX = ROOT / "docs" / "TEST_CAPABILITY_MATRIX.md"
STATE = ROOT / "docs" / "TEST_CAPABILITY_STATE.json"


def parse_matrix():
    """Return {feature: status} from the matrix tables."""
    features = {}
    for line in MATRIX.read_text().splitlines():
        if not line.startswith("|") or line.startswith("|---"):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) < 6:
            continue
        name, status = cells[0], cells[5]
        if name in ("Feature", "Domain", "Module", "Method"):
            continue
        if status in ("IMPLEMENTED", "PARTIAL", "NOT_IMPLEMENTED", "BLOCKED", "VERIFIED"):
            # First occurrence wins (a feature named twice keeps its audit row).
            features.setdefault(name, status)
    return features


def load_state():
    if not STATE.exists():
        return {}
    return {e["feature"]: e for e in json.loads(STATE.read_text())}


def save_state(entries):
    STATE.write_text(json.dumps(entries, indent=2, sort_keys=True) + "\n")


def cmd_init(_args):
    matrix = parse_matrix()
    entries = [
        {
            "feature": name,
            "status": status,
            "since": "",
            "test": "",
            "last_run": "",
            "last_result": "",
        }
        for name, status in sorted(matrix.items())
    ]
    save_state(entries)
    print(f"seeded {len(entries)} features into {STATE}")
    return 0


def _norm(name):
    """Backtick-insensitive feature name (T9-09.4: kelas kambuh
    re-run 7 + 9 — matrix menulis `fetch()`, state fetch())."""
    return name.replace("`", "").strip()


def cmd_check(_args):
    matrix = parse_matrix()
    state = load_state()
    # Normalized lookup: a name differing only by backticks is the
    # same feature, not MISSING+STALE.
    state_norm = {_norm(n): e for n, e in state.items()}
    matrix_norm = {_norm(n) for n in matrix}
    problems = []
    for name, status in sorted(matrix.items()):
        entry = state.get(name) or state_norm.get(_norm(name))
        if entry is None:
            problems.append(f"MISSING in state file: {name} (matrix: {status})")
        elif entry.get("status") != status:
            problems.append(
                f"MISMATCH: {name} — matrix {status}, state {entry.get('status')}"
            )
    for name in sorted(state):
        if name not in matrix and _norm(name) not in matrix_norm:
            problems.append(f"STALE in state file (not in matrix): {name}")
    if problems:
        print(f"{len(problems)} problem(s):", file=sys.stderr)
        for p in problems:
            print(f"  - {p}", file=sys.stderr)
        return 1
    print(f"OK: {len(matrix)} features agree between matrix and state file.")
    return 0


def cmd_flip(args):
    state = load_state()
    entry = state.get(args.feature)
    if entry is None:
        print(f"REFUSED: no such feature in state file: {args.feature}", file=sys.stderr)
        return 1
    if entry.get("status") == "VERIFIED":
        print(f"REFUSED: {args.feature} is already VERIFIED", file=sys.stderr)
        return 1
    if entry.get("status") not in ("IMPLEMENTED", "PARTIAL"):
        print(
            f"REFUSED: {args.feature} is {entry.get('status')} — only "
            "IMPLEMENTED/PARTIAL features flip to VERIFIED (a "
            "NOT_IMPLEMENTED feature must be audited and implemented first).",
            file=sys.stderr,
        )
        return 1
    log = Path(args.log)
    if not log.exists():
        print(f"REFUSED: log file does not exist: {log}", file=sys.stderr)
        return 1
    text = log.read_text(errors="replace")
    if args.evidence not in text:
        print(
            f"REFUSED: evidence {args.evidence!r} not found in {log} — "
            "no passing test, no flip.",
            file=sys.stderr,
        )
        return 1
    entry["status"] = "VERIFIED"
    entry["last_run"] = str(log)
    entry["last_result"] = "PASS"
    save_state(list(state.values()))
    print(f"FLIPPED: {args.feature} -> VERIFIED (evidence in {log})")
    print("NOTE: also update the matrix row's Status column by hand — the")
    print("      script does not edit docs; --check will flag the mismatch.")
    return 0


def main(argv):
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("init", help="seed the state file from the matrix")
    sub.add_parser("check", help="matrix vs state file consistency")
    pf = sub.add_parser("flip", help="flip a feature to IMPLEMENTED with evidence")
    pf.add_argument("--feature", required=True)
    pf.add_argument("--log", required=True)
    pf.add_argument("--evidence", required=True)
    args = p.parse_args(argv)
    return {"init": cmd_init, "check": cmd_check, "flip": cmd_flip}[args.cmd](args)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
