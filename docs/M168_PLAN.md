# M168 PLAN — Conditional `X-HTTP-Method*` forbidden rule + cache-hit `redirected === false` (chain item 12)

El picked item 12 on 2026-12-06 09:46 WIB ("Gas item 12 dulu") over
document.write Tier 2. Chain item 12 of 25. Tier 2 stays a separate
follow-up. Daily research 2026-12-06 already verified the live Fetch
Standard text for BOTH halves — this plan builds on that research
(note: `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-12-06-item12-fetch-spec.md`);
the builder CONFIRMS the cited text against the live standard before
implementing (live text wins over the research note on any
contradiction, M140/M166 pattern). Do NOT re-derive the spec from
scratch; do NOT start from assumptions.

Eval doc: `docs/ITEM12_EVALUATION.md` (§§0–6 builder, §7 parent).

## §0. Audit verification (parent, 2026-12-06)

- **§0.1 — Part A gap is real.** `crates/veyra-js/src/cors.rs:176`
  `is_forbidden_header_name` is NAME-ONLY: 21 names + `proxy-` /
  `sec-` prefixes. The three `X-HTTP-Method*` names are NOT in it.
  The 21-name list matches Fetch §2.2.2 step 1 exactly (counted
  one by one against the research note). Confirmed.
- **§0.2 — Three touch points, one predicate.** XHR `setRequestHeader`
  (`xhr_bindings.rs:607`) checks the name-only predicate at set time
  (silently not stored). `strip_forbidden_headers` (`cors.rs:211`,
  name-only `retain`) is called at exactly two send paths:
  `bindings.rs:7283` (fetch) and `xhr_bindings.rs:744` (XHR send).
  Updating `strip_forbidden_headers` to the new (name, value)
  predicate covers both send paths at once; updating the set-time
  check covers the XHR author path. Confirmed.
- **§0.3 — `cors.rs` is JS-GATED** (`mod cors;` under
  `#[cfg(feature = "js")]`, `lib.rs:59-60`). The new predicate and
  its unit tests run in default / realtext / nodefault but NOT in
  the stub battery and NOT in TND — same shape as M167's
  `try_consume` tests. Stub stays 75; TND stays 104/47. Confirmed.
- **§0.4 — Do NOT reuse `header_list`.** `cors.rs:263`
  `header_list` is a NAIVE comma-split (no quote-awareness) for
  ACAO lists. The spec's "get, decode, and split" is
  quoted-string-aware. The builder writes a NEW quote-aware
  splitter (split on commas outside quoted strings; trim HTTP
  tab/space at each end; an empty item is skipped). Confirmed.
- **§0.5 — Part B is already correct on the fresh-hit path.**
  `veyra-net/src/client.rs` (~1041) fresh cache hit returns
  `redirects: hops` with `hops` still empty at that point →
  `redirected=false` via `veyra-engine-api/src/lib.rs:1678`
  (`redirected: !api.redirects.is_empty()`, M152 plumbing).
  The cache only stores 2xx under the FINAL URL. Confirmed by
  code read; the gate must PROVE it, not assume it.
- **§0.6 — Part B 304 path is the open adjudication.**
  `client.rs` (~1369) 304 path also returns `redirects: hops` —
  `hops` CAN be non-empty if the revalidation request itself was
  redirected. Per Fetch §4.6 step 12 the response URL list is a
  clone of httpRequest's URL list (which includes the validation
  hop), so `true` there looks spec-consistent — but the builder
  must adjudicate this EXPLICITLY against live text and pin BOTH
  sub-cases in the gate (§3 checks 17–18), never claim one
  direction from the research note alone. Confirmed as the one
  open question.
- **§0.7 — Fixture patterns exist.** `puppeteer-network-cache-bidi.mjs`
  serves `max-age=60` resources (its server is the pattern for the
  part-B gate). The M167 gate (`puppeteer-bodyused-bidi.mjs`) is
  the pattern for the in-script node server (main origin + cross
  origin, `no-store` fixtures). The part-A gate needs an
  `/echo-headers`-style endpoint returning the received request
  headers as JSON (same shape as the cors-fetch gate's
  `/echo-headers`). Check whether the cache gate's server already
  serves ETag/304; add an endpoint if it does not. Confirmed.

## §1. Design as built (target)

### Part A — one new predicate in `cors.rs`

