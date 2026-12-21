# M100 — Location surface + fragment plumbing (Phase 5, modern websites)

El gassed M100 2026-11-20 05:20 WIB. This is the fix M99 named:
`window.location` exposes only `href`, so React Router's hash
history throws on its first render and the app never mounts. M100
adds the Location surface and makes fragments survive navigation.

## §0. What is known (parent audit, 2026-11-20)

- `build_location` (`crates/veyra-js/src/bindings.rs:4635`) builds
  the Location object with exactly ONE accessor, `href` (getter
  reads `state.document_url`). `document.location` is `undefined`
  — `location` is set only on the global object
  (bindings.rs:7157-7161); the document proto
  (`build_document_proto`, :3333) has no `location` accessor.
  (The `:5743` "location" accessor is `KeyboardEvent.location`,
  unrelated.)
- `VeyraUrl` (`crates/veyra-core/src/url.rs`) has NO fragment
  field: struct `{raw, scheme, host, port, path, query}` (derives
  Debug/Clone/PartialEq/Eq). `parse_url` cuts the fragment at
  :259-260 (`remainder.split('#').next()`). `resolve` drops
  fragments by design (fragment-only refs return the base URL;
  comment cites "a click on such a link is a same-document
  no-op (M67)"). `to_display()` has no fragment and is "the form
  used for fetching, history and errors" — 47 callers in 11 files.
- `URL.prototype.hash` is hardcoded `""` (bindings.rs:4034-4041,
  comment: "VeyraUrl drops fragments at parse time (see
  veyra-core): `hash` is always \"\" in M8 — documented, not
  faked"). The URL parser otherwise computes every part (E9b).
- `document_url` is set from the tab/history-entry URL via
  `runtime.set_document_url` (engine-api lib.rs:1887/:1929
  pushState/replaceState drains; :1234/:1274/:1330/:1367 document
  creation). On navigation the tab URL comes from the fetch
  result (`resp.final_url`, :3663) — the fetch strips the
  fragment (correct: fragments never go on the wire), and nothing
  re-attaches it. Parent probe (M99 §7.1): navigating to
  `/some/path?x=1#frag` yields `href` WITHOUT `#frag`.
- `resolve_history_url` (bindings.rs:4826-4874) already splits
  the fragment off, resolves the base via `VeyraUrl`, and
  re-attaches `#fragment` to the entry URL — so history entries
  DO carry fragments, and pushState/replaceState DO set
  `document_url` from the fragment-carrying entry URL. Only fresh
  navigations (and traversal, to be verified) lose the fragment.
- `popstate` IS dispatched (runtime.rs:2615 `dispatch_popstate`,
  called from lib.rs:4207 — traversal only, as in browsers;
  pushState correctly does NOT fire it). The Router's hash
  history notifies its own listeners on pushState, so in-app hash
  navigation does not need a browser `popstate`.
- Tests today: `url.rs` has 4 tests; history tests live in
  `crates/veyra-engine-api/tests/history_js.rs` (M57). No
  location tests exist.
- The M99 E1 probe bundle is still present
  (`m89-logs/app.bundle.js`, 236,914 bytes) and reusable.

## §1. Design (pinned — do not re-litigate in the build)

**Parse-level, tightly scoped.** The fragment becomes part of
`VeyraUrl`; `to_display()` does NOT change.

1. `VeyraUrl` gains `fragment: Option<String>`. `parse_url`
   stores it (split on the FIRST '#'; `#` alone → `Some("")`).
   `resolve` applies RFC 3986 §5.3: a fragment-only ref inherits
   path/query and SETS the fragment; a ref with '#' sets its
   fragment; a ref without '#' CLEARS it. `to_display()` stays
   EXACTLY as-is (no fragment — fetch-safe; its 47 callers are
   untouched). New `to_href()`: display + `#fragment` when
   present. It is used ONLY where a document URL is minted
   (document_url assignment sites + the Location `href` getter).
   `PartialEq`/`Eq` are derived, so the fragment joins equality
   — verify no cache or map keys on the struct itself (parent
   audit found none; re-check before building).
2. `document_url` becomes the href form. The navigation path
   carries the requested fragment AROUND the fetch (split before
   fetching, re-attach when minting tab.url / document_url).
   Traversal sets `document_url` from the history entry verbatim
   (entries already carry fragments — verify, do not assume).
   Fragment-only changes (`#foo` links, same-document) update
   `document_url` + the history entry WITHOUT refetching.
3. `build_location`: add getters `hash` (leading '#', `""` when
   absent), `pathname`, `search` (leading '?', `""` when
   absent), `protocol` (trailing ':'), `host`, `hostname`,
   `port` (`""` when absent), `origin` (serialized origin) —
   all derived by parsing `document_url` (which now carries the
   fragment). `href` keeps returning `document_url` as-is (now
   with fragment). `document.location` becomes an accessor on
   the document proto returning the SAME Location object as
   `window.location` (spec identity: `document.location ===
   window.location` — prove it with a probe).
4. `URL.prototype.hash` returns the fragment with leading '#'
   (`""` when absent) instead of the hardcoded `""`. Verify the
   other URL accessors already read the parser (they do per
   E9b — confirm, do not assume).
5. `hashchange` event dispatch is NOT in scope (no such dispatch
   exists in Veyra; record as follow-up). Scroll-to-fragment on
   fragment-only clicks is NOT in scope. `MessageChannel` is NOT
   in scope. `URL.createObjectURL` stays out. Fetch/cache keying
   is untouched (`to_display` unchanged).

## §2. Gates

- **Gate 1 — the fix works.**
  - (a) New gate scripts, BOTH drivers, in the suite glob:
    a Location-surface script (all 8 getters + `document.location
    === window.location` + `URL.hash` on a fragment URL) and a
    hash-navigation script. Suite grows 96 → 98 (or as counted).
  - (b) Mount gate (permanent, both drivers): re-run the M99 E1
    probe shape against the fixed tree — the bundle MUST mount:
    `ROOT-HTML-LEN > 0`, lanes clear, `H1: 1`, zero
    driver-visible errors. (The M95 probe script is scratch;
    the M100 mount gate is a real gate script with its own
    fixture server, in the glob.)
  - (c) Hash-navigation case: load the fixture with `#/active`
    → the active filter renders; in-app navigate to
    `#/completed` (Router pushState) → the completed filter
    renders; back/forward across hash entries keeps the right
    filter (popstate path).
  - (d) Engine tests: `url.rs` fragment tests (parse / resolve
    incl. fragment-only refs / `to_display` fragment-free /
    `to_href` with fragment) + Location tests (getters incl.
    empty-fragment and no-fragment cases, `document.location`
    identity) in `history_js.rs` or a new `location.rs`.
  - (e) No-change audit for the risky neighbors: `to_display`
    callers that mint document URLs must use `to_href` (list
    them); same-document checks that compare `document_url`
    (form.rs:777-781 fragment-only detection) must still behave
    with fragments present; redirect fragment handling
    (veyra-net redirect.rs uses `resolve` — the new resolve
    changes it; the redirect tests must still pass).
- **Gate 2 — battery.** Suite grows by the new tests (count them
  in the report). TND failure-set diff vs M99 must be EMPTY.
  Fuzz 2000/2000, M11 ✓✓, cross-check = M99 + 3×(new tests).
  No other tally moves except the named additions.
- **Gate 3 — regressions unchanged except the suite growth.**
  Regressions 98/98 (or as counted — only the known Wikipedia
  flake may fail, proof as usual), raw 9/9, Gate 3 23/23, probes
  11/11 both drivers, old probe 3/3 (proof as usual).

## §3. Non-goals

- No `MessageChannel`, no clock change, no BiDi tick-loop change
  (M99 eliminated all three).
- No `hashchange` dispatch, no scroll-to-fragment, no
  `URL.createObjectURL`, no change to fetch/cache keying.
- No changes to gate scripts other than the two new ones, no
  changes to any doc except the M100 eval doc.

## §4. Deliverables

- Eval doc `docs/LOCATION_SURFACE_EVALUATION.md` §§0–6
  (builder): §0 what shipped (with the design decision from §1
  and any deviation from it), §1 code map, §2 gates (with the
  (a)–(e) results), §3 the fragment-plumbing proof (probe
  evidence that the fragment survives load navigation,
  pushState/replaceState, and traversal), §4 open items, §5 log
  index. Parent writes §7.
- Logs in `~/workspace/m100-logs/` (builder) and
  `~/workspace/m100-logs-v/` (parent verification). Drivers
  copied from `m99-logs-v/` (or `m98-logs-v/` if M99's are
  missing), `L=` updated in ALL four, diff-verified to differ
  only in `L=`.
