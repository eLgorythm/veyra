# M147 — Five small gaps bundle (Lightpanda 1.0.6 research, 2026-11-29)

El picked B ("Gas lima gap kecil") 2026-11-29 12:38 WIB, then "Lalu
target.attach" — so the chain is **M147 (this bundle) → M148
(`Target.attachToBrowserTarget`)**. No choice opens per milestone;
reports stay in the Veyra side chat. CORS Tier 3 stays deferred, not
cancelled. M79 parked, Bab IV excluded.

Source: `~/workspace/goals/veyra-custom-browser-engine-2/hidden_files/research-2026-11-29-lightpanda-106.md`
§2.3–§2.6. All five items were CANDIDATES in that research; El's
pick makes them orders. Baseline: M146 DONE & verified (battery
1707/1727/1707/66, regressions 174/174, raw 16/16, Gate 3 23/23,
jscompat 78/0/0 both, CDP 82 methods / 15 domains, BiDi 39 arms).

## §1. The five items

### 1.1 `@supports` is evaluated (not "treat as applying")

**Today:** `crates/veyra-style/src/compiled.rs:114-115` —
`CssRule::Supports { rules, .. }` ignores the condition and compiles
the inner rules unconditionally. `computed.rs:1638` repeats the
comment. The condition string IS parsed and stored
(`CssRule::Supports { condition: String, rules }`,
`veyra-css/src/stylesheet.rs:68`, `parser.rs:163`).

**Ships:** a shared, pure condition evaluator used by BOTH the
`@supports` rule compiler AND `CSS.supports(conditionText)` —
upgrading the M87 Tier-2 note in `crates/veyra-js/src/css_bindings.rs`
("no full condition grammar (Tier 2)"). Grammar (CSS Conditional 3
§3): declaration conditions `(prop: value)`, `and` / `or` / `not`,
nested parens, and `selector(...)`. Declaration validity reuses the
existing predicate: `PropertyId::from_name` + `validate_value`
(`css_supports_property_value` — unknown property or invalid value
→ false). `selector(...)` is true iff the selector parses with
Veyra's existing selector parser. Unknown functions, unbalanced
input, bare declarations without parens → false. The evaluator is a
pure function over strings, unit-tested without a Boa runtime (M87
pattern); the `CSS` binding and the style compiler are thin callers.
Update the `compiled.rs` comment AND the `computed.rs:1638` comment
(read that site first — it may compile `@supports` rules on a second
path; if so, route it through the same evaluator).

**NOT in Tier 1:** `@supports` inside `@media` nesting edge cases
beyond what `compile_rules` recursion already handles; no change to
`CSS.supports(property, value)` (already correct).

### 1.2 windows-1252 decode fallback

**Today:** every load path decodes with `String::from_utf8_lossy`
(no charset handling anywhere). Sites (audit-verified):
`crates/veyra-engine-api/src/lib.rs:1710` (module script), `:3289`
(worker classic script), `:6673` (stylesheet), `:6690` (script src),
`:4943`/`:4980` (`Network.getResponseBody` /
`getRequestBody` — lossy display of retained bodies),
`crates/veyra-net/src/client.rs:266` (`LoadedResponse::text()`).
The document path goes through `LoadedResource::text()` — find the
call site from the goto path; the document is the highest-value site.

**Ships:** ONE central helper, e.g. `decode_body(bytes,
content_type: Option<&str>, sniff_html_meta: bool) -> String`,
in `veyra-net` or `veyra-core` (builder picks the crate the call
sites can already depend on — no new deps). Precedence, pinned:
BOM (UTF-8) > charset from `Content-Type` > `<meta charset>` /
`<meta http-equiv="content-type">` prescan of the first 1024 bytes
(text/html documents only) > UTF-8 if the bytes are valid UTF-8,
else windows-1252. Charset labels: `windows-1252` and `iso-8859-1`
(both = the WHATWG windows-1252 table), `utf-8`, `us-ascii`.
Unknown label → UTF-8 lossy (documented). The windows-1252 table
is hand-rolled per WHATWG (only bytes 0x80–0x9F differ from Latin-1;
the 5 undefined positions map to U+FFFD). `encoding_rs` is NOT in
the tree — do not add it for a 27-entry table.

