# M124 — `URL.href` (and `toString`) drop the fragment (2026-11-22)

## §0. Summary

Testing #3 (JS compat, Finding F3) proved a WHATWG URL violation:
`new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href` returned
`https://example.com:8080/p/a/th?q=1&r=2` — no `#frag` — while `.hash`
correctly returned `#frag`. Root cause: the four JS-visible URL
serialization points in `crates/veyra-js/src/bindings.rs` returned
`VeyraUrl::to_display()`, the fetch-safe form (M100), which deliberately
excludes the fragment. The fix is the same one-token change at all
four points — `to_display()` → `to_href()` — plus one new engine test
and two new permanent driver gates (BiDi + CDP). No fetch, cache,
hook, or origin-comparison site changed: the fragment still never
reaches the wire.

## §1. Problem + evidence (from the plan; audit + testing-side parent)

- Finding F3 (`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`, §I/F):
  BiDi and CDP both `68 passed / 4 failed / 8 deferred` with F3
  failing identically. Repro: `new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href === 'https://example.com:8080/p/a/th?q=1&r=2#frag'` is FALSE on both paths (actual: no `#frag`).
- The JS compat scripts already encode the fixed expectation: the
  composite URL check (`jscompat-bidi.mjs:290-291`) accepts either
  form today (pre-fix tolerance), and the strict `hrefFrag` check
  (:293-295) is the failing one. After this fix both branches take
  the `#frag` form (parent cross-check, not a gate).

## §2. Design (as built)

All in `crates/veyra-js/src/bindings.rs`. `to_display()` →
`to_href()` at exactly the four JS-visible serialization points:

| # | Location | Line | Change |
|---|---|---|---|
| 1 | `URL.prototype.href` getter, `build_url_proto` | :4319 | `this_url(this)?.borrow().to_display()` → `.to_href()` |
| 2 | `URL.prototype.toString`, same proto | :4402 | same one-token change |
| 3 | `HTMLAnchorElement.href` getter | :2387 | `url.to_display()` → `url.to_href()` |
| 4 | `HTMLImageElement.src` getter | :2291 | `url.to_display()` → `url.to_href()` |

`VeyraUrl::to_href()` itself is unchanged (already unit-tested:
`url.rs:398, 418, 423` — fragment, empty fragment, multi-`#`).

### §2.1 Spec citations (verified from the live standards, 2026-11-22)

