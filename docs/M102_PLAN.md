# M102 — `hashchange` dispatch (Phase 5, modern websites)

El gassed M102 2026-11-20 09:10 WIB ("Gas" — the candidate named
at the end of the M101 report). The `window.onhashchange`
accessor already exists (M101 table row) and stores its handler
in `window_listeners` — it fires as soon as something dispatches
the event. Nothing dispatches it today (M100 §4).

## §0. What is known (parent audit, 2026-11-20)

- Fragment-only anchor clicks go through
  `apply_fragment_only` (lib.rs:1780), called from the drain
  (:1762): tab URL + current history entry + live runtime
  `document_url` update in place, NO refetch, NO event. Both
  URLs are known there (`current_url` = old, `href` = new).
  The fragment-only change still updates the CURRENT entry
  rather than pushing (M100 deviation — NOT this milestone).
- Traversal lands at lib.rs:4240-4280: after the traversal
  lands on the requested entry (`landed == index`),
  `dispatch_popstate` fires for EVERY traversal (M57 comment).
  `hashchange` belongs at the same site, but ONLY when the
  traversal was fragment-only (same display form, different
  fragment) — a traversal to a different document loads fresh
  and fires no `hashchange`.
- `dispatch_popstate` (runtime.rs:2637) is the template:
  `EventState::new("popstate", false, false, false)` →
  `wrap_event` → set own-property (`"state"`) → 
  `dispatch_event_at_window` → `drain_staging()`. No
  `HashChangeEvent` exists anywhere in the tree (only the
  `onhashchange` accessor name).
- `pushState`/`replaceState` fire NO events (M100 hash-gate
  spec-negative, proven against the bundle). `location.hash`
  has no setter (Location setters do not exist at all).

## §1. Design (pinned — do not re-litigate in the build)

1. **New `dispatch_hashchange(&mut self, old_url: &str, new_url: &str)`** in runtime.rs, mirroring `dispatch_popstate`
   exactly: plain `Event` named `"hashchange"` (not
   cancelable, does not bubble) with `oldURL` / `newURL`
   own-properties set to the full href forms (fragment
   included) — the `popstate` `state` own-property pattern.
   No `HashChangeEvent` constructor (recorded deviation,
   same as `popstate`'s plain-Event treatment). Dispatch
   through `dispatch_event_at_window`, then `drain_staging()`.
   The `window.onhashchange` handler and `addEventListener`
   listeners both fire through the existing path — no
   dispatch changes.
2. **Fire rule — only when the fragment actually changes**
   (old fragment != new fragment, comparing the parsed
   `VeyraUrl.fragment` values; `None` vs `Some("")` count
   as different). Same-fragment clicks fire NOTHING.
3. **Two call sites, both in lib.rs:**
   - (a) `apply_fragment_only`: when the in-place update
     happens AND the fragment changed, call
     `dispatch_hashchange(&current_url, href)` on the tab's
     runtime after `set_document_url`. (The old URL is the
     pre-update `current_url`; the new URL is `href`.)
   - (b) Traversal landing site (next to the
     `dispatch_popstate` call): capture the pre-traversal
     entry URL before the traversal runs; after landing
     (`landed == index`), if the old and new URLs have the
     same display form but different fragments, call
     `dispatch_hashchange(old, new)`. `popstate` keeps
     firing for every traversal, unchanged.
4. **Spec-negatives (gate asserts them):** `pushState` /
   `replaceState` with a fragment change fire NO
   `hashchange`; a same-fragment click fires NO
   `hashchange`; a fragment-only click that removes the
   fragment (`#frag` → no fragment) DOES fire (fragment
   changed from `Some` to `None`).

## §2. Gates

- **Gate 1 — the event fires, with the right payloads.**
  - (a) Two NEW gate scripts (CDP + BiDi) in the suite glob:
    `cdp-hashchange.mjs`, `puppeteer-hashchange-bidi.mjs`.
    Fixture page with fragment links (reuse the M100
    hash-navigation fixture approach). Assert, on BOTH
    drivers: fragment-only anchor click dispatches
    `hashchange` at the window with `oldURL` / `newURL`
    equal to the full href forms (old WITH the old fragment,
    new WITH the new fragment); the event fires through
    BOTH `addEventListener("hashchange")` AND
    `window.onhashchange = ...` (set before the click);
    traversal `back()` across fragment-differing entries
    fires `hashchange` (and `popstate` too); traversal
    across same-fragment entries fires `popstate` but NOT
    `hashchange`; `pushState` to a different fragment fires
    NO `hashchange` (spec-negative); a same-fragment click
    fires NO `hashchange`; removing the fragment (`#frag`
    → plain URL) DOES fire.
  - (b) Engine tests: new
    `crates/veyra-engine-api/tests/hashchange.rs` — the
    same matrix at engine level (fragment-only click
    dispatches with oldURL/newURL; traversal
    fragment-change dispatches; traversal same-fragment
    does not; pushState does not; `onhashchange` handler
    fires; same-fragment click does not).
  - (c) No-change audit: the `history_js.rs` `popstate`
    tests still pass unmodified; the M100 hash-navigation
    gate scripts still pass unmodified (their pushState +
    synthetic-`popstate` semantics are unchanged).
- **Gate 2 — battery.** Suite grows by the new tests (count
  them in the report). TND failure-set diff vs M101 must be
  EMPTY. Fuzz 2000/2000, M11 ✓✓, cross-check = M101 + 3×(new
  tests). No other tally moves except the named additions.
- **Gate 3 — regressions unchanged except the suite growth.**
  Regressions 106/106 (104 + 2 new scripts; only the known
  Wikipedia flake may fail, proof as usual), raw 9/9, Gate 3
  23/23, probes 11/11 both drivers, old probe 3/3.

## §3. Non-goals

- No fragment-only clicks pushing a new history entry (the
  M100 deviation stands — a separate milestone if El wants
  it). No `HashChangeEvent` constructor. No `hashchange`
  on `pushState`/`replaceState` (spec-negative, gated).
  No Location setters (`location.hash = ...` stays absent).
  No changes to the `popstate` dispatch or the M100
  hash-navigation gate scripts.
- No changes to gate scripts other than the two new ones,
  no changes to any doc except the M102 eval doc.

## §4. Deliverables

- Eval doc `docs/HASHCHANGE_EVALUATION.md` §§0–6 (builder):
  §0 what shipped (dispatch sites + fire rule), §1 code map,
  §2 gates, §3 the spec-negative proofs, §4 open items, §5
  log index. Parent writes §7.
- Logs in `~/workspace/m102-logs/` (builder) and
  `~/workspace/m102-logs-v/` (parent verification). Drivers
  copied from `~/workspace/m101-logs/`, `L=` updated in ALL
  four, diff-verified to differ only in `L=`.
