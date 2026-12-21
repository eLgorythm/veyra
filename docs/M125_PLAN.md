# M125 — `location.href` setter navigates (2026-11-22)

## §0. Summary

Testing #3 (JS compat, Finding F4) proved `location.href` is
getter-only: assigning it does nothing in sloppy mode and throws
`TypeError` in strict mode. The HTML Standard says the `href`
setter navigates the browsing context to the assigned value
(equivalent to `location.assign()` — a normal navigation that
pushes a new history entry, not a replacement). The fix is one
setter on the existing accessor, reusing the navigation machinery
that already exists: resolve the value against the document URL,
queue a `NavigateAction`, and let the engine's existing drain
(`Engine::after_js_for`) do the navigation — including the M104
fragment-only rule (push, no refetch). No new navigation path,
no new history logic, no engine change beyond the binding.

## §1. Problem + evidence

- Finding F4 (`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`, §I/F,
  verified by the testing-side parent): BiDi and CDP both
  `68 passed / 4 failed / 8 deferred` with F4 failing identically.
  After M124 the cross-check is `69 passed / 3 failed / 8
  deferred`; the three remaining failures are F1 (M128), F2
  (M126), F4 (this milestone).
- Repro (from `jscompat-bidi.mjs`, check `(F)`):
  `location.href = <another same-origin URL>` leaves
  `location.href` unchanged and `history.length` unchanged.
- Current behavior is structural, not a bug in one line: every
  Location accessor is getter-only (see §2).

## §2. Design (as audited by the parent)

All in `crates/veyra-js/src/bindings.rs`, in `build_location`
(:5018). The nine accessors (`href`, `hash`, `pathname`,
`search`, `protocol`, `host`, `hostname`, `port`, `origin`) are
all defined with setter `None` (:5107-5113 area), with the
verbatim comment: "assigning a Location property is a navigation
and belongs to M8/shell work" — the deferred work F4 names.
The getters derive from `document_url` via `location_url`
(:5000); the `href` getter returns `document_url` as-is
(fragment included since M100, corrected in the M124 wrap-up).

### §2.1 The setter (href ONLY)

Add a setter to the `href` accessor only:

```rust
init.accessor(js_string!("href"), Some(get_href), Some(set_href), attrs);
```

`set_href` (a `native_fn` like the getter, same `state`):

1. Take the assigned value as a string (same coercion the
   other string-taking bindings use — `arg_string`-style; a
   non-string value is stringified, never a throw for the
   coercion itself).
2. Resolve it against the document URL with the existing
   `resolve_url_input(&value, None, state)` (`bindings.rs:4410`
   — resolves against `document_url`, returns
   `Option<VeyraUrl>`). **Unresolvable → no-op**: return
   normally, queue nothing, navigate nowhere (the navigate
   algorithm aborts on an unparseable URL; it does not throw).
3. Queue the navigation with the existing `queue_navigate`
   (`form.rs:779` — pushes a `NavigateAction { url }` onto the
   shared `navigate_actions` queue). The URL queued is the
   resolved absolute URL in href form (`to_href()` — fragment
   included, so the fragment-only path below can see it).
   **Never navigate inline from a binding** — the engine is
   mid-evaluation when JS runs (the M57/M66/M67 rule, stated
   on `NavigateAction` at `runtime.rs:891`).

### §2.2 The drain already does the right thing (verified, not assumed)

`Engine::after_js_for` (`crates/veyra-engine-api/src/lib.rs:2167`)
drains `take_navigate_actions()` (runtime.rs:1593) in call
order, right after the form submissions. For each action it
calls `apply_fragment_only(tab_id, &action.url)` first:

- **Fragment-only** (same document, display forms equal,
  fragments excluded): updates the tab URL + the runtime's
  `document_url` to the href form WITHOUT refetching, and
  (M104) PUSHES a new history entry — the pushState shape
  (same title/html, forward entries truncated, current
  `history.state` carried into the new slot). A same-fragment
  assignment pushes nothing and fires nothing.
