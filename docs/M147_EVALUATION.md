# M147 Evaluation — five small gaps (`@supports`, windows-1252, `Emulation.setTimezoneOverride`, `navigator.clipboard`, `HTMLMediaElement`)

## §0. Summary

M147 closes the five small gaps the 2026-11-29 daily research
(Lightpanda 1.0.6) named: `@supports` / `CSS.supports()` now
evaluate the real grammar instead of treating every `@supports`
rule as applying; documents / scripts / stylesheets decode per
the charset rules (BOM > `Content-Type` charset > `<meta
charset>` > valid UTF-8, else windows-1252); CDP gains
`Emulation.setTimezoneOverride` (a real TZif parser moving
Boa's `Date`); `navigator.clipboard` is a per-browser-context
in-memory store; and `<audio>` / `<video>` get an honest
Tier 1 `HTMLMediaElement` surface (no decoder, no timeline —
`play()` rejects `NotSupportedError`).

Gate **48/48 BiDi, 48/48 CDP, 15/15 timezone, 6/6 windows-1252**
on the fixed tree (re-confirmed on the restored preserved
binary); negative control **16/48 BiDi, 15/48 CDP, 2/15
timezone, 1/6 windows-1252** on the preserved M146 binary
(sha256 `6bb29e84…`). Battery effective **1722/0 default,
1742/0 realtext, 1722/0 nodefault, 66/0 stub, TND 73/47
(identical failed set to M146)**, fuzz 2000/2000, M11 ✓✓,
cross-check **5325/47**. Regressions **178/178** (174 → 178),
raw **16/16**, Gate 3 **23/23**, jscompat **78/0/0** both
(+ cross-path 6/6), probes modern **11/11** both, old **3/3**.

Three plan premises proved wrong (§5) — the `networkState`
names were swapped, the `TimeZoneProvider` seam cannot move
Boa's `Date` (the real seam is `HostHooks`), and the
windows-1252 check (f) fails on the old tree (the BOM poisons
the HTML parser). All three were caught by the negative
controls before code was written, and the gates assert the
corrected behaviour.

## §1. What shipped

### §1.1 `@supports` — new shared evaluator

- New `crates/veyra-style/src/supports.rs`:
  `supports_condition(condition) -> bool` — recursive descent
  over declarations (`PropertyId::from_name` + value
  validation), `and` / `or` / `not`, nested parens, and
  `selector(...)` via `SelectorList::parse`. Mixing `and` /
  `or` at one level without parens → false; unknown functions,
  unbalanced input, bare declarations → false; keywords ASCII
  case-insensitive; the value scanner is quote-aware (a `)`
  inside a quoted string does not end the value; an unclosed
  quote → false).
- Wired in: `compiled.rs` — the Supports arm now calls
  `supports_condition(condition)` (was: treat as applying).
  `computed.rs` — `sheets_are_media_dependent` comment updated
  only: that function probes media dependence, it does NOT
  compile rules, so treating `@supports` as applying there is
  a conservative over-approximation (costs sharing only, never
  correctness); no logic change.
- `css_bindings.rs` — `css_supports_condition` now delegates
  to `veyra_style::supports_condition` (the M87 Tier-2 note is
  closed). Dead helpers `strip_outer_parens` +
  `has_top_level_combinator` deleted; module docs updated;
  `one_arg_form` tests updated (4 flipped cases now true;
  `(not (width: 10px))` stays false).
- Tests: `veyra-style --lib supports` 5/5;
  `veyra-js --lib css_bindings` 2/2.

### §1.2 windows-1252 decode fallback

- New `crates/veyra-net/src/decode.rs`: `decode_body(bytes,
  content_type, sniff_html_meta)` with the pinned precedence
  BOM > header charset > `<meta charset>` prescan (first 1024
  bytes, HTML only) > valid UTF-8 else windows-1252;
  `decode_windows_1252` (WHATWG table, the 5 undefined
  positions → U+FFFD); `charset_from_content_type`
  (case-insensitive parameter name, quoted labels);
  `is_text_mime` (text/\*, application/javascript/json/xml/
  xhtml+xml, +json/+xml suffixes). Labels windows-1252 /
  iso-8859-1 → 1252, utf-8 / us-ascii → UTF-8, unknown →
  UTF-8 lossy (a DECLARED label decides the decode even when
  unknown — it does NOT fall through to the windows-1252
  fallback; §5.4).
- `HttpResponse::text_decoded()` in `veyra-net/src/client.rs`
  (uses `header("content-type")`, case-insensitive; sniffs
  meta when the essence is `text/html` or empty).
  `text_lossy()` is unchanged.
- `LoadedResource::decoded_text(sniff)` + `header()` in
  `veyra-resource/src/loader.rs`. Call sites (all
  `decoded_text(false)` — only documents prescan meta):
  module script, worker classic script, stylesheet, script
  `src`; the document site (`lib.rs:5828`) uses
  `resp.text_decoded()`.
- Retained bodies: new `NetworkLog::get_response_body_decoded`
  in `veyra-engine-api/src/network.rs`, used by
  `lib.rs:4938` (`get_response_body_for`). Valid UTF-8 → as-is;
  invalid UTF-8 + text mime → `decode_body`; else base64
  (the flag flips to false when decoded). Request bodies stay
  lossy — no request content-type is retained.
- Audit correction (§5.5): the log's `NetworkRecord` keeps
  NEITHER headers NOR mime (the sink record does). A new
  retained field `content_type: Option<String>` (the raw
  `Content-Type` header value, charset included) was added
  to `NetworkRecord` and set at all 12 push sites (4 from
  `resp.header(...)`, 1 from `loaded.header(...)`, 1 from
  the fetch record's headers, 6 `None` — failures and inline
  documents).
- Tests: `veyra-net --lib decode` 4/4 (table, param parsing,
  precedence incl. BOM-wins, meta/http-equiv, text-mime).

### §1.3 `Emulation.setTimezoneOverride` — CDP only

- New `crates/veyra-core/src/timezone.rs`: a minimal TZif
  parser (`TzZone::parse`, `load_zone`). Reads
  `/usr/share/zoneinfo/<name>`; v1 (32-bit) and v2/v3/v4
  (64-bit) blocks; the transition table resolves each
  transition to its UTC offset; before the first transition,
  the first non-DST type (tzcode rule). Zone-name validation
  rejects empty / absolute / `..` segments / empty segments /
  backslashes / NUL / characters outside
  `[A-Za-z0-9._+-/]` (a traversal guard). No `with_capacity`
  from the file's counts (a corrupt file could claim
  billions); the parse loop is bounded by the file size.
  Tests: 6/6, including real DST transitions
  (New York Jan −5h / Jul −4h; Jakarta +7h both).
