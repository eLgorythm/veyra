# M168 EVALUATION — Conditional `X-HTTP-Method*` forbidden rule + cache-hit `redirected === false` (chain item 12)

El picked item 12 on 2026-12-06 09:46 WIB ("Gas item 12 dulu")
over document.write Tier 2. Chain item 12 of 25. Tier 2 stays a separate
follow-up.

## §0. Audit verification (builder, 2026-12-06)

The plan §0 audit was verified against the code before implementing:

- **§0.1 — Part A gap is real.** `cors.rs:176`
  `is_forbidden_header_name` is NAME-ONLY: 21 names + `proxy-` /
  `sec-` prefixes. The three `X-HTTP-Method*` names are NOT in it.
  The 21-name list matches Fetch §2.2.2 step 1 exactly. Confirmed.
- **§0.2 — Three touch points, one predicate.** XHR `setRequestHeader`
  (`xhr_bindings.rs:607`) checked the name-only predicate at set time
  (silently not stored). `strip_forbidden_headers` (`cors.rs:211`,
  name-only `retain`) is called at exactly two send paths:
  `bindings.rs:7283` (fetch) and `xhr_bindings.rs:744` (XHR send).
  Confirmed — the value-aware strip now covers both send paths at
  once, and the set-time check covers the XHR author path.
- **§0.3 — `cors.rs` is JS-GATED** (`mod cors;` under
  `#[cfg(feature = "js")]`, `lib.rs:59-60`). The new predicate and
  its unit tests run in default / realtext / nodefault but NOT in
  the stub battery and NOT in TND — same shape as M167's
  `try_consume` tests. Stub stays 75; TND stays 104/47. Confirmed.
- **§0.4 — Do NOT reuse `header_list`.** `cors.rs:263`
  `header_list` is a NAIVE comma-split (no quote-awareness) for
  ACAO lists. Confirmed — a NEW quote-aware splitter was written.
  BUT the plan's §1 sketch of that splitter is WRONG in two
  details (see §5.1): it does NOT unquote, and it does NOT skip
  empties. The live .bs text (read 2026-12-06, §4) decides both.
- **§0.5 — Part B is already correct on the fresh-hit path.**
  `veyra-net/src/client.rs` (~1041) fresh cache hit returns
  `redirects: hops` with `hops` still empty at that point →
  `redirected=false` via `veyra-engine-api/src/lib.rs:1678`
  (`redirected: !api.redirects.is_empty()`, M152 plumbing).
  Confirmed by code read AND proved by the gate (check 15) and
  by the pre-implementation probe against the M167 binary (§3).
- **§0.6 — Part B 304 path adjudicated.** `client.rs` (~1369)
  304 path also returns `redirects: hops`. The direct
  revalidation sub-case: `hops` is empty (no redirect happened)
  → `redirected === false`, which is what Fetch §4.6 step 12 +
  §5.5 require (a one-entry URL list). Proved by check 17 and
  by the probe (§3). The redirect-then-304 sub-case: the engine
  NEVER revalidates a redirect target (probe, §3), so it cannot
  occur — check 18 is dropped as a documented follow-up (§5.3),
  not faked.