**Deliberate deviation, record it:** strict WHATWG "getting an
encoding" defaults HTML with no charset to windows-1252. Veyra
does NOT do that: with no declared charset, valid UTF-8 bytes stay
UTF-8, and only clearly-invalid UTF-8 falls back to windows-1252.
Reason: existing local fixtures and regression pages serve UTF-8
without a charset; the strict default would mojibake them. This
matches Lightpanda's stated behaviour ("clearly not UTF-8 is
decoded as windows-1252") and preserves every existing test.

**Apply the helper at:** document HTML, module scripts, worker
classic scripts, stylesheets, script srcs. For `:4943`/`:4980`
(retained bodies) apply it too IF the retained record keeps the
content-type; if it does not, leave those two sites lossy and
record it. For `client.rs:266` (`Response.text()`): apply it IF
the response content-type is available at that seam — the builder
audits the fetch/XHR response path and records the outcome either
way (fetch `Response.text()` following the charset is a follow-up
if the seam does not carry it; do NOT re-plumb the fetch path for
this item).

### 1.3 `Emulation.setTimezoneOverride` (CDP)

**Today:** zero hits for `setTimezoneOverride`/`timezone` in the
tree — the method answers -32601. Playwright implements
`browser.newContext({ timezoneId })` through this method, so that
option cannot work on Veyra today.

**Ships:** one more `Emulation.*` arm in the CDP dispatch match in
`crates/veyra-devtools/src/server.rs` (siblings:
`setDeviceMetricsOverride` :4355, `clearDeviceMetricsOverride`
:4400, `setTouchEmulationEnabled` :4418, `setEmulatedMedia` :4468 —
follow their param/error conventions). `{"timezoneId": "<IANA>"}`:
store the override per target (same shape as the M146
`auth_enabled` refcount state — per-target, cleared on target
destroy); `{"timezoneId": ""}` clears it; unknown zone →
`INVALID_PARAMS` (Veyra CDP convention). CDP method count 82 → 83
(record in the eval + COMPATIBILITY).

**The engine seam exists — use it, do not invent one.** Boa 0.22.0
reads local time through TWO host-controlled seams (verified by the
parent from the vendored source):
- `HostHooks::local_timezone_offset_seconds(&self,
  unix_time_seconds: i64) -> i32`
  (`boa_engine-0.22.0/src/context/hooks.rs:200`) — `local_time` /
  `utc_t` in `builtins/date/utils.rs` call it via `hooks`.
- `ContextBuilder::timezone_provider(Option<Box<dyn
  TimeZoneProvider>>)` (`context/mod.rs:1018`, field `:113`) —
  Boa's own `timezone_provider` crate
  (`experimental_tzif::ZeroCompiledTzdbProvider`).

Prefer the `TimeZoneProvider` seam (it carries the zone NAME for
`Date.prototype.toString`, not just the offset). The provider comes
from Boa's own `timezone_provider` crate — check Boa 0.22.0's
`Cargo.toml` for its exact version and add the SAME version as a
direct dependency (ONE registry fetch before `--offline` builds
work — the known new-dep procedure). Fallback, only if the
provider seam cannot be reached from Veyra's `ContextBuilder` use:
override `HostHooks::local_timezone_offset_seconds` in Veyra's
`HostHooks` impl and compute the offset from a TZif parse of the
system zoneinfo database. Whichever seam is used, the builder
records the choice + why in the eval. The override is PER CONTEXT
(it must be — contexts are the isolation unit; a process-global
`TZ` env change is FORBIDDEN as the mechanism).

**Observable (gate asserts all of it):** with override
`America/New_York`, `new Date().getTimezoneOffset()` differs from
the `Asia/Jakarta` override by the real zone offset at that date
(DST-aware — pick a gate date where the zones differ unambiguously);
`new Date().toString()` contains the zone abbreviation; two
contexts with different overrides report different offsets in the
same run (isolation check). Without any override, behaviour is
unchanged (system local time, as today).