- **Anything else**: `navigate_with_body(&action.url, "GET", None)`
  — a normal navigation (fetch, new document, new history
  entry). A same-URL assignment (identical string, fragment
  included) is NOT fragment-only (the display forms differ?
  no — they are equal AND the fragment is equal, so
  `apply_fragment_only` returns... the builder MUST read
  `apply_fragment_only` in full and record which branch a
  byte-identical URL takes, and gate it explicitly — see §4.1
  check 5. The expected Chrome behavior is a reload; the
  milestone is RED if the engine does something else without
  the eval doc saying so).

So the setter needs NO new drain, NO new history code, NO
engine change. The only new Rust is the setter itself.

### §2.3 Spec citations (builder MUST verify from the live standard)

- **HTML Standard §7.10 (The `Location` interface)**: the
  `href` setter steps — navigate this's relevant Document's
  browsing context to the given value. The builder MUST cite
  the exact section(s) in the eval doc (§2.4 below), one line
  per claim, no uncited spec claims (M119/M124 precedent:
  verify from the live standard).
- **Navigate algorithm, fragment navigation**: when the
  target URL differs from the current URL only in the
  fragment, the navigation is a same-document fragment
  navigation (push a history entry, fire `hashchange`, scroll
  to the fragment) — this is the M104 rule the drain already
  implements. Cite the section.
- **`assign()` equivalence**: `location.href = x` behaves as
  `location.assign(x)` (push, not replace) — cite it; this is
  the pin that separates this milestone from `replace()`.

### §2.4 Non-goals

- `location.assign` / `replace` / `reload` METHODS — absent
  entirely today (zero hits in bindings.rs); recorded
  follow-up, NOT M125. (The setter is the navigate; the
  methods are a separate surface.)
- The OTHER Location setters (`hash`, `pathname`, `search`,
  `protocol`, `host`, `hostname`, `port`) — all stay
  getter-only. (`hash` setter is the natural next question
  after this milestone; it is NOT bundled here.)
- `javascript:` URLs — separate milestone, never navigated
  via this setter (if the resolved URL's scheme is
  `javascript:`, the setter MUST no-op; gate it — the engine
  has no `javascript:` execution path and must not gain one
  here).
- Any of the other findings (M126–M130).

### §2.5 Sandbox-realm question (record, do not gate)

`window.location` is built per runtime via `build_location`,
and `queue_navigate` writes the SHARED `navigate_actions`
queue on the shared `HostState`. The builder MUST check
whether a sandbox realm's `location.href` assignment reaches
the same queue (and therefore navigates the tab — the
tab-scoped reading of Location) or a per-realm queue, and
record the answer with the code evidence in the eval doc.
Gate main-realm only; a sandbox divergence is a recorded
follow-up, not a blocker.

## §3. Implementation steps

1. The setter (§2.1) + the §2.3 spec citations in the eval doc
   + the `apply_fragment_only` byte-identical-URL reading (§2.2)
   + the sandbox-realm answer (§2.5).
2. Gates (§4.1): two small driver scripts (BiDi + CDP, in the
   regressions globs), green on the fixed tree; negative
   control (fail on the unmodified tree) recorded.
3. Engine test if the existing harness makes it trivial (check
   how neighboring binding tests are written — e.g. the
   `readystate_anchor.rs` harness M124 used; a `location`
   setter test needs a navigation drain, which may not exist
   in the harness — if no trivial seam exists, the driver
   gates are the proof, record that explicitly in the eval
   doc). Do NOT invent a new harness for this milestone.
4. Full verification battery (§4.2) on the final tree. **Never
   edit sources while the battery runs** (M121 lesson).

## §4. Gates