- **§0.7 — Fixture patterns exist.** The M167 gate
  (`puppeteer-bodyused-bidi.mjs`) is the pattern for the
  in-script node server; the cache gate
  (`puppeteer-network-cache-bidi.mjs`) is the pattern for the
  part-B server (it has NO ETag/304 support — the M168 gate
  adds `/reval` itself). The part-A gate uses an
  `/echo-headers` endpoint returning the received request
  headers as JSON (same shape as the cors-fetch gate's).
  Confirmed.

Two plan premises were WRONG — the `get_decode_split` sketch
(§5.1) and the §3 negctl arithmetic (§5.2). Both are live-text /
measured corrections, recorded below; neither changes the
shipped behavior, only what the gate asserts.

## §1. Design as built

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

As the plan §1 sketched, verbatim. Post-edit locations:
`is_forbidden_method` (`cors.rs:209`), `get_decode_split`
(`:228`), `is_forbidden_request_header` (`:275`),
`strip_forbidden_headers` (`:299`).

- `is_forbidden_method`: `CONNECT`, `TRACE`, `TRACK`,
  byte-case-insensitive (Fetch §2.2.1).
- `get_decode_split(value)`: NEW quote-aware splitter — split
  on commas OUTSIDE quoted strings, trim HTTP tab/space at each
  end, and return EVERY item. Two corrections vs the plan's
  sketch (§5.1): items KEEP their quotes (the spec's example is
  `A: "1,2", 3` → « `"1,2"`, `"3"` ») and empty items are KEPT
  (the spec's example is `A: nosniff,` → « `nosniff`, `` »).
  A backslash inside a quoted string escapes the next char
  (Fetch "collect an HTTP quoted string" step 5.5) and the raw
  span — backslash included — is what is returned. Do NOT reuse
  `header_list` (§0.4). For the forbidden predicate the
  empty-item difference is unobservable ("" is never a forbidden
  method); the quote difference IS observable (check 10).
- `strip_forbidden_headers` is value-aware:
  `headers.retain(|(name, value)| !is_forbidden_request_header(name, value))`.
  This single change covers the fetch path (`bindings.rs:7283`)
  and the XHR send path (`xhr_bindings.rs:747`); neither call
  site changed (same signature).
- XHR `setRequestHeader` (`xhr_bindings.rs:610`) switches to the
  new predicate (it has the value). Spec order is preserved: the
  SyntaxError checks above it stay FIRST (an invalid token still
  throws even if the name would also be forbidden). The send-time
  strip stays as defense-in-depth (unreachable for author headers
  now, but harmless).
- `is_forbidden_header_name` STAYS as the steps 1–2 predicate
  (reused inside the new predicate) and keeps its existing tests.
- `Headers` core (`headers.rs`, M166): NOT touched. The
  `request` guard is never constructed yet (item 14 wires it);
  the new `cors.rs` predicate is the single implementation the
  item-14 work will call (follow-up pointer, §5.5).

### Unit tests (+5, `cors.rs` `mod tests`, js-gated)

- `x_http_method_override_trace_is_forbidden` — `TRACE` /
  `trace` / `CONNECT` / `TRACK` forbidden across all three
  names (case-insensitive).
- `x_http_method_override_delete_is_allowed` — `DELETE` /
  `GET` / `FOO` survive (the point of the conditional rule: a
  name-only check would have dropped them).
- `x_http_method_override_mixed_list_is_forbidden` — `GET,
  TRACE` forbidden (any item poisons the whole header);
  `"GET, TRACE"` (quoted comma) NOT forbidden — the comma
  inside the quotes never splits, so the whole quoted string
  is one (non-forbidden) method.
- `x_http_method_override_quoted_trace_is_allowed` — `...:
  "TRACE"` (quoted) NOT forbidden, per the live text (§5.1);
  also pins the splitter itself (`"TRACE"` → [`"TRACE"`],
  `"1,2", 3` → [`"1,2"`, `3`], `nosniff,` →
  [`nosniff`, ``]).
- `x_method_override_track_is_forbidden` — the third name
  `X-Method-Override` is covered too.

`cargo test --offline -p veyra-js --lib cors`: 38 passed, 0
failed (33 pre-existing + 5 new).

### Part B — gate-only, no engine change

Proved FIRST against the M167 binary (§3 probe) before any
code was touched: fresh-hit `redirected === false`, direct
304-revalidation `redirected === false`, redirect
`redirected === true`. No engine change was needed or made.
The one thing the gate cannot prove — redirect-then-304 —
is an engine limitation (redirect targets are never
revalidated), recorded as a follow-up (§5.3).

## §2. Gate construction

New `crates/veyra-bidi/tests/client/puppeteer-xhttp-method-bidi.mjs`
(17 checks, M167 shape: one `veyra both` process, Puppeteer BiDi +
Playwright CDP on the SAME tab, every evaluate total with try/catch
— M157 lesson). In-script node server: main origin with `/blank`
(page), `/echo-headers` (returns received request headers as JSON,
`no-store`), `/final` (200, `cache-control: max-age=60`, body
`v1`), `/redir` (301 → `/final`, `no-store` on the 301 so every
fetch follows a real network redirect), `/reval` (200,
`cache-control: max-age=0`, `ETag: "r1"`; 304 on
`If-None-Match: "r1"`), `/reval-redir` (301 → `/reval` — fixture
for the check-18 follow-up, no check exercises it yet).

Part A — XHR set-time via `/echo-headers` (Node lowercases all
header names; the gate asserts on the lowercase key):

1. `X-HTTP-Method-Override: TRACE` → ABSENT.
2. `X-HTTP-Method-Override: trace` (lowercase) → ABSENT.
3. `X-HTTP-Method-Override: CONNECT` → ABSENT.
4. `X-HTTP-Method-Override: TRACK` → ABSENT.
5. `X-HTTP-Method-Override: DELETE` → PRESENT (exact value).
6. `X-HTTP-Method-Override: GET, TRACE` → ABSENT (one
   forbidden value poisons the whole header).
7. `X-HTTP-Method-Override: FOO` → PRESENT.
8. `X-HTTP-Method: TRACE` → ABSENT (second name).
9. `X-Method-Override: TRACE` → ABSENT (third name).
10. `X-HTTP-Method-Override: "TRACE"` (quoted) → PRESENT —
    LIVE-TEXT CORRECTION of the plan (§5.1): get/decode/split
    keeps the quotes, so the parsed method is `"TRACE"`, not a
    forbidden method. The plan asserted ABSENT.
11. fetch() init `X-HTTP-Method-Override: TRACE` → ABSENT.
12. fetch() init `X-HTTP-Method-Override: DELETE` → PRESENT.
13. Control: XHR `Cookie: x` → ABSENT (old name-only behavior).
14. Control: XHR `X-Custom: 1` → PRESENT.

Part B — cache-hit `redirected` (assert `r.redirected` + body):

15. `fetch('/final')` twice → 2nd served from cache,
    `redirected === false`, body `v1`.
16. `fetch('/redir')` → `redirected === true`, body `v1`.
17. `fetch('/reval')` twice (2nd revalidates → 304) →
    `redirected === false`, body `v1`.

Check 18 (plan §2: `fetch('/reval-redir')` twice → 304 via
redirect → `redirected === true`) is DROPPED: the probe proved
redirect-then-304 cannot occur on this engine (§3, §5.3). The
gate ships with 17 checks and the eval says so. Nothing was
faked to make a check pass.

## §3. Gate results

### Pre-implementation probe (M167 binary, before any code change)

Probe script `probe-reval-redir-bidi.mjs` (deleted after use)
against the M167 binary (`target/debug/veyra`, sha `ecf06777…`):

- `final#1/#2` redirected false, body `v1`; `redir#1`
  redirected true; `reval#1/#2` redirected false, body `v1`;
  `reval-redir#1/#2` redirected true, body `v1`.
- Server counts: hits `/blank` 1, `/final` 2, `/redir` 1,
  `/reval` 4, `/reval-redir` 2; `If-None-Match` seen ONLY on
  `/reval`; `SERVED_304` = 1 (only the direct `reval#2`).

Conclusion: redirect-then-304 does NOT occur — the engine never
sends `If-None-Match` to a redirect target (revalidate headers
are computed once for the original URL and cleared after the
first send; the redirect loop in `client.rs` pushes the hop,
sets `current = target`, clears revalidate, and continues with
no cache re-check). Part B needs NO engine change: checks 15,
16, 17 all pass on the current engine.

### Gate vs the M168 binary — 17/17

`~/workspace/m168-logs/gate-m168.log`:
`{"ok":true,"passed":17,"failed":[]}` — every check green on
BOTH drivers (Puppeteer BiDi + Playwright CDP), first run.
Debug binary sha `92a54598…` (saved as `veyra-debug-m168`).

### Negative control vs the M167 binary — 9/17

`~/workspace/m168-logs/negctl-m168.log`:
`{"ok":false,"passed":9,"failed":["1 … TRACE → ABSENT","2 … trace → ABSENT","3 … CONNECT → ABSENT","4 … TRACK → ABSENT","6 … GET, TRACE → ABSENT","8 … X-HTTP-Method: TRACE → ABSENT","9 … X-Method-Override: TRACE → ABSENT","11 fetch() init … TRACE → ABSENT"]}`
— failing set exactly {1,2,3,4,6,8,9,11}: the three names pass
through unfiltered on M167 (each failing detail shows the
header WAS sent, e.g. `echo x-http-method-override="TRACE"`).
Passing on M167: {5,7,10,12,13,14,15,16,17} — check 10 passes
on M167 because the quoted value is sent by both trees, and
part B passes on M167 because it needs no engine change. The
gate discriminates exactly on the new behavior. (The plan's §3
said "9/17 with the same failing set" — see §5.2 for why the
failing set is NOT the plan's {1,2,3,4,6,8,9,10,11}.)

## §4. Spec pinning — live Fetch Standard text (read 2026-12-06)

Confirmed against live `fetch.spec.whatwg.org` AND the raw
`.bs` source (`raw.githubusercontent.com/whatwg/fetch/main/fetch.bs`,
read 2026-12-06 02:53 UTC):

- §2.2.1 "forbidden method": `CONNECT`, `TRACE`, `TRACK`
  (byte-case-insensitive).
- §2.2.2 "forbidden request-header": steps 1 (21 names), 2
  (`proxy-` / `sec-` prefixes), 3 (conditional `X-HTTP-Method*`
  + "getting, decoding, and splitting value", per-method
  forbidden check), 4 (otherwise false).
- §2.2.2 "get, decode, and split" (header value): isomorphic
  decoding (step 1); then a loop that collects non-`"`/`,`
  code points, then collects an HTTP quoted string WITHOUT
  `extract-value` (so the returned span KEEPS its surrounding
  quotes), trims HTTP tab/space at each end, and appends the
  item — INCLUDING empty ones. The spec's own example table
  pins both halves: `A: "1,2", 3` → « `"1,2"`, `"3"` »
  (quotes kept, comma inside the quotes never splits) and
  `A: nosniff,` → « `nosniff`, `` » (the trailing empty item
  is kept). The "decode" in the algorithm's name is the
  isomorphic decoding of step 1, NOT unquoting.
- §5.1 `Headers` with guard `request` silently ignores
  (name, value) pairs that are forbidden request-headers — the
  SAME predicate, not a name list. (The `request` guard is
  never constructed yet; item 14 wires it — §5.5.)
- §5.5 `redirected` getter: true iff the response URL list
  size > 1.
- §4.6 step 12: "Set response's URL list to a clone of
  httpRequest's URL list" — after the response is determined
  from fresh cache (8.26.2.3), 304 revalidation (11.4), or
  network (11.5). For a direct revalidation the request URL
  list has one entry → `redirected === false` (check 17); for
  a redirect-then-304 it would have two → `true` (check 18,
  untestable on this engine — §5.3).

## §5. Deviations, defects, follow-ups

### §5.1 CORRECTION — plan §1's `get_decode_split` sketch was wrong: no unquoting, no skipping

The plan §1 sketched the splitter as "split on commas OUTSIDE
quoted strings, unquote each item (the spec's 'decode'), trim
HTTP tab/space at each end, skip empties" and its unit test #4
(`...: "TRACE"` (quoted) → forbidden) and gate check 10
(`"TRACE"` → ABSENT) followed from that sketch. The live .bs
text says otherwise, twice over:

1. The "get, decode, and split" algorithm collects an HTTP
   quoted string WITHOUT `extract-value`, so the returned item
   KEEPS its quotes — and the spec's example table shows it:
   `A: "1,2", 3` → « `"1,2"`, `"3"` ». The "decode" is the
   isomorphic decoding of step 1, not unquoting. A quoted
   `"TRACE"` therefore parses to the method `"TRACE"` (with
   quotes), which is NOT a forbidden method — the header is
   SENT.
2. The algorithm appends EVERY item including empty ones:
   `A: nosniff,` → « `nosniff`, `` » and `A: x / x,,,1` →
   « `x / x`, ``, ``, `1` ». (For the forbidden predicate
   this is unobservable — "" is never a forbidden method —
   but the implementation is spec-faithful anyway.)

Resolution (M140/M166 pattern — live text wins over the plan):
the implementation keeps quotes and empties; unit test #4 and
gate check 10 assert PRESENT, not ABSENT. The 2026-12-06
research note did NOT make this error (it never claimed
unquoting) — the error is the plan's alone. Chrome agrees with
the literal reading: a quoted `"TRACE"` is not a bare `TRACE`
token under any comma split that respects quotes.

### §5.2 CORRECTION — plan §3's negctl arithmetic was wrong twice

The plan §3 says dropping check 18 gives "9/17 with the same
failing set" (its failing set being {1,2,3,4,6,8,9,10,11}).
That is wrong on both halves:

1. Its own passing set is {5,7,12,13,14,15,16,17,18} (9
   checks); dropping 18 — a PASSING check — leaves 8 passing
   of 17, i.e. 8/17, not 9/17.
2. Check 10 flips per §5.1 (PRESENT on both trees), so the
   failing set loses check 10 and becomes {1,2,3,4,6,8,9,11}
   (8 checks), while the passing set gains it:
   {5,7,10,12,13,14,15,16,17} (9 checks).

Net: negctl is 9/17, but with a DIFFERENT failing set than the
plan's. The actual run confirms exactly that: 9/17, failing
{1,2,3,4,6,8,9,11} (§3). Counted from the run, never waved
through.

### §5.3 Check 18 dropped — redirect targets are never revalidated (engine limitation, follow-up)

The probe (§3) proved the engine never sends `If-None-Match`
to a redirect target: revalidate headers are computed once for
the original URL and cleared after the first send. So a
redirect-then-304 — the case Fetch §4.6 step 12 would report
as `redirected === true` — cannot occur on this engine, and
no server fixture can produce it without faking the engine's
behavior. The gate ships with 17 checks; the `/reval-redir`
route stays in the gate file as the fixture for this follow-up.
Fixing it means teaching the redirect loop to revalidate the
target (a `client.rs` change with cache semantics to adjudicate
— whether the target's stored response may be revalidated at
all), which is beyond this milestone's scope. NOT a gate gap
to be papered over: the eval records it as a real engine
limitation.

### §5.4 Part B is gate-only — no engine change

Fresh-hit `redirected === false` (check 15), redirect
`redirected === true` (check 16), direct 304-revalidation
`redirected === false` (check 17) all pass on the M167 binary
as well as the M168 binary. The `redirected` plumbing from
M152 (`redirected: !api.redirects.is_empty()`) was already
correct for every case the engine can produce.

### §5.5 Follow-ups (not this milestone)

- **Item 14 wires the `Headers` guard.** `headers.rs`
  `check_mutation` → `SilentSkip` for forbidden names on
  guard `request`/`response` — but the `request` guard is
  never constructed yet. Item 14 (Request/Response
  constructors + statics) wires it, calling the single
  `cors.rs` predicate built here (M166 D3 pointer). Do NOT
  duplicate the predicate into `headers.rs`.
- **Redirect-target revalidation** (§5.3): teach the redirect
  loop to revalidate the target, then re-add check 18.
- **7 pre-existing `veyra-js` warnings** (unused import in
  `events.rs`, unused muts, never-read fields — all in files
  this milestone did not touch) were confirmed present in the
  phase-1 rebuild log and are NOT from this milestone's code.
  Left alone; not this milestone's scope.

## §6. Acceptance tally (builder-measured)

Builder verification driver `~/workspace/m168-logs/run-verification.sh`,
11 phases, all DONE (`builder-verification-tally.txt`). One VM restart
killed the driver mid-regressions (~03:49 UTC); the run resumed from the
first unfinished phase and completed — no clean phase was re-run.

- **Build:** debug + release rebuilds reproduce the saved shas
  exactly (`cors.rs` touched to force a genuine rebuild):
  debug `92a545981783cf1e9b1b3d060f175e077906b5ca3bcba11f41762eaba0180b3a`,
  release `40dec4b398dc3637f4cda614396f8ff83913a387c919a22213de3d226fe4e964`.
- **Gate: 17/17** (both drivers, first run). **Negctl vs M167:
  9/17**, failing exactly {1,2,3,4,6,8,9,11} (§3).
- **Gates-prev:** M153 44/44, M163 13/13, M164 raw 12 + Puppeteer 2,
  M165 10/10, M166 14/14, M167 14/14.
- **Battery:** default **1869**/0, realtext **1889**/0, nodefault
  **1869**/0, stub **75**/0 — all exit 0, zero failures as-run
  (no m12 flake this time); TND exit 101, **104/47**, failed set
  byte-identical to the canonical 47; fuzz **2000/2000**, slowest
  21168 µs (#0); M11 style + geometry ✓✓ (1 passed each).
  Cross-check **5806** = 1869+1889+1869+75+104.
- **Regressions: 235/235.** First run 233/235 with two flakes,
  both adjudicated by isolated re-run (skill rule) and both
  passing clean alone: `cdp-metrics-override.mjs` (the known 5s
  load-event stall flake; rerun exit 0, 5/5) and
  `puppeteer-first-use-bidi.mjs` (nav-cost timing delta 65.5 ms
  under post-battery/restart load vs saving 21.6 ms; rerun
  delta 6.5 ms vs saving 22.7 ms, all 5 sub-checks PASS — a
  timing measurement, not a behavioral regression; the change
  touches header predicates only, nowhere near realm
  creation). Full re-run after the adjudication: 235/235.
- **Raw 17/17, Gate 3 23/23, jscompat 80/0/0 (BiDi) + 80/0/0
  (CDP) + 6/6 (cross-path), zero deferred.**
- **Lib:** veyra-js **326/326** (+5 unit tests); workspace
  `--lib` **969** flake-free (968 as-run + the known m12 flake
  `layout::tests::m12_probe_layouts_stay_out_of_phases`,
  isolated re-run 1/1 ok).
- **Matrix 193 rows / VERIFIED 83** (one new row: the
  conditional `X-HTTP-Method*` rule). **CDP 92/16**, 17 events,
  unchanged.
- **Binaries** saved as `veyra-debug-m168` /
  `veyra-release-m168` in `~/workspace/m168-logs/` (negctl
  baseline for M169).

All plan §5 targets met as corrected by §5.1/§5.2 (gate 17/17,
negctl 9/17 with failing set {1,2,3,4,6,8,9,11}).

## §7. Parent verification

**Verdict: PASS.** Parent independently verified with its own driver
(`~/workspace/m168-logs-v/run-verification.sh`, 11 phases, ALL DONE
2026-12-06 13:41 WIB; tally
`~/workspace/m168-logs-v/parent-verification-tally.txt` — copied from
the driver-written `builder-verification-tally.txt`, same content;
the parent driver copy kept the builder's tally filename, a cosmetic
slip, no re-run needed). A VM restart at 12:47 WIB killed the parent
driver mid-regressions; the `m168-parent-watchdog` tick relaunched
it in the FOREGROUND to completion and woke the parent — the
post-tally wakeup design proven a fourth time (M166, M167 builder,
M167 parent, M168 parent).

### §7.1 Build — both shas reproduced exactly

Touch-forced rebuild (`cors.rs` touched) reproduced BOTH builder
shas EXACTLY: debug
`92a545981783cf1e9b1b3d060f175e077906b5ca3bcba11f41762eaba0180b3a`,
release
`40dec4b398dc3637f4cda614396f8ff83913a387c919a22213de3d226fe4e964`.
Parent's own copies saved as `veyra-debug-m168` /
`veyra-release-m168` in `~/workspace/m168-logs-v/` (negctl baseline
for M169). Debug rebuilds are byte-stable here — confirmed a third
time (M166, M167, M168).

### §7.2 Gate + negctl — verified from the logs

- Gate `puppeteer-xhttp-method-bidi.mjs`: **17/17**, both drivers
  (`gate-m168-verify.log`).
- Negctl vs the M167 binary: **9/17 passed**, failing exactly
  {1,2,3,4,6,8,9,11} (`negctl-m168-verify.log`). The gate
  discriminates exactly on the new behavior: on M167 the three
  names pass through unfiltered; check 10 passes on M167 because
  the quoted value is sent by both trees; part B passes on M167
  because it needs no engine change.
- Gates-prev all green: M153 44/44, M163 13/13, M164 raw 12 +
  Puppeteer 2, M165 10/10, M166 14/14, M167 14/14.

### §7.3 Battery — one known flake, adjudicated

Parent tallies (summed per-crate `test result:` lines, parent's own
counting): default **1869**/0, realtext **1888**/1 as-run,
nodefault **1869**/0, stub **75**/0; TND exit 101, **104/47**,
failed set diffed vs canonical
`~/workspace/m160-logs-v/tnd-expected-failures.txt` = IDENTICAL
(empty diff both ways); fuzz **2000/2000**, 0 panics, slowest
**11869 µs** (#0); M11 style+geometry exit 0. Cross-check
**5806** flake-free (5805 as-run).

The single realtext failure is `text::tests::measurer_counters_add_up`
(panic: "counters sum 8872872ns exceeds wall 5548828ns — counters
double-count", `text.rs:1106`) — a KNOWN flake on the standing
list, isolated re-run **1/1 ok**
(`isolated-measurer-counters.log`), so flake-free realtext is
**1889**. Not an M168 regression: the change touches header
predicates only, nowhere near the text measurer; the failure is a
timing-sensitive counter assertion firing under load.

### §7.4 Suites

Regressions **235/235**; raw **17/17**; Gate 3 **23/23**; jscompat
BiDi **80/0/0**, CDP **80/0/0**, cross-path **6/6**, zero deferred.
Lib: veyra-js **326/326**, workspace `--lib` **969/0** (no m12 flake
in the parent run). Matrix **193 rows / VERIFIED 83** — counted
independently by the parent from `docs/TEST_CAPABILITY_STATE.json`;
the new row is the conditional `X-HTTP-Method*` rule, VERIFIED,
test `puppeteer-xhttp-method-bidi.mjs (17/17)`. CDP **92 methods /
16 domains, 17 events** (unchanged).

### §7.5 Adjudications (parent code-read + live text)

- **§5.1 CONFIRMED — the plan's `get_decode_split` sketch was
  wrong, the shipped code is right.** The parent read the live
  `.bs` text itself (`fetch.bs`, "get, decode, and split" for a
  header value, L1457–L1541, plus the example table L1283–L1448):
  step 1 is isomorphic decoding (the "decode" in the name is
  NOT unquoting); the loop collects a quoted string WITHOUT
  `extract-value`, so the returned item KEEPS its quotes; the
  trim step removes HTTP tab/space at each end; the append step
  appends EVERY item including empty ones (no skip step). The
  examples pin both halves: `A: nosniff,` → « `nosniff`, `` »
  and `A: "1,2", 3` → « `"1,2"`, `"3"` ». The plan's sketch
  ("unquote each item, skip empties") was the PARENT's error —
  owned here; the 2026-12-06 research note did NOT make it (it
  never claimed unquoting). A quoted `"TRACE"` parses to the
  method `"TRACE"`, which is not a forbidden method — gate
  check 10 asserting PRESENT is correct, and the implementation
  (`cors.rs:228`) matches the live text, including the
  backslash-escape handling inside quoted strings. Code-read
  confirms: `is_forbidden_method` (:209), `get_decode_split`
  (:228), `is_forbidden_request_header` (:275), value-aware
  `strip_forbidden_headers` (:299), XHR set-time check
  (`xhr_bindings.rs:610`) AFTER the SyntaxError checks (spec
  order preserved). The 5 new unit tests exist
  (`cors.rs:1088, :1112, :1125, :1149, :1183`).
- **§5.2 CONFIRMED — the plan §3 negctl arithmetic was wrong
  twice, also the parent's error, owned here.** The plan's
  parenthetical ("dropping check 18 gives 9/17 with the same
  failing set") is wrong on both halves: dropping a PASSING
  check (18) from 9 passing of 18 leaves 8 passing of 17, not
  9/17; and check 10 flips per §5.1, moving the failing set
  from {1,2,3,4,6,8,9,10,11} to {1,2,3,4,6,8,9,11} while the
  passing set gains it. The actual negctl run — 9/17, failing
  exactly {1,2,3,4,6,8,9,11} — is correct and was verified by
  the parent from `negctl-m168-verify.log`, not waved through.
- **§5.3 ACCEPTED — check 18 dropped with cause.** The probe
  (§3) proved the engine never sends `If-None-Match` to a
  redirect target (revalidate headers are computed once for the
  original URL and cleared after the first send). A
  redirect-then-304 cannot occur, so no fixture can produce it
  without faking engine behavior. Follow-up (real engine
  limitation): teach the redirect loop to revalidate the
  target, then re-add check 18. The `/reval-redir` route stays
  in the gate file as its fixture.
- **§5.4 ACCEPTED — part B is gate-only.** Checks 15/16/17 pass
  on the M167 binary as well as M168; the M152 `redirected`
  plumbing was already correct for every case the engine can
  produce. No engine change was needed or made for part B.
- **§5.5 follow-ups carried, not built:** item 14 wires the
  `Headers` guard (the single `cors.rs` predicate built here
  is what it will call — do NOT duplicate it into
  `headers.rs`); redirect-target revalidation (§5.3). The 7
  pre-existing `veyra-js` warnings are in untouched files —
  left alone.
- **Process notes:** (a) the builder's eval §§3+6 were filled
  this time — the M167 lesson (brief must require it) worked;
  (b) the builder's report-back carried two widget tokens (one
  the stale M167 choice widget, one unverified) — the parent
  did NOT re-embed either, per the standing rule; (c) the
  parent driver copy kept the builder's tally filename — the
  parent copied the tally to `parent-verification-tally.txt`
  for the record instead of re-running anything.

### §7.6 Verdict

**PASS.** The conditional `X-HTTP-Method*` forbidden rule is
implemented spec-faithfully (live text confirms the shipped
shape, including the quote/empty handling the plan got wrong),
gated 17/17 with a discriminating 9/17 negctl, and the
cache-hit `redirected === false` behavior is proved by gate
with no engine change needed. All battery/suite tallies meet
their targets flake-free. M168 is DONE.