```rust
// Fetch §2.2.2: forbidden request-header is a predicate over the
// (name, value) PAIR, not the name alone.
pub fn is_forbidden_request_header(name: &str, value: &str) -> bool {
    if is_forbidden_header_name(name) { return true; } // steps 1-2
    // Step 3 (conditional): X-HTTP-Method* names only.
    let lower = name.to_ascii_lowercase();
    if lower == "x-http-method"
        || lower == "x-http-method-override"
        || lower == "x-method-override"
    {
        for method in get_decode_split(value) {
            if is_forbidden_method(&method) { return true; }
        }
    }
    false
}
```

- `is_forbidden_method`: `CONNECT`, `TRACE`, `TRACK`,
  byte-case-insensitive (Fetch §2.2.1).
- `get_decode_split(value)`: NEW quote-aware splitter — split on
  commas OUTSIDE quoted strings, unquote each item (the spec's
  "decode"), trim HTTP tab/space at each end, skip empties.
  Do NOT reuse `header_list` (§0.4).
- `strip_forbidden_headers` becomes value-aware:
  `headers.retain(|(name, value)| !is_forbidden_request_header(name, value))`.
  This single change covers the fetch path (`bindings.rs:7283`)
  and the XHR send path (`xhr_bindings.rs:744`).
- XHR `setRequestHeader` (`xhr_bindings.rs:607`) switches to the
  new predicate (it has the value). Spec order is preserved: the
  SyntaxError checks above it stay FIRST (an invalid token still
  throws even if the name would also be forbidden).
- `is_forbidden_header_name` STAYS as the steps 1–2 predicate
  (reused inside the new predicate) and keeps its existing tests.
- `Headers` core (`headers.rs`, M166): `check_mutation` →
  `SilentSkip` for forbidden names on guard `request`/`response`
  — but the `request` guard is never constructed yet (item 14
  wires it). Do NOT duplicate the predicate into `headers.rs`;
  the new `cors.rs` predicate is the single implementation the
  item-14 work will call. Record this as a §5 follow-up pointer,
  do not build it now.
- Unit tests (+5, `cors.rs` `mod tests`, js-gated):
  `X-HTTP-Method-Override: TRACE` → forbidden;
  `...: DELETE` → not forbidden;
  `...: GET, TRACE` → forbidden;
  `...: "TRACE"` (quoted) → forbidden;
  `X-Method-Override: TRACK` → forbidden.
  (Name-only behavior is already pinned by the existing tests.)

### Part B — gate-first, fix only if the gate proves a bug

- NO engine change is expected. The builder writes the proving
  gate (§3 checks 15–18) FIRST and runs it against the CURRENT
  engine before touching any code: if all four pass on the
  current engine, part B is gate-only (recorded as such in the
  eval §5). If any fails, the builder adjudicates against live
  §4.6 step 12 text and fixes the smallest thing that makes the
  gate true — never a redesign.
- The 304 sub-cases (§0.6) are adjudicated explicitly in the eval
  §4/§5 with the live-text quote, not assumed from this plan.

## §2. Gate construction

New `crates/veyra-bidi/tests/client/puppeteer-xhttp-method-bidi.mjs`
(18 checks, M167 shape: one `veyra both` process, Puppeteer BiDi +
Playwright CDP on the same tab, every evaluate total with try/catch
— M157 lesson). In-script node server (M167 pattern): main origin
with `/blank` (page), `/echo-headers` (returns received request
headers as JSON), `/final` (200, `cache-control: max-age=60`,
body `v1`), `/redir` (301 → `/final`), `/reval` (200,
`cache-control: max-age=0`, `ETag: "r1"`; returns 304 on
`If-None-Match: "r1"`), `/reval-redir` (301 → `/reval`).
All Part-A responses `cache-control: no-store`.

Part A — XHR set-time (assert via `/echo-headers`):
1. `X-HTTP-Method-Override: TRACE` → header ABSENT.
2. `X-HTTP-Method-Override: trace` (lowercase) → ABSENT.
3. `X-HTTP-Method-Override: CONNECT` → ABSENT.
4. `X-HTTP-Method-Override: TRACK` → ABSENT.
5. `X-HTTP-Method-Override: DELETE` → PRESENT.
6. `X-HTTP-Method-Override: GET, TRACE` → ABSENT (one
   forbidden value poisons the whole header).
7. `X-HTTP-Method-Override: FOO` → PRESENT.
8. `X-HTTP-Method: TRACE` → ABSENT (second name).
9. `X-Method-Override: TRACE` → ABSENT (third name).
10. `X-HTTP-Method-Override: "TRACE"` (quoted) → ABSENT.
11. fetch() init `X-HTTP-Method-Override: TRACE` → ABSENT.
12. fetch() init `X-HTTP-Method-Override: DELETE` → PRESENT.
13. Control: XHR `Cookie: x` → ABSENT (old name-only behavior).
14. Control: XHR `X-Custom: 1` → PRESENT.

