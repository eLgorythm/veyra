# encode_fragment Fix Evaluation (M183)

## §1 Background
M174 A1, re-run 7 T-04. El gassed fix 2026-12-10 09:24 WIB.
## §2 Scope
Keep-set to WHATWG fragment set, unit test corrected, twin gate.
## §3 Implementation
`encode_fragment` (`crates/veyra-core/src/url.rs`) now encodes
exactly the WHATWG fragment percent-encode set: C0 controls
(<=0x1F), >0x7E (DEL + non-ASCII UTF-8 bytes), space, `"`, `<`,
`>`, backtick. `#`, `{}|^[]\` pass through. Unit test corrected
(`a#b` stays `a#b`) + new cases (braces/pipe/caret/brackets/
backslash kept, DEL/C0 encoded). Twin gates
`playwright-encode-fragment.mjs` /
`puppeteer-encode-fragment-bidi.mjs` (6 checks: 3 discriminating,
3 nondiscriminating incl. space/quote encoding + non-ASCII).
Hash setter is async — gate waits 200ms after set before read.
## §4 Gate
Gate 6/6 both drivers. Negctl vs M182 binary: 3/6 both —
discriminating 1/3/4 fail, nondiscriminating pass.
## §5 Verification numbers
Driver 11 phases `~/workspace/m183-logs/`, tally
`builder-verification-tally.txt`. Battery 1963/1983/1963/83,
TND 104/47 set identical canonical, fuzz+M11 green, gates-prev
green incl. M182 frameset 14/14 both, raw 17/17, Gate3 23/23,
jscompat green, lib green, matrix 204/93, CDP 92/16. WPT line
empty in tally (nocapture artifact, as M182); battery green.
Regressions pass=300 fail=1: only known timing flake
`puppeteer-first-use-bidi` (median 61.4ms under Testing-chat
contention; isolated rerun ok median 26.9ms,
`first-use-isolated.log`). 300 includes Testing chat's 20-test
scripts landing concurrently. Binaries debug `8614ab71…`,
release `6f32cbb6…`, touch-rebuild reproduced both. VM restart
killed driver mid-battery; resumed by markers.
## §6 Deviations
None in scope. Testing-chat files in working tree left
untouched (their 20 tests + matrix/jscompat edits); parent
separates commits. T-04 pin flips to spec expectation after
this lands (parent notifies Testing).
## §7 Parent verdict — PASS (2026-12-10)

Parent independent verification ~/workspace/m183-logs-v/: both shas
reproduced exactly (debug 8614ab71…, release 6f32cbb6…), gate 6/6
both drivers, negctl 3/6 both vs M182, gates-prev green, battery
1963/1982+1flake/1963/83 (realtext exit 101: known timing flake
m18_microbenchmark_split_sane; builder battery clean 1963/1983),
TND 104/47 set identical, regressions 301/301, raw 17/17, Gate3
23/23, jscompat green, CDP 92/16, matrix 205/99 (lib-phase driver
assertion expected stale 204 rows — adjudicated harness staleness,
not engine). Code read: deny-set matches WHATWG fragment set.
Driver died 3x (watchdog timeout, VM restarts); resumed by markers.
T-04 pin already asserts spec after settle + async-setter pin.
Next pre-picked by El: M184 frameLocator.