- **URL Standard §4.5 ("URL serializing")**: the URL serializer
  takes a URL with optional `exclude fragment` (default false);
  step 7: "If *exclude fragment* is false and *url*'s fragment is
  non-null, then append U+0023 (#), followed by *url*'s fragment,
  to *output*." An empty fragment is non-null, so it serializes as
  a bare `#`. (https://url.spec.whatwg.org/, §4.5.)
- **`URL.prototype.href`** — URL Standard §6.1: "The *`href`*
  getter steps ... are to return the serialization of *this*'s
  URL." Combined with §4.5 step 7, `href` includes `#fragment`.
- **`URL.prototype.toString()`** — URL Standard §6.1 IDL:
  `stringifier attribute USVString href;` — `toString()` returns
  the same serialization as the `href` getter (Web IDL stringifier
  semantics).
- **`HTMLAnchorElement.href`** — HTML Standard §4.6.4
  (`HTMLHyperlinkElementUtils`): "The *`href`* getter steps are:
  1. Reinitialize url. 2. Let *url* be this's url. 3. If *url* is
  null and this has no `href` content attribute, return the empty
  string. 4. Otherwise, if *url* is null, return this's `href`
  content attribute's value. 5. Return *url*, serialized." — and
  the mixin declares `stringifier attribute USVString href`.
  (https://html.spec.whatwg.org/multipage/links.html, §4.6.4.)
- **`HTMLImageElement.src`** — HTML Standard §4.8.3: the IDL
  declares `[CEReactions, ReflectURL] attribute USVString src;`.
  `ReflectURL` is the HTML §2.6.1 rule for a USVString IDL
  attribute treated as a URL: the getter returns the result of
  "encoding-parsing-and-serializing a URL" given the content
  attribute value, relative to the element's node document —
  i.e. the URL serialization, fragment included (§4.5 step 7).
  (https://html.spec.whatwg.org/multipage/embedded-content.html,
  §4.8.3; §2.6.1.)

### §2.2 `to_display()` caller verdicts (all 8 in `bindings.rs`, grepped)

| Line | Site | Verdict |
|---|---|---|
| 2263 | `img_src_url` — feeds the image FETCH path | UNTOUCHED — fetch-safe form required |
| 2291 | `HTMLImageElement.src` getter | CHANGED (one of the four) |
| 2387 | `HTMLAnchorElement.href` getter | CHANGED (one of the four) |
| 4319 | `URL.prototype.href` getter | CHANGED (one of the four) |
| 4402 | `URL.prototype.toString` | CHANGED (one of the four) |
| 4783 | `fetch_binding` — a `URL` object input is stringified for the fetch | UNTOUCHED — wire form |
| 4897 | interception hook call (abort-signal path) | UNTOUCHED — wire form |
| 4948 | interception hook call (normal path) | UNTOUCHED — wire form |
| 5322 | `history.pushState`/`replaceState` — origin comparison | UNTOUCHED — origin must ignore the fragment |

### §2.3 Internal-reader check (§3.1 of the plan — proven, not assumed)

- Anchor `href`: every Rust reader reads the raw `href`
  ATTRIBUTE directly, never the JS IDL getter — anchor-click
  navigation reads `attr(&anchor, "href")` + `resolve_href`
  (`crates/veyra-js/src/form.rs:731-737`, M67 `NavigateAction`
  drain); `bindings.rs:762` checks only attribute presence
  (`is_focusable`); `veyra-style/src/computed.rs:179` and
  `veyra-resource/src/loader.rs:1269` (stylesheet links) read the
  attribute. No Rust code invokes the `get href` native fn.
- Img `src`: the fetch path uses `img_src_url` (attribute +
  `to_display()`, :2256; used at :2312/:2326/:2345 for
  `complete`/`naturalWidth`/`naturalHeight`); the loader reads
  the attribute directly (`loader.rs:1272, 1291, 1313`); script
  `src` reads the attribute (`executor.rs:118, 226`).
- Location getters: verified — the `href` getter returns the raw
  `document_url` string (engine-minted href form, fragment
  included), NOT a `to_href()` call in `bindings.rs` (the plan's
  "already `to_href()`" is shorthand for "already the href
  form"); untouched. Note: the only production `to_href()` caller
  in the tree is `veyra-net/src/redirect.rs:155` (a test).

### §2.4 Non-goals (kept)

- `location.href` SETTER (F4 — M125, separate milestone).
- Anchor/img navigation behavior, `URLSearchParams`, `URL`
  setters (`hash` setter is a separate question, NOT this
  milestone).
- Any of the other findings (M125–M130).

## §3. Implementation

- Four one-token edits in `crates/veyra-js/src/bindings.rs`
  (:2291, :2387, :4319, :4402). No other source file changed
  except the engine test and the two gate scripts (below).
- Engine test (trivial seam exists — the plan §3.3 condition is
  met): one test `url_href_keeps_fragment` appended to
  `crates/veyra-js/tests/readystate_anchor.rs` (the file that
  already tests anchor `href` serialization, M80), using its
  `BoaRuntime` + `eval` harness. It asserts all four getters plus
  no-fragment-unchanged, empty-fragment-keeps-bare-`#` (URL and
  anchor), and that `.hash` is unchanged. HTML fixture extended
  with `#frag` / `#emptyfrag` anchors and an `#imgfrag` img.
  `cargo test -p veyra-js --test readystate_anchor`: **11/11**
  (10 existing + 1 new). The test runs in the default, realtext,
  and nodefault battery phases (`js` feature on there — proven by
  the `fetch_companions` tests running in all three M123 parent
  logs); it does NOT run in stub/TND (`js` off), so the predicted
  battery delta is +1/phase in default/realtext/nodefault only
  (cross-check +3).

## §4. Gates

### §4.1 Gate 1 — URL serialization, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-url-href-bidi.mjs`
  (BiDi, `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-url-href.mjs`
  (CDP, `playwright-*.mjs` glob). Local loopback fixture only
  (Node `http` server; the `<img>` src is a loopback `/p.png#frag`
  so the image fetch never leaves the machine; the `new URL()` /
  `<a>` checks use the exact F3 repro URL — constructing a URL
  never fetches). Both scripts assert the plan §4.1 checks 1–6
  (9 assertions each: href, toString, anchor href, img src,
  no-fragment unchanged, URL empty-fragment, anchor
  empty-fragment, navigate-to-`#frag`-URL, fetch-to-`#frag`-URL).
- Fixed tree: BiDi **9/9 PASS, exit 0**; CDP **9/9 PASS, exit 0**.
  Logs: `gate-bidi.log`, `gate-cdp.log`.
- Negative control (unmodified tree — the four lines reverted to
  `to_display()`, debug rebuilt, scripts run, fix restored;
  diff verified exactly 4 lines reverted): both scripts **exit 1,
  3/9 pass**. The 6 failures are exactly the fragment-dependent
  checks (`url-href-fragment` detail:
  `https://example.com:8080/p/a/th?q=1&r=2` — the F3 repro,
  verbatim; `img-src-fragment` detail: loopback `/p.png` with no
  `#frag`). The 3 passes are the fragment-independent checks
  (no-fragment unchanged, navigate, fetch). Logs:
  `gate-negative-bidi.log`, `gate-negative-cdp.log`,
  `build-debug-negative.log`.

### §4.2 Gate 2 — full verification suite (builder's own runs)

- Builds: debug exit 0, release exit 0; warnings = exactly the
  3 pre-existing (`bindings.rs:893/914`, `observer.rs:215`) —
  zero new. Logs: `build-debug.log`, `build-release.log`.
- Battery: **1569/1589/1569/52, TND 73/47, fuzz 2000/2000, M11 ✓✓,
  cross-check 4852/47** — exactly the predicted delta (+1/phase in
  default/realtext/nodefault, +3 cross-check). As-run realtext was
  1588/1; the one failure is the KNOWN flake
  `m12_probe_layouts_stay_out_of_phases`, isolated re-run 1/1 in
  0.01 s → effective 1589/0. Fuzz slowest 14,703 µs (#0).
- Regressions: **140/141 as-run → 141/141 effective**. Only
  `playwright-wikipedia.mjs` failed (DEBUG binary, 10 s timeout);
  proof = copy inside client dir with `10_000`→`30_000` + release
  binary, diff-verified (8 changed lines), run TWICE: exit 0 both,
  goto 10,711 ms / 10,631 ms, bodyChars 146,789 / 146,788 —
  Wikipedia goto tonight is >10 s (external), and the 146,788
  bodyChars is stable across both runs (live article drift vs the
  M123 146,727, not an engine change). Both new M124 gates 9/9
  inside regressions. Logs: `wiki-flake-proof.log`,
  `wiki-flake-proof2.log`.
- Raw: **14/14**. Gate 3: **23/23**.
- Modern probes: **11/11 both** (BiDi and CDP).
- Old probe: **3/3 as-run** (example 358 ms, HN 786 ms, wiki goto
  9,528 ms, innerText 109,512, textContent 146,788).

## §5. Risks (as built)

- **Fragment leaking into a fetch URL:** bounded by §2.2 — every
  fetch/cache/hook site keeps `to_display()`; gate check 6
  (navigate + fetch to a `#frag` URL) plus the full battery/probes
  cover it. If any fetch regresses, the milestone is RED.
- **Anchor/img getters feeding navigation internally:** disproven
  by the §2.3 grep — both getters are JS-visible only.
- **`toString` vs `href` drift:** impossible by construction —
  both call the same `to_href()` on the same `VeyraUrl`.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§131**, ARCHITECTURE **§3.127**.
Eval doc: `docs/URL_HREF_FRAGMENT_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m124-logs/`;
parent logs `~/workspace/m124-logs-v/`. Suite: regressions
139 → **141** (the two new gate scripts).

## §7. Parent verification (2026-11-22, own runs — verdict: DONE and verified)

### §7.1 Code reads

- The four changed lines are exactly as claimed: `bindings.rs:2291`
  (img `src`), `:2387` (anchor `href`), `:4319` (`URL.prototype.href`),
  `:4402` (`URL.prototype.toString`) — all now `to_href()`.
- `to_display()` callers remaining in `bindings.rs`: exactly five —
  `:2263` (`img_src_url`, image fetch), `:4783` (fetch binding),
  `:4897`/`:4948` (interception hooks), `:5322` (pushState origin
  comparison). All fetch-safe, all correctly untouched. (Doc nit:
  the §2.2 header says "all 8" but the table lists 9 sites — 4
  changed + 5 untouched. The verdicts themselves are complete and
  correct; the count in the header is the only error, and it is
  corrected here, not in the builder's table.)
- The §2.3 correction is verified: the Location `href` getter
  returns the raw `document_url` string (`bindings.rs:5012-5015`
  comment: "`href` keeps returning `document_url` as-is (now the
  href form, fragment included)") — the plan's "already `to_href()`"
  was shorthand, and the builder was right to record it.
- Internal-reader check spot-verified: anchor-click navigation
  reads the attribute directly (`form.rs:731-737`: `attr(&anchor,
  "href")` + `resolve_href` → `queue_navigate`). The two IDL
  getters are JS-visible only.

### §7.2 Builds, unit tests, gates

- `cargo build --offline` (debug) and `--release`: both exit 0;
  warnings = exactly the 3 pre-existing (`bindings.rs:893/914`,
  `observer.rs:215`).
- `cargo test -p veyra-js --test readystate_anchor`: **11/11**,
  new test `url_href_keeps_fragment` passes.
- Gate own runs: BiDi **9/9 PASS exit 0**, CDP **9/9 PASS exit 0**
  (logs `gate-bidi.log`, `gate-cdp.log`).

### §7.3 Battery

Parent run (22:59:53–23:10:56 WIB, exit 0): default as-run
**1568/1** — the one failure is the KNOWN flake
`m18_microbenchmark_split_sane`; isolated re-run **1/1 in 2.37 s**
(`flake-m18-rerun.log`) → effective **1569/0**. Realtext **1589/0**
(clean this run — the builder's `m12` flake did not recur),
nodefault **1569/0**, stub **52/0**, TND **73/47**, fuzz
**2000/2000, 0 panics** (slowest 13,649 µs #0), M11 **✓✓** (style
1/1, geometry 1/1), cross-check **4852/47** — exactly the predicted
delta (+1/phase in default/realtext/nodefault, +3 cross-check).
The new engine test appears in all three phases' logs, as the
builder predicted.

### §7.4 Regressions, raw, Gate 3, probes

- Regressions **140/141 as-run → 141/141 effective**; the only
  failure is `playwright-wikipedia.mjs` (DEBUG binary, 10 s
  timeout). Parent's own proof (copy inside the client dir,
  `10_000`→`30_000`, release binary via `VEYRA_BIN`, copy deleted
  after): **exit 0, goto 8,815 ms, bodyChars 146,788** = baseline
  (matches the builder's 146,788/146,789) — Wikipedia's goto
  tonight hovers 8.8–11.5 s, straddling the 10 s debug timeout, so
  the flake is external slowness, again. Both new M124 gates 9/9
  inside the regressions run.
- Raw **14/14**, Gate 3 **23/23**.
- Modern probes **11/11 both** (`firstFailure: null` ×11 each).
- Old probe **2/3 as-run, twice** (example 540 ms, HN 1,423 ms
  pass; Wikipedia leg goto timeout both runs) → effective **3/3**
  on the same release+30 s proof above.
- JS-compat cross-check (parent, not a gate): BiDi **69 passed /
  3 failed / 8 deferred**, CDP identical **69/3/8** — up from
  68/4/8. F3 (URL.href fragment) now passes on both paths; the
  three remaining failures are exactly F1 (window.onerror → M128),
  F2 (click-to-focus → M126), F4 (location.href setter → M125),
  the next three milestones in the chain. The 8 DEFERRED items
  are unchanged (outerHTML/XMLSerializer among them → M129).

### §7.5 What this closes

Finding F3 of Testing #3 is closed: `URL.href`, `URL.toString`,
anchor `.href`, and img `.src` now serialize with the fragment,
per URL Standard §4.5 step 7, while the fragment still never
reaches the wire (all five fetch/hook/origin sites keep
`to_display()`; the gate's navigate/fetch checks plus the full
battery and probes cover it). No deviation from the plan; the only
record correction is the §2.3 Location note (above) and the §2.2
header count (9 sites, not 8).

### §7.6 Parent logs (`~/workspace/m124-logs-v/`)

`build-debug.log`, `build-release.log`,
`unittests-url-href.log`, `gate-bidi.log`, `gate-cdp.log`,
`run-battery.sh`, `run-regressions.sh`, `run-raw.sh`,
`run-gate3.sh` (copied from `m123-logs-v`, diff = only the `L=`
line in each), `battery-*.log`, `battery-progress.txt`,
`flake-m18-rerun.log`, `fuzz.log`, `regressions-out.log`,
`wiki-flake-proof.log`, `raw-out.log`, `gate3-out.log`,
`probe-bidi.log`, `probe-cdp.log`, `probe-old.log`,
`probe-old2.log`, `jscompat-bidi.log`, `jscompat-cdp.log`.

## §8. Logs

Builder logs in `~/workspace/m124-logs/`:

- `build-debug-negative.log` — debug build on the reverted tree
  (negative control; exit 0).
- `gate-negative-bidi.log`, `gate-negative-cdp.log` — both gates
  on the reverted tree: exit 1, 3/9 pass each.
- `build-debug.log`, `build-release.log` — builds on the final
  tree (exit 0, 3 pre-existing warnings only).
- `unittests-url-href.log` — `cargo test -p veyra-js --test
  readystate_anchor`: 11 passed, 0 failed (1 new test).
- `gate-bidi.log` — BiDi gate on the fixed tree: 9/9 PASS,
  exit 0. `gate-cdp.log` — CDP gate: 9/9 PASS, exit 0.
- `battery-progress.txt`, `battery-default.log` (1569/0),
  `battery-realtext.log` (1588/1 as-run, known flake),
  `battery-nodefault.log` (1569/0), `battery-stub.log` (52/0),
  `battery-true-nodefault.log` (73/47), `fuzz.log`
  (2000/2000, slowest 14,703 µs #0), `battery-m11-style.log`,
  `battery-m11-geometry.log` (M11 ✓✓), `battery-out.log`,
  `flake-m12-rerun.log` (1/1, 0.01 s).
- `regressions-out.log` — 140/141 as-run, 141/141 effective
  (Wikipedia flake, proof in `wiki-flake-proof.log` and
  `wiki-flake-proof2.log`).
- `raw-out.log` — 14/14. `gate3-out.log` — 23/23.
- `probe-bidi.log` — 11/11. `probe-cdp.log` — 11/11.
- `probe-old.log` — 3/3 (example 358 ms, HN 786 ms, wiki
  9,528 ms, innerText 109,512, textContent 146,788).

Commands (all with `export PATH="$HOME/.cargo/bin:$PATH"`
and `cd ~/workspace/veyra` in the same invocation; suites
run sequentially, `--no-fail-fast` where the drivers use it):

- `cargo build --offline` (debug, negative + final),
  `cargo build --offline --release`.
- `cargo test --offline -p veyra-js --test readystate_anchor`.
- `node puppeteer-url-href-bidi.mjs` (from
  `crates/veyra-bidi/tests/client/`; negative control +
  fixed run), `node playwright-url-href.mjs` (from
  `crates/veyra-devtools/tests/client/`; negative control +
  fixed run).
- `bash ~/workspace/m124-logs/run-battery.sh`,
  `run-regressions.sh`, `run-raw.sh`, `run-gate3.sh`.
- `node puppeteer-modern-probe-bidi.mjs`,
  `node playwright-modern-probe.mjs`,
  `node playwright-probe.mjs`.