Part B — cache-hit `redirected` (assert `r.redirected` + body):
15. `fetch('/final')` twice → 2nd served from cache,
    `redirected === false`, body `v1`.
16. `fetch('/redir')` → `redirected === true` (network path,
    M152 behavior pinned).
17. `fetch('/reval')` twice (2nd revalidates → 304) →
    `redirected === false` (adjudicate per §0.6; assert the
    adjudicated value, and record the live-text quote in eval §4).
18. `fetch('/reval-redir')` twice (2nd revalidates via redirect
    → 304) → `redirected === true` per §4.6 step 12 (validation
    hop is in httpRequest's URL list). If the fixture cannot
    produce redirect-then-304, the builder records check 18 as a
    documented follow-up in eval §5 instead of faking it — the
    gate ships with 17 checks and the eval says so. Never fake
    a server behavior to make a check pass.

## §3. Negative control

Run the gate against the M167 binary
(`~/workspace/m167-logs/veyra-debug-m167`): expected **9/18** —
checks 1, 2, 3, 4, 6, 8, 9, 10, 11 FAIL (the three names pass
through unfiltered on M167) and checks 5, 7, 12, 13, 14, 15, 16,
17, 18 PASS (they do not depend on the new behavior; part B is
already correct). If the count OR the identity of the failing
set differs, INVESTIGATE — never wave it through. (If check 18
is dropped per §2, the expectation becomes 9/17 with the same
failing set.)

## §4. Spec pinning — live Fetch Standard text

The builder CONFIRMS each quote below against live
`fetch.spec.whatwg.org` before implementing (the 2026-12-06
research already read it; confirm, don't re-derive):

- §2.2.2 "forbidden request-header": steps 1 (21 names), 2
  (`proxy-` / `sec-` prefixes), 3 (conditional `X-HTTP-Method*`
  + "get, decode, and split"), 4 (otherwise not forbidden).
- §2.2.1 "forbidden method": `CONNECT`, `TRACE`, `TRACK`.
- §5.1 `Headers` with guard `request` silently ignores
  (name, value) pairs that are forbidden request-headers — the
  SAME predicate, not a name list.
- §5.5 `redirected` getter: true iff the response URL list size
  > 1.
- §4.6 step 12: "Set response's URL list to a clone of
  httpRequest's URL list" — after the response is determined
  from fresh cache (8.26.2.3), 304 revalidation (11.4), or
  network (11.5).

## §5. Acceptance tally (targets)

- Gate 18/18 (or 17/17 if check 18 is dropped per §2);
  negctl 9/18 (or 9/17) vs the M167 binary.
- Gates-prev: M153 44/44, M163 13/13, M164 raw 12 + Puppeteer 2,
  M165 10/10, M166 14/14, M167 14/14.
- Battery: default **1869**/0, realtext **1889**/0, nodefault
  **1869**/0, stub **75**/0 (unchanged — js-gated tests don't run
  there); TND exit 101, **104/47** (unchanged — the new tests are
  js-gated and don't exist in the TND build; the failed set must
  equal the canonical 47 exactly). Fuzz 2000/2000. M11 ✓✓.
  Cross-check **5806** = 1869+1889+1869+75+104.
- Regressions **235/235** (234 + the new gate), raw 17/17,
  Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, zero deferred.
- Lib: veyra-js **326/326** (+5 unit tests), workspace `--lib`
  **969**/0. Matrix **193 rows / VERIFIED 83** (one new row: the
  conditional `X-HTTP-Method*` rule). CDP 92/16 unchanged.
- Binaries saved as `veyra-debug-m168` / `veyra-release-m168`
  in the builder log dir (negctl baseline for M169).

## §6. Verification driver (builder)

Copy the driver set from `~/workspace/m167-logs-v/` (the parent's
freshest verified set) into `~/workspace/m168-logs/`, update `L=`
in EVERY driver, diff before the first run. Adapt
`run-verification.sh`: gate file + 18 (or 17) checks, negctl vs
the M167 binary expecting 9/18 (or 9/17), gates-prev + M167
14/14, regressions 235, lib 326/969, matrix 193/83, battery
targets §5. Phase 1 rebuild must reproduce the saved shas
exactly (touch `cors.rs` to force a genuine rebuild — M166
lesson). Save both binaries. 11 phases, resumable by
`phase-*.done` markers; never run two suites at once; logs
outside /tmp. The builder's watchdog cron is the builder's own
responsibility (M167 pattern: one watchdog owning ALL phases
through the tally; tick runs the driver in the FOREGROUND only,
never background-launch).