### 1.4 `navigator.clipboard` (readText / writeText)

**Today:** zero hits for `clipboard` in the tree. `navigator` is
built in `crates/veyra-js/src/bindings.rs` (`userAgentData` area
:7268–7451, installed at :8950) — the clipboard property goes
there, main realm only (worker `navigator` is still ABSENT per
M134 — clipboard in workers is NOT in Tier 1).

**Ships:** `navigator.clipboard` — a fresh object per realm with
`readText()` / `writeText(text)` returning Promises, backed by a
per-context in-memory string store (no OS clipboard in the
sandbox; the store lives in the context/tab state, NOT a global —
two contexts must not see each other's clipboard). `writeText`
coerces its argument to string (WebIDL); `readText` on a fresh
context resolves `""`. No permission check (Veyra has no
permissions model — documented deviation, same honesty pattern as
the absent `alert`).

**NOT in Tier 1:** `clipboard.read()` / `write()` (`ClipboardItem`,
image types) — deferred, record it. No `clipboardchange` events
(no event source exists for an in-memory store).

### 1.5 `HTMLMediaElement` surface (no decode, no timeline)

**Today:** zero hits for media elements — `<audio>` / `<video>` /
`<source>` / `<track>` parse as generic unknown elements and have
no IDL interface.

**Ships (Tier 1 = surface + honest values, following the M85
canvas pattern):** element→interface table entries in
`crates/veyra-js/src/bindings.rs:2279` + the install match at
`:2353` (`HTMLCanvasElement` is the template). `HTMLMediaElement`
IDL: `src`, `currentSrc`, `currentTime`, `duration`, `paused`,
`ended`, `volume`, `muted`, `playbackRate`, `defaultPlaybackRate`,
`loop`, `autoplay`, `preload`, `controls`, `play()`, `pause()`,
`load()`, `canPlayType()`, `networkState` / `readyState` constants,
`error`. `HTMLAudioElement` / `HTMLVideoElement` as thin
subclasses (`video` adds `width` / `height` / `videoWidth` /
`videoHeight` = 0, `poster`). Semantics, pinned — these are the
honest values for an engine with NO media backend: `duration` is
`NaN`, `currentTime` stays 0, `paused` is true, `ended` false,
`networkState` is `NETWORK_NO_SOURCE` with no `src` (and
`NETWORK_EMPTY` otherwise — no fetching is attempted),
`readyState` is `HAVE_NOTHING`, `canPlayType()` returns `""` for
every input (no codecs), `play()` returns a Promise rejected with
`NotSupportedError` (spec-faithful: with no decoder every source
is unloadable), `pause()` is a no-op that keeps `paused` true,
`load()` resets to the no-source state. No `timeupdate` / `ended`
events fire (no timeline exists).

**NOT in Tier 1 (record as follow-up):** timer-driven `currentTime`
advancement, seeking, `ended`/`loop`, real decode/playback. A
fake timeline would be fake behaviour — Veyra does not ship it.
(Research note §2.6 described Lightpanda's timeline as "tanpa
decode/play"; Veyra Tier 1 is the surface that timeline would hang
off, with the rejection as the honest answer until a backend
exists.)

## §2. Rules

- No new dependencies except `timezone_provider` (same version Boa
  0.22.0 uses) IF the provider seam is chosen for §1.3. One
  registry fetch first; `--offline` after.
- No engine change to pass a test; no mocks in gates; gates assert
  real behaviour through BiDi (Puppeteer) and CDP (Playwright)
  against the built binary.
- No change to existing regression scripts except the two noted in
  §3 (workaround/comment cleanup). New gate scripts join the
  regression globs, so the count moves 174 → 178.
- Every item keeps its own gate checks; a check that cannot pass
  on the new tree is a REAL failure, not a "known limitation" to
  wave through.

## §3. Gate scripts (new, in the client dirs)

- `crates/veyra-bidi/tests/client/puppeteer-five-gaps-bidi.mjs` —
  @supports (applies / not-applies / `not` / `selector()`), clipboard
  write→read round-trip + cross-context isolation, media surface
  (interface present, `duration` NaN, `paused` true, `play()` rejects
  `NotSupportedError`, `canPlayType("")`).
- `crates/veyra-devtools/tests/client/playwright-five-gaps-cdp.mjs` —
  the same checks over CDP.
- `crates/veyra-devtools/tests/client/playwright-timezone-cdp.mjs` —
  CDP-only: `setTimezoneOverride` America/New_York vs Asia/Jakarta
  offsets + `toString` zone name + two-context isolation + clear
  (`""`) restores system behaviour + unknown zone errors.
- `crates/veyra-devtools/tests/client/playwright-windows1252-cdp.mjs` —
  CDP-only (decode is engine-level, driver-independent — one driver
  suffices): local fixture server serves latin-1 bytes:
  (a) `Content-Type: text/html; charset=windows-1252` → "café";
  (b) `charset=iso-8859-1` → same;
  (c) no charset + bytes invalid as UTF-8 → windows-1252;
  (d) no charset + valid UTF-8 → UTF-8 preserved (regression guard);
  (e) `<meta charset=windows-1252>` with no header charset → decoded;
  (f) UTF-8 BOM wins over a conflicting charset label.

## §4. Negative controls (old tree — run BEFORE the fix, expectations written here first)

- @supports gate on the M146 binary: the `(foo: bar)` check FAILS
  (rule wrongly applies) — the gate must fail exactly on the
  false-condition checks and pass on the true-condition ones.
- Timezone gate on the M146 binary: `Emulation.setTimezoneOverride`
  answers **-32601** (method not found).
- Clipboard/media checks on the M146 binary: `navigator.clipboard`
  is `undefined`; `HTMLMediaElement` is `undefined`.
- windows-1252 gate on the M146 binary: checks (a), (b), (c), (e)
  FAIL (mojibake / replacement chars); (d) and (f) PASS (UTF-8 path
  unchanged).

## §5. Verification (parent runs independently — same suite shape as M146)

Gate 4 scripts (above) + negctl on the preserved M146 binary
(sha256 `6bb29e84…`); engine smoke; battery (baseline M146:
1707/1727/1707/66, TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check
5280/47); regressions **174 → 178** (4 new scripts via the globs);
raw 16/16; Gate 3 23/23; jscompat 78/0/0 both; probes modern 11/11
both + old 3/3. Delta vs M146 is expected to be +0 on battery
counts (the new code paths are additive; the @supports evaluator
changes which rules apply — watch the jscompat + battery style
tests for a rule that used to wrongly apply and now correctly does
not).

## §6. Logs, binary, drivers

- Builder logs: `~/workspace/m147-logs/`; parent logs:
  `~/workspace/m147-logs-v/`. Preserve the fixed binary
  (sha256 + `cmp` after the negctl swap, M146 §5.5 lesson).
- Copy ALL FOUR suite drivers from `~/workspace/m146-logs-v/`,
  update the hardcoded `L=` in EVERY one FIRST, then diff all
  against M146's — only the `L=` line may differ. Gate scripts do
  NOT rebuild the binary — `cargo build --offline` (debug +
  release) before gates. After any battery run (`cargo test`
  rebuilds the bin target differently), restore the preserved
  `cargo build` binary (`cmp` + sha256) before gate suites.
- Eval doc: `docs/M147_EVALUATION.md` (§§0–6 + §8 by the builder;
  §7 is the parent's). Wrap-up numbers: ED §154, ARCH §3.150.

## §7. Follow-ups / known limitations to record in the eval

- `clipboard.read()` / `write()` (`ClipboardItem`) — deferred.
- `clipboard` in workers — blocked on worker `navigator` (M134).
- Media timeline (timer-driven `currentTime`, seeking, `ended`,
  `loop`) + real decode — follow-up, needs a backend decision.
- fetch/XHR `Response.text()` charset — follow-up IF the §1.2
  audit finds the seam does not carry the content-type.
- `CSS.supports()` full grammar now shared with `@supports` —
  note the M87 Tier-2 closure in the eval.
- CDP methods 82 → 83 (`Emulation.setTimezoneOverride`).
