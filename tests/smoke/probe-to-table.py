#!/usr/bin/env python3
"""Convert the 11-site probe JSON logs into the spec table.

Usage:
    python3 tests/smoke/probe-to-table.py <smoke-cdp.log> <smoke-bidi.log>
    python3 tests/smoke/probe-to-table.py <smoke-cdp.log> <smoke-bidi.log> --out table.md

Each probe log is the stdout of its probe script: one JSON object per site
({site, url, steps: {goto, load, title, body, screenshot}, firstFailure})
plus a trailing api-checklist line, which is ignored here.

Output table columns (per El's spec):
    Website | Driver | Goto | Load | Title | Body | Screenshot | Result

Step cell values: PASS / FAIL / SKIP (skipped=true in the probe JSON).
Result: PASS if every step passed, SKIP if any step was skipped and none
failed, otherwise FAIL. A FAIL whose firstFailure error looks like an
external cause (timeout / DNS / TLS / connection) is marked
"FAIL (external?)" so engine failures are not confused with network
problems — the human still decides, this is only a hint.
"""

import json
import re
import sys
from pathlib import Path

EXTERNAL_RE = re.compile(
    r"timeout|timed out|ENOTFOUND|ECONN|EAI_AGAIN|TLS|certificate|"
    r"net::ERR|DNS|socket hang up|connection (reset|refused|aborted)",
    re.IGNORECASE,
)

def _pin(pkg_rel, dep):
    """Driver version from the client package.json pin (T9-09.1:
    label diturunkan dari pin, bukan hardcode — basi 1.65.0 sejak
    M192 bump 1.66.0)."""
    try:
        pkg = json.loads((Path(__file__).resolve().parents[2] / pkg_rel).read_text())
        return pkg.get("dependencies", {}).get(dep, "?")
    except Exception:
        return "?"


DRIVERS = (
    (f"CDP (Playwright {_pin('crates/veyra-devtools/tests/client/package.json', 'playwright-core')})", "cdp"),
    (f"BiDi (Puppeteer {_pin('crates/veyra-bidi/tests/client/package.json', 'puppeteer-core')})", "bidi"),
)


def load_sites(log_path):
    """Return {site_key: result_dict} from a probe stdout log."""
    sites = {}
    for line in Path(log_path).read_text(errors="replace").splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            obj = json.loads(line)
        except json.JSONDecodeError:
            continue
        if obj.get("kind") == "api-checklist":
            continue
        if "site" in obj and "steps" in obj:
            sites[obj["site"]] = obj
    return sites


def step_status(step):
    if step is None:
        return "SKIP"
    if step.get("skipped"):
        return "SKIP"
    return "PASS" if step.get("ok") else "FAIL"


def main(argv):
    if len(argv) < 3:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    cdp_log, bidi_log = argv[1], argv[2]
    out_path = None
    if "--out" in argv:
        out_path = argv[argv.index("--out") + 1]

    cdp = load_sites(cdp_log)
    bidi = load_sites(bidi_log)
    keys = sorted(set(cdp) | set(bidi))

    rows = []
    counts = {"PASS": 0, "FAIL": 0, "SKIP": 0, "MISSING": 0}
    for key in keys:
        for driver_label, which in DRIVERS:
            res = cdp.get(key) if which == "cdp" else bidi.get(key)
            if res is None:
                rows.append((key, driver_label, "—", "—", "—", "—", "—", "MISSING", ""))
                counts["MISSING"] += 1
                continue
            steps = res.get("steps", {})
            cells = [step_status(steps.get(s)) for s in ("goto", "load", "title", "body", "screenshot")]
            if all(c == "PASS" for c in cells):
                result = "PASS"
            elif any(c == "FAIL" for c in cells):
                ff = res.get("firstFailure") or {}
                err = str(ff.get("error", ""))
                result = "FAIL (external?)" if EXTERNAL_RE.search(err) else "FAIL"
            else:
                result = "SKIP"
            counts["PASS" if result == "PASS" else "FAIL" if result.startswith("FAIL") else "SKIP"] += 1
            err = ""
            ff = res.get("firstFailure") or {}
            if ff:
                err = f"{ff.get('step')}: {str(ff.get('error', ''))[:120]}"
            rows.append((key, driver_label, *cells, result, err))

    lines = [
        "| Website | Driver | Goto | Load | Title | Body | Screenshot | Result |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for r in rows:
        lines.append("| " + " | ".join(str(c) for c in r[:8]) + " |")
    lines.append("")
    lines.append(
        f"Totals: {counts['PASS']} PASS, {counts['FAIL']} FAIL, "
        f"{counts['SKIP']} SKIP, {counts['MISSING']} MISSING "
        f"(of {len(rows)} site × driver rows)."
    )
    lines.append("")
    lines.append("First failures (for FAIL/SKIP rows):")
    for r in rows:
        if r[7] != "PASS" and r[8]:
            lines.append(f"- {r[0]} [{r[1]}]: {r[8]}")
    text = "\n".join(lines) + "\n"

    if out_path:
        Path(out_path).write_text(text)
    print(text, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