### §4.1 Gate 1 — location.href assignment navigates, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-location-href-bidi.mjs`
  (in the `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-location-href.mjs`
  (in the `playwright-*.mjs` glob). Local `data:`-URL or
  loopback fixture (no live network): assert, on each driver —
  1. Absolute-URL assignment navigates: `location.href` reads
     the new URL afterwards, `history.length` +1, document
     title is the new page's.
  2. Relative-URL assignment resolves against the document
     URL (e.g. from `/a/page` assign `b` → `/a/b`).
  3. Fragment-only assignment pushes a history entry WITHOUT
     refetching: same document content, `history.length` +1,
     `location.hash` is the new fragment, and a `hashchange`
     event fires (M102).
  4. Same-fragment assignment pushes nothing and fires
     nothing (`history.length` unchanged, no `hashchange`).
  5. Byte-identical URL assignment: record the branch
     `apply_fragment_only` takes (§2.2) and gate the observed
     behavior explicitly (expected: reload-like refetch, no
     extra history entry beyond the reload's — if the engine
     does something else, the gate encodes what it DOES and
     the eval doc says why).
  6. Invalid-URL assignment is a no-op: no navigation, no
     throw, `location.href` unchanged.
  7. Empty-string assignment: pin from the spec (§2.3 — the
     empty string resolves to the document URL itself) and
     gate the pinned behavior explicitly (expected: no-op,
     same-fragment rule — if the spec says otherwise, the
     gate follows the spec and the eval doc cites it).
  8. `javascript:` assignment is a no-op (no navigation, no
     throw, no script execution).
- Negative control: both scripts MUST fail on the unmodified
  tree (assignment is a no-op → checks 1–3 fail); record the
  failure in the eval doc.
- The JS compat scripts (`jscompat-bidi.mjs` / `jscompat-cdp.mjs`)
  already encode the fixed expectation — after this milestone
  their F4 checks pass (expect 70 passed / 2 failed / 8
  deferred); the parent will re-run them as a cross-check, not
  as the gate (they are NOT in the regressions globs).

### §4.2 Gate 2 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing
only); battery default/realtext/nodefault/stub/TND/fuzz/M11;
regressions; raw; Gate 3; modern probes 11/11 both drivers;
old probe 3/3 as-run. **Battery tallies:** if the builder adds
engine tests, the tallies move by exactly that count × 3 phases
(same discipline as M122/M123/M124) — report the exact
numbers; if the delta differs, stop and investigate. If no
engine tests are added, tallies must match M124 exactly
(1569/1589/1569/52, cross-check 4852/47). Regressions move
141 → **143** (the two new scripts: +1 bidi glob, +1 devtools
glob) — verify the count, do not wave it through.

## §5. Risks

- **Navigating inline from a binding:** bounded by §2.1 step
  3 — the setter only queues; the drain runs after JS
  returns. If any test shows a navigation happening
  synchronously inside the evaluate call, the milestone is
  RED.
- **Fragment-only vs full navigation confusion:** bounded by
  §2.2 — the drain already implements the M104 rule and the
  gate checks 3–5 pin each branch. If a fragment-only
  assignment refetches, or a cross-document assignment
  doesn't navigate, the milestone is RED, not "fixed with a
  caveat".
- **Same-URL / empty-string semantics:** the two genuinely
  open pins — resolved by reading `apply_fragment_only` and
  the live standard BEFORE writing the gate (step §3.1), not
  by guessing in the gate.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§132**, ARCHITECTURE **§3.128**.
Eval doc: `docs/LOCATION_HREF_SETTER_EVALUATION.md` (§§0–6 builder,
§7 parent, §8 logs). Builder logs `~/workspace/m125-logs/`;
parent logs `~/workspace/m125-logs-v/`. **Builder logs live in
`m125-logs/`, NEVER in `m125-logs-v/`.** Copy ALL drivers from
`~/workspace/m124-logs-v/` and update the hardcoded `L=` in
EVERY one FIRST, then diff all of them against the previous
milestone's. The `L=` line is `L=$HOME/workspace/m125-logs` —
read the `grep ^L=` output itself before running suites
(M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