- The cell type (`TimezoneOverride`) + `new_timezone_cell` /
  `set_timezone_cell` live in `veyra-core` too (Boa-free, so
  the stub build can hold the field); only the `HostHooks`
  impl is Boa-gated: `crates/veyra-js/src/timezone.rs`
  (`VeyraHostHooks`), overriding ONLY
  `local_timezone_offset_seconds` — the override's offset
  when installed, else Boa's `DefaultHooks` (system local
  time).
- `BoaRuntime`: a `timezone` field (unconditional), the
  hooks installed at all three `Context::builder()` sites
  (`new`, `new_sandbox`, `new_worker`), and
  `set_timezone_override(name: Option<&str>)` next to
  `set_max_touch_points`.
- Engine (`veyra-engine-api`): `TabJs.timezone_override:
  Option<String>`, preserved across rebuilds (like
  `max_touch_points`), forwarded in
  `install_runtime_hooks` (main + sandbox); `Engine::
  set_timezone_override[_for]` mirroring
  `set_touch_emulation[_for]`.
- Actor (`veyra-devtools`): `EngineCommand::
  SetTimezoneOverride` + `set_timezone_override` async
  method + dispatch.
- Server (`veyra-devtools`): `ServerState::
  timezone_overrides: Mutex<HashMap<u64, String>>` — a plain
  value map, last write wins (NOT a refcount); cleared on
  target destroy (the `TargetEvent::Destroyed` arm). The arm
  `"Emulation.setTimezoneOverride"` sits next to the other
  Emulation arms: `timezoneId` required, `""` clears, an
  unknown zone → `INVALID_PARAMS` (-32602), validated by
  `veyra_core::timezone::load_zone` before dispatch.
  CDP methods 82 → 83.
- Scope: `Date` only. Intl/Temporal still use the system
  zone (the provider seam is untouched) — a documented
  limitation. Worker runtimes get fresh cells with no
  override (system time); the gate does not test workers.

### §1.4 `navigator.clipboard` — per-context in-memory store

- Engine: `clipboard_stores: HashMap<String,
  Rc<RefCell<String>>>` keyed by browser context id (the
  `fetched_sheets` shape), installed into every fresh
  runtime in `install_runtime_hooks` via
  `BoaRuntime::set_clipboard_store`.
- `SharedDocState.clipboard: Option<Rc<RefCell<String>>>` —
  the `Rc` is shared, so the text survives runtime rebuilds
  (navigation) via the engine map.
- `build_navigator` gains a `clipboard` accessor returning a
  fresh object per access (the `userAgentData` pattern),
  with `readText()` / `writeText(text)` returning Promises
  (`promise_resolve` / `promise_reject` helpers).
  `writeText` coerces via `arg_string` (`writeText(123)` →
  `"123"`); `readText` on a fresh context resolves `""`.
  No permission check — a documented deviation, in the same
  spirit as the absent `alert`. Main realm only (worker
  `navigator` is still absent per M134 — automatic, since
  `build_navigator` is main-realm only and worker runtimes
  never call `install_runtime_hooks`).

### §1.5 `HTMLMediaElement` surface — Tier 1, honest floor

- New `crates/veyra-js/src/media_bindings.rs` (mirror
  `canvas_bindings.rs`): `install_media_members`,
  `install_video_members`, `install_media_constants`.
- Table: `("HTMLAudioElement", &["audio"])`,
  `("HTMLVideoElement", &["video"])`,
  `("HTMLMediaElement", &[])` (no tags — no element is a
  bare media element). The constructor loop builds the media
  proto FIRST; video/audio protos chain through it, so
  `video instanceof HTMLMediaElement` holds.
- Members (pinned): `src` / `currentSrc` (attribute-backed;
  `currentSrc` resolves via `resolve_url_input`),
  `currentTime` 0 (setter no-op), `duration` NaN, `paused`
  true, `ended` false, `volume` / `playbackRate` /
  `defaultPlaybackRate` per-element state (defaults 1/1/1;
  volume clamps [0, 1], NaN ignored — the spec would throw
  `IndexSizeError` for an out-of-range value, a deliberate
  deviation recorded in the module docs), `muted` / `loop` /
  `autoplay` / `controls` reflect boolean attributes,
  `preload` reflects the attribute (`""` when absent),
  `play()` returns a Promise rejected with
  `NotSupportedError`, `pause()` / `load()` no-ops,
  `canPlayType()` returns `""` for every input,
  `networkState` / `readyState` numbers, `error` null.
  Video extras: `width` / `height` / `videoWidth` /
  `videoHeight` = 0, `poster` reflects the attribute.
  Constants on the prototype AND the constructor (the XHR
  precedent): NETWORK_EMPTY 0, NETWORK_IDLE 1,
  NETWORK_LOADING 2, NETWORK_NO_SOURCE 3, HAVE_NOTHING 0,
  HAVE_METADATA 1, HAVE_CURRENT_DATA 2, HAVE_FUTURE_DATA 3,
  HAVE_ENOUGH_DATA 4.
- Per-element media state lives in `SharedDocState`
  (`media_state: HashMap<usize, MediaState>`, the
  `input_state` precedent). `named_error` and
  `promise_reject` became `pub(crate)` in `bindings.rs`
  (mirroring `promise_resolve`) so the `play()` rejection
  can be built in the media module.

## §2. Protocol facts (live text, read BEFORE code)

- **Boa 0.22.0 `Date` seam** (vendored
  `boa_engine-0.22.0/src/builtins/date/utils.rs:682-685`):
  `Date` calls `context.host_hooks()
  .local_timezone_offset_seconds(...)` — and `Date.prototype.
  toString`'s `TimeZoneString` returns the numeric offset
  only (`GMT-0500`); the tzName is never appended
  (utils.rs ~613-657). The `TimeZoneProvider` is consulted
  only by Intl/Temporal. This overturns the plan's §1.3
  premise (§5.2).
- **HTML Standard, `HTMLMediaElement.networkState`**: no
  `src` → NETWORK_EMPTY (0); a present-but-unloadable `src`
  → NETWORK_NO_SOURCE (3). This overturns the plan's §1.5
  wording (§5.1).
- **WHATWG Encoding Standard, windows-1252**: the 5
  undefined byte positions (0x81, 0x8D, 0x8F, 0x90, 0x9D)
  map to U+FFFD; every other byte maps to its Unicode code
  point (0x80 → U+20AC, etc.).
- **CDP `Emulation.setTimezoneOverride`**: `timezoneId`
  (string, required); `""` clears the override. No
  `TimezoneOverride` event exists; the method is
  fire-and-forget state.

## §3. Gate — repro-first

Four new gate scripts (all written before the
implementation, all run as negative controls first):

- `crates/veyra-bidi/tests/client/puppeteer-five-gaps-bidi.mjs`
  — @supports (7 style checks) + `CSS.supports` (15 checks)
  + clipboard (7) + media surface (~22) = **48 checks**.
- `crates/veyra-devtools/tests/client/playwright-five-gaps-cdp.mjs`
  — same 48 checks over CDP.
- `crates/veyra-devtools/tests/client/playwright-timezone-cdp.mjs`
  — CDP-only, raw WS to page targets (the M146 `connectRaw`
  pattern): NY/JKT offsets + toString GMT + two-context
  isolation + clear + 3 error checks = **15 checks**.
- `crates/veyra-devtools/tests/client/playwright-windows1252-cdp.mjs`
  — CDP-only fixture server, 6 routes (a–f) = **6 checks**.
- Gate robustness: an `evalSafe` wrapper (a rejection
  records FAIL per check instead of aborting the gate) and a
  guarded media probe (per-access typeof guards).
- The two §3 script changes the plan mentions
  (`jscompat-both.mjs` 300 ms workaround removal +
  `jscompat-cdp.mjs` stale comment fix) were ALREADY done
  during the testing re-run phase 3 (verified:
  `jscompat-both.mjs:136` is only a comment now); no
  existing-script changes were needed for M147.

## §4. Negative control

All four gates run on the preserved M146 binary (sha256
`6bb29e8488138624b383aad5449ef79645269237d75240adafad2b6846641205`,
verified still in `target/debug/veyra` at the start of M147
work — no swap needed). Logs in `~/workspace/m147-logs/
negctl-*.log`.

- **BiDi five-gaps: 16 passed / 32 failed (exit 1).**
  @supports fails EXACTLY on the two false-condition checks
  (t2 `(foo: bar)`, t7 `selector()`), passes on the five
  true-condition ones — the old tree treats every `@supports`
  rule as applying. `CSS.supports`: and/or/not/nested-parens/
  selector fail (old Tier-1 returns false), the rest pass.
  Clipboard: all 7 fail (`navigator.clipboard` undefined).
  Media: all fail EXCEPT `media-error-null`, which PASSES on
  the old tree over BiDi only — an artifact of the known M132
  deviation (BiDi serializes `undefined` object properties as
  `null`); over CDP it fails as expected.
- **CDP five-gaps: 15 passed / 33 failed (exit 1)** — same
  pattern, plus `media-error-null` fails (CDP preserves
  `undefined`).
- **Timezone: 2 passed / 13 failed (exit 1).**
  `Emulation.setTimezoneOverride` answers **-32601**
  (method not found), exactly as plan §4 predicted.
  Baseline `getTimezoneOffset()` measured **0** (Boa's
  system local time is UTC in this sandbox, despite the
  shell clock showing WIB) — the gate compares clear-restore
  against the measured baseline, so it is robust to this.
  toString observed:
  `"Thu Jan 15 2026 12:00:00 GMT+0000"`. The three error
  checks fail on the old tree because the method itself is
  missing (-32601 for any call, not -32602).
- **windows-1252: 1 passed / 5 failed (exit 1).** (a), (b),
  (c), (e) fail with `"caf�"` (replacement char) as
  predicted; (d) passes (UTF-8 preserved). **(f) FAILS —
  plan §4 said it PASSES; the plan is wrong here (§5.3):**
  got `"\uFEFFtcafé"` — the unstripped BOM derails the HTML
  parser (a leading character token before `<html>` forces
  body creation, so the `<title>` text "t" leaks into
  `document.body.textContent`). The decode fix (BOM
  stripping) makes it pass.

## §5. Deviations from the plan

### §5.1 `networkState` names swapped (plan §1.5 wording)

The plan says "`networkState` is `NETWORK_NO_SOURCE` with no
`src` (and `NETWORK_EMPTY` otherwise)". The names are swapped:
per the HTML Standard, no `src` is NETWORK_EMPTY (0) and a
present-but-unloadable `src` is NETWORK_NO_SOURCE (3). The
gates (already written) assert the spec-correct mapping
(0 no-src, 3 with-src), and the implementation follows the
gates.

### §5.2 The `TimeZoneProvider` seam cannot move `Date` (plan §1.3)

The plan prefers the `TimeZoneProvider` seam because it
"carries the zone NAME for `Date.prototype.toString`". That
premise is FALSE for Boa 0.22.0: `timezone_provider` is used
only for Intl/Temporal; `Date` uses ONLY
`HostHooks::local_timezone_offset_seconds` (verified in
vendored `boa_engine-0.22.0/src/builtins/date/utils.rs:682-685`),
and `Date.prototype.toString`'s `TimeZoneString` returns only
the numeric offset (`GMT-0500`) — tzName is never appended
(utils.rs ~613-657). So the plan's gate assertion
"`toString()` contains the zone abbreviation" is also wrong;
the gate (already written) asserts the GMT offset instead.
The correct seam is `HostHooks`, not the provider — no new
dependency was needed. The `TzZone` type lives in
`veyra-core` (std-only) so both `veyra-js` (the hooks) and
`veyra-devtools` (the arm's validation) can use it.

### §5.3 windows-1252 check (f) fails on the old tree (plan §4)

The plan says (f) — a UTF-8 BOM + windows-1252 body —
PASSES on the old tree. It fails: `"\uFEFFtcafé"`. The
unstripped BOM derails the HTML parser (a leading character
token before `<html>` forces body creation, so the `<title>`
text "t" leaks into `document.body.textContent`). The decode
fix strips the BOM, which makes (f) pass. The plan's §4
table is wrong on this one row; the gate is right.

### §5.4 Two `decode_body` bugs found by its own unit tests

1. **Unknown label fell through to windows-1252.** The
   first version returned UTF-8 lossy only when the label
   lookup failed *and* no other rule applied — in practice
   an unknown `charset=x-weird` fell through to step 4
   (valid UTF-8 else windows-1252) and decoded as
   windows-1252. The pinned rule is "a DECLARED label decides
   the decode even when unknown → UTF-8 lossy", so the code
   now returns lossy immediately for an unknown label
   (header and meta alike).
2. **Parameter name match was case-sensitive.**
   `charset_from_content_type` used `strip_prefix("charset")`,
   so `Charset="ISO-8859-1"` was missed. It now splits on
   `=` and compares the lowercased parameter name.
3. The "meta not sniffed when disabled" test was also wrong:
   with sniff off, the fallback still decodes latin-1 bytes
   as windows-1252, so `"café"` appears either way. The test
   now uses a discriminating case (`<meta charset=utf-8>`
   over latin-1 bytes: sniff ON → lossy `"caf�"`, sniff OFF
   → fallback `"café"`).

### §5.5 `NetworkRecord` keeps no mime/headers (audit correction)

The audit (and the plan's §1.2 wiring notes) assumed the
network log's record keeps the response headers / mime. It
does not: `NetworkRecord` has only request_id / url / kind /
status / body / encoded_data_length / method / request_body
(the SINK record, `NetworkFetchRecord`, has headers +
mime_type, but the drain drops them). A new retained field
`content_type: Option<String>` (the raw `Content-Type`
header value, charset included) was added to
`NetworkRecord` and set at all 12 push sites (§1.2).

### §5.6 Compile fixes (mine)

1. `BoaValue::Undefined` does not exist in Boa 0.22.0 —
   `BoaValue::undefined()` (clipboard `writeText`).
2. A `node.borrow()` temporary in a tail expression
   outlives `node` itself (E0597) — bind the bool to a
   `let` first (media boolean-attribute getter).
3. `evalSafe`'s body originally called `page.evaluate`,
   which the patch had rewritten to `evalSafe` → infinite
   recursion ("Maximum call stack size exceeded"); fixed via
   a `pageEval` alias (found during negctl).
4. `.collect::<String>().leak()` in the `@supports`
   scanners (a memory leak per call) → return an owned
   `String`.
5. The selector path forgot to consume the closing `)` of
   `selector(...)` (top-level `selector(div)` returned
   false); nested `(selector(div))` went down the
   declaration path (added `peek_word_fn("selector")` to the
   nested-condition check).
6. A supports unit test used `content` (not a known
   `PropertyId` in Veyra) for the quote cases → switched to
   `font-family`.

### §5.7 Stale `supports_one_arg_form` test + two battery flakes (found in verification)

1. **`supports_one_arg_form` (calc.rs:85) encoded the old
   Tier-1 limitation.** It asserted
   `CSS.supports('(width: 10px) and (height: 20px)')` is
   FALSE — the old `css_supports_condition` returned false
   for any multi-condition input. Per the CSS Conditional
   spec (and Chrome), `and` of two valid declarations is
   TRUE; the gate's `css-supports-and` check asserts true and
   passed 48/48. The assertion was flipped to `assert!`
   with a comment recording why (M112 precedent: correct the
   wrong gate, never the engine). Isolated re-run after the
   fix: 1/1 (`fix-supports-isolated.log`). The earlier
   "4 flipped cases" note (§1.1) covered the
   `css_bindings.rs` unit tests; this `calc.rs` integration
   assertion was missed.
2. **`m12_probe_layouts_stay_out_of_phases`** — the known
   flake, failed in default + realtext, passed 1/1 in
   isolation (`flake-m12-isolated.log`).
3. **`engine_composite_scheduler_refuses_unchanged_frame`**
   — failed ONLY in nodefault. The fixture has ZERO
   `@supports` rules, so the §1.1 change cannot affect it;
   the assertion is the 16_666 µs frame-budget timing check
   (`composite()` must be `None` because the budget has not
   elapsed since the frame just presented — on a loaded
   1.5-CPU box, >16.6 ms easily elapses between the two
   calls). Passed 1/1 in isolation in the same
   no-default-features config
   (`flake-composite-isolated.log`). Timing flake, not a
   regression.
4. **The first battery run was SIGTERM-killed by a VM
   restart** ~14 min in (still compiling `default`); the
   driver was re-run from scratch (progress file shows both
   attempts). The restart is the known M146 hazard, not a
   test result.

## §6. Verification tallies (builder)

- Builds: debug + release exit 0, exactly the 3 pre-existing
  warnings (`veyra-js` lib, `variable does not need to be
  mutable`). Debug 1m49s, release 5m51s.
- Fixed binary preserved at
  `~/workspace/m147-logs/fixed-bin/veyra-debug`, sha256
  `ab213e1472ef082ca888e71b58dd95757c76578a54972d2a63af9171ffc9432f`
  (release `b93a1da3…`). `cargo test` rebuilt the bin target
  differently during the battery (`b24294bd…`, same source —
  the M146 §5.5 lesson); the preserved binary was restored
  (`cmp` clean) and the four gates + jscompat + raw + Gate 3
  were re-run against it, all green (logs
  `*-restored.log`). The regression run (178/178) ran against
  the test-profile rebuild of identical source — recorded
  here, not hidden.
- Gates (fixed tree): BiDi five-gaps **48/48**, CDP five-gaps
  **48/48**, timezone **15/15**, windows-1252 **6/6**; negctl
  on the M146 binary (§4). Logs: `~/workspace/m147-logs/
  gate-*.log` (+ `*-restored.log` re-runs).
- Engine tests (smoke): `veyra-net --lib net_tests`
  **41/0**. Log: `~/workspace/m147-logs/engine-tests.log`.
- Battery (re-run 06:35–07:09 WIB; the first attempt died to
  a VM restart, §5.7.4): default **1720/2 as-run → effective
  1722/0**, realtext **1740/2 → effective 1742/0**,
  nodefault **1720/2 → effective 1722/0**, stub **66/0**,
  true-nodefault **73/47** (failed test names IDENTICAL to
  M146 — diffed, only timing digits differ in the summary
  lines), fuzz **2000/2000, 0 panics** (slowest 943 µs
  #1710), M11 style + geometry hash tests ✓✓. Cross-check
  **5325/47** (1722+1742+1722+66+73). Delta vs M146: **+15**
  passed in each of default/realtext/nodefault — the 15 new
  tests (decode 4 + timezone 6 + supports 5); +0 failures
  effective. The two as-run failures per run are §5.7.1–3
  (stale test, m12 flake, composite timing flake), each
  proven by an isolated re-run. Logs:
  `~/workspace/m147-logs/battery-*.log`, `fuzz.log`,
  `battery-progress.txt`, `fix-supports-isolated.log`,
  `flake-m12-isolated.log`, `flake-composite-isolated.log`.
- Regressions: **178/178, 0 failures** (174 → 178: the four
  new gate scripts join via the globs — 50 playwright + 49
  cdp + 70 puppeteer + 3 testcap + 6 named). The four new
  gates pass inside the run (48/48, 48/48, 15/15, 6/6).
  Driver: `~/workspace/m147-logs/run-regressions.sh`,
  `regressions-driver.log`, `reg-*.log`.
- Raw: **16/16**. Log: `~/workspace/m147-logs/raw-driver.log`
  (+ `raw-driver-restored.log`).
- Gate 3: **23/23**. Log:
  `~/workspace/m147-logs/gate3-driver.log`
  (+ `gate3-driver-restored.log`).
- jscompat: BiDi **78/0/0**, CDP **78/0/0**, cross-path
  `veyra both` **6/6**. Logs:
  `~/workspace/m147-logs/jscompat-{bidi,cdp,both}.log`
  (+ `-restored.log` re-runs of the two 78s).
- Probes (from the regression logs, same count method as
  M146): modern **11/11** both drivers (all 11 sites
  `firstFailure: null`), old **3/3** (example, hackernews,
  wikipedia).

## §7. Parent verification (independent)

All numbers below are from the parent's own runs in
`~/workspace/m147-logs-v/` (drivers copied from `m146-logs-v`, `L=`
updated in all four, diffed — only the `L=` line differs in each).
Preserved binary `ab213e14…` (debug) / `b93a1da3…` (release).

### §7.1 Builds

Own `cargo build --offline` (debug, then release), both exit 0.
Debug sha256 `ab213e1472ef082ca888e71b58dd95757c76578a54972d2a63af9171ffc9432f`
= the builder's preserved binary exactly; release
`b93a1da3c4d211db691305d1484dfa25b01b0f56cd12019644fec5ebade1cc34`
= the builder's release. Exactly 3 warnings, all pre-existing
"variable does not need to be mutable"
(`bindings.rs:923`, `bindings.rs:944`, `observer.rs:215`) — none
from the new code. `cmp` of the post-battery `target/debug/veyra`
against the preserved binary: clean (this run's `cargo test` did
not rebuild the bin target, so no restore was needed).

### §7.2 Gates (own runs, fixed binary)

- Five gaps, BiDi: **48/48** (`{"ok":true}`).
- Five gaps, CDP: **48/48**.
- Timezone, CDP: **15/15**.
- windows-1252, CDP: **6/6**.

All match the builder's tallies exactly.

### §7.3 Negative control (own runs, M146 binary `6bb29e84…`)

- Five gaps, BiDi: **16/48** — same as builder.
- Five gaps, CDP: **15/48** — same as builder.
- windows-1252, CDP: **1/6** — same as builder; check (f) fails
  on the old tree as §5.3 describes.
- Timezone, CDP: **5/15** — builder reported **2/15**.
  **Explained, not a finding.** The parent's shell carries
  `TZ=Asia/Jakarta` (verified: `echo $TZ` → `Asia/Jakarta`;
  `/etc/localtime` points at `Etc/UTC`, so the builder's shell,
  without `TZ` set, measured system offset 0). Boa's
  `DefaultHooks` reads `TZ`, so in the parent's run the system
  offset is −420 and the three Jakarta-baseline checks
  (`tz-jakarta-jan-offset`, `tz-jakarta-tostring-gmt`,
  `tz-clear-b-untouched`) pass vacuously on the old tree — they
  measure the system zone, not an override. The discriminating
  checks fail identically in both runs: NY offsets (300 / 240
  DST), NY `toString` GMT, isolation, and every set/clear/error
  path with −32601 (method missing). The gate is sound; its
  Jakarta checks are environment-sensitive. No gate change is
  required — the NY checks already pick a zone that differs from
  any plausible system zone.

The `media-error-null` BiDi-only pass on the old tree is also
reproduced in the parent's negctl (absent from the BiDi failed
list, present in CDP's) — the M132 `undefined`→`null`
serialization artifact, as the builder recorded.

### §7.4 Engine smoke

`cargo test -p veyra-net --lib net_tests`: **41/0**.

### §7.5 Battery (own run, 14:38–14:51 WIB)

- default **1722/0 as-run** (builder: 1720/2 as-run → 1722
  effective; the parent's run had zero as-run failures).
- realtext **1741/1 as-run → 1742/0 effective**. The single
  failure is `microbenchmark_split_sane` — a known flake with
  standing isolated proof (4/4 in M146); not re-proven here.
- nodefault **1722/0 as-run** (builder: 1720/2 as-run — the `m12`
  flake and the composite-scheduler flake; neither recurred in
  the parent's run).
- stub **66/0**.
- true-nodefault **73/47**; the failed SET is identical to M146
  (diff of the sorted failed-test lists is empty).
- fuzz **2000/2000, 0 panics** (slowest 1282 µs, #1710).
- M11: `m11_style_hashes_unchanged ... ok`,
  `m11_geometry_hashes_unchanged ... ok`.
- Cross-check **5325/47** (1722 + 1742 + 1722 + 66 + 73).
- Delta vs M146: **+15** passed in each of
  default/realtext/nodefault — exactly the 15 new tests
  (decode 4 + timezone 6 + supports 5).

### §7.6 Regressions and probes (own runs)

- Regressions: **178/178** (`REGRESSIONS: pass=178 fail=0`).
- Modern probes: **11/11 BiDi, 11/11 CDP** (per-site
  `firstFailure: null` counted from the reg logs). Wikipedia:
  BiDi goto 9473 ms / innerText 109,563; CDP goto 8858 ms /
  109,582.
- Old probe: **3/3** (Wikipedia textContent 146,854 — baseline
  ~146k).

### §7.7 Raw, Gate 3, jscompat (own runs)

- Raw: **16/16**. Gate 3: **23/23**.
- jscompat: **78/0/0 BiDi, 78/0/0 CDP**.
- Cross-path (`veyra both`): **6/6**.
  - Parent error, owned: the first attempt failed with
    `MODULE_NOT_FOUND` because my chain script ran
    `jscompat-both.mjs` from the devtools client dir; the script
    lives in the BiDi client dir. Re-run from the right dir:
    6/6. No engine finding.

### §7.8 Adjudications on §5 (code reads)

1. **§5.1 `networkState` — ACCEPTED, builder correct, plan
   wrong.** Verified in `media_bindings.rs`: the module doc and
   the constants table give `NETWORK_EMPTY` 0 for no (or empty)
   `src` and `NETWORK_NO_SOURCE` 3 for a present-but-unloadable
   `src` — the HTML Standard mapping the gate asserts.
2. **§5.2 `TimeZoneProvider` seam — ACCEPTED, plan premise
   false, builder correct.** Verified: `VeyraHostHooks`
   overrides only `local_timezone_offset_seconds`
   (`timezone.rs:36–41`), installed at all three
   `Context::builder()` sites (`runtime.rs:2122, 2152, 2195`).
   The gate's header documents the `toString` GMT-offset
   assertion (Boa emits only the numeric offset, no tzName).
   No new dependency was needed — the plan's allowed
   `timezone_provider` dependency is correctly not taken.
3. **§5.3 BOM — ACCEPTED, plan §4 wrong, gate right.**
   Verified: `decode.rs:149` — "UTF-8 BOM wins over everything
   (and is stripped)". The parent's negctl reproduces the old-tree
   failure of check (f) and the new-tree pass.
4. **§5.4 `decode_body` bugs — ACCEPTED.** Verified in code:
   unknown label → UTF-8 lossy is documented (`decode.rs:14`);
   the `Content-Type` charset param name is lowercased before
   comparison (`decode.rs:67, 75`).
5. **§5.5 `content_type` retention — ACCEPTED.** Verified:
   `content_type: Option<String>` exists on the retained record
   (`network.rs:432`) and on the shared body
   (`shared_body.rs:82`).
6. **§5.6 Compile fixes — noted.** Builder's own fixes, all in
   service of the plan; no adjudication needed.
7. **§5.7 Stale test + flakes — ACCEPTED.** Verified the flip in
   `crates/veyra-js/tests/calc.rs:77–95`: the `and` assertion is
   now `assert!` with the M147 recording comment. The two
   battery flakes are standing known flakes (`m12`,
   composite-scheduler); the parent's own battery run hit only
   `microbenchmark_split_sane` (realtext), a known flake with
   standing proof.

### §7.9 Verdict: PASS

Every parent tally matches the builder's, within the one
explained negctl difference (§7.3, environment, not engine).
No new engine findings, no regressions. CDP methods **82 → 83**.

## §8. Follow-ups and known limitations

- **Clipboard**: `clipboard.read()` / `clipboard.write()`
  (the `ClipboardItem` API) — not in this milestone;
  `navigator.clipboard` in workers (worker `navigator` is
  still absent per M134).
- **Media**: a real timeline + decode (playback, seeking,
  `timeupdate`, `loadedmetadata`, `<source>` selection);
  `HTMLMediaElement` in workers (same `navigator` absence).
- **Decode**: fetch/XHR `Response.text()` charset handling
  (the `Response` body still decodes lossy UTF-8); request
  bodies in the network log stay lossy (no request
  content-type is retained).
- **Timezone**: the override covers `Date` only, not
  Intl/Temporal (those use the provider seam); workers use
  system time (their runtimes get fresh cells with no
  override).
- **`@supports`**: `@supports` inside `@media` nesting edge
  cases (named follow-up, not tested here).
- **CDP**: 82 → 83 methods (`Emulation.setTimezoneOverride`).
- **No engine finding**: the two as-run battery failures
  were a stale test (corrected, §5.7.1) and two timing
  flakes (proven by isolated re-runs, §5.7.2–3); no engine
  behaviour changed except the five intended ones, and the
  battery delta is +15 passed / +0 failed effective.
