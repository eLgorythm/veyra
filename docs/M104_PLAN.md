# M104 — Fragment-only anchor clicks PUSH a history entry

## §0. Context

M100 shipped fragment-only navigation as an in-place update
(`apply_fragment_only`, `crates/veyra-engine-api/src/lib.rs:1780`):
tab URL + current history entry + live `document_url` all updated
to the href form, no refetch. The doc comment on that function
records the deviation explicitly: *"A fragment-only change
updates the CURRENT entry rather than pushing a new one —
browsers push a new entry, so this is a documented deviation,
recorded as a follow-up."* M102 added `hashchange` dispatch on
top of the same path (fires only when the fragment actually
changes). This milestone retires the deviation: a fragment-only
anchor click pushes a new history entry, exactly like a browser.

Baselines (M103, parent-verified): battery 1458/1478/1458/52,
TND 73/47, fuzz 2000/2000, cross-check 4519/47; regressions
109/109, raw 9/9, Gate 3 23/23, probes 11/11 both, old probe 3/3.
BiDi methods 38. Pin: puppeteer-core 25.18.1, playwright-core
1.65.0.

## §1. Goal

After M104, clicking an anchor whose href resolves to the same
document with a different fragment:

1. PUSHES a new history entry (same title/html as the current
   document — the pushState shape, `lib.rs:1914` — not a reload);
2. increments `history.length` by 1, visible to JS immediately;
3. preserves `history.state` (a fragment navigation carries the
   current entry's state, like Chrome);
4. drops any forward entries (the `History::push` truncate rule);
5. still fires `hashchange` with full-href `oldURL`/`newURL`
   (M102 rule unchanged) and still fires NO `popstate`
   (popstate is traversal-only, M57);
6. still does NOT refetch (same document, JS state survives);
7. updates the driver-visible URL (`page.url()` on both drivers
   — via the existing `NavigatedWithinDocument` /
   `browsingContext.historyUpdated` path, which already fires for
   same-document URL changes; verify, don't re-implement);
8. makes `back()` / `forward()` / `history.go()` walk the
   fragment entries, firing `popstate` + `hashchange` on each
   fragment-only traversal (the M102 landing site,
   `lib.rs:4290-4330`, already does this — verify with gates,
   don't re-implement).

A click to the SAME fragment pushes NOTHING and fires nothing
(consistent with the M102 hashchange rule; whether Chrome pushes
on a same-fragment click is a recorded spec question, §4).

## §2. Design

### §2.1 The change (one function, `apply_fragment_only`)

Replace `tab.history.replace_current(...)` with
`tab.history.push(...)` — same entry shape (url = href,
title/html carried from the current entry). Everything else in
the function stays: the `to_display()` same-document check,
`tab.url = href`, `runtime.set_document_url(href)`, the M102
hashchange rule (`target.fragment != current.fragment`).

Three additions, all following the `PushState` arm
(`apply_history_action`, `lib.rs:1907-1960`) line by line:

- **State slot.** After the push, `sync_history_states(tab_id)`
  (the M57 helper — resizes the per-tab state vector, new slots
  `None`), then set the NEW slot to a clone of the entry's state
  BEFORE the push (capture it first via `history_state_for`).
  Fragment navigation preserves `history.state`; a `None` slot
  would silently clear it.
- **Length.** `runtime.set_history_length(new_len)` after the
  push, same call the PushState arm makes. Without it the live
  runtime reports the stale length.
- **No popstate.** Nothing to add — the function never fired it.

### §2.2 What must NOT change

- `History::push` itself (the truncate rule, the M47 HTML cap,
  `MAX_HISTORY_HTML_ENTRIES`) — reused untouched. Note the
  consequence: each pushed fragment entry carries a clone of the
  document HTML (the pushState shape); the M47 cap bounds
  retained HTML to 20 entries, so a long fragment-click session
  costs no more than a long pushState session.
- The traversal landing site (`navigate_to_history_entry_with_loader`
  → `dispatch_popstate` + fragment-only `dispatch_hashchange`) —
  reused untouched; the gates prove it walks fragment entries.
- `NavigatedWithinDocument` / `historyUpdated` emission — the
  actor detects same-document URL changes from the tab URL
  snapshot; the tab URL still changes, so both should still
  fire. If either does NOT fire for a fragment push, that is a
  bug in this milestone's scope (the driver-visible URL is a
  §1 acceptance criterion), not a pre-existing gap.
- `URL.href` / `toString` still omit the fragment (M100 §4
  deviation, NOT this milestone). Gates must assert fragment
  URLs via `page.url()` / `location.href` (the M100 Location
  getters, which include the fragment) — never via
  `new URL(...).href`.

### §2.3 Traps

- The fragment click arrives as a deferred `NavigateAction`
  drained in `after_js_for` (M100); the drain runs AFTER the
  `evaluate` that clicked returns — gates must settle (~600 ms)
  + run a dummy evaluate before reading page state (the M102
  parent-probe lesson).
- Traversal checks need a POLL loop (up to ~5 s), not a single
  settle — a traversal is a real document (re)load, so page-side
  logs reset; use the localStorage-log pattern from
  `hashchange.rs` (`/hist-a` / `/hist-b` pages) for
  popstate/hashchange assertions across traversals.
- `history.length` differs by driver on a fresh tab (CDP 2 /
  BiDi 1 / engine 1 — M102 §4, pre-existing): gates assert
  RELATIVE deltas (+1 per push), never absolute fresh-tab
  lengths.
- Same-fragment click: no push, no hashchange. Gate it.
- `location.hash` assignment is OUT of scope: the accessor is
  getter-only today (`bindings.rs:4284`, setter `None`) — a
  separate gap, named in §4.

## §3. Gates

### §3.1 Engine tests (new file `fragment_push.rs`, js-gated like `hashchange.rs`)

Follow the `hashchange.rs` precedent (`#![cfg(feature =
"network")]`, `TestServer`, localStorage logs). At least:

1. fragment click pushes: length +1, `location.href` new
   fragment, `history.state` preserved (set one via pushState
   first, then click), JS variable set before the click still
   alive after (no refetch).
2. three fragment clicks → length +3; `back()` → previous
   fragment (popstate + hashchange logged in localStorage);
   `forward()` → next fragment; click after going back drops
   forward entries (length reflects the truncation).
3. same-fragment click: length unchanged, no hashchange logged.
4. `back()` across a fragment entry then a full-document entry
   (traversal to a different document fires popstate but NO
   hashchange — the M102 rule).

New tests are js-gated (`cfg(feature = "js")` / the network
gate file pattern) so the TND set stays at 47.

### §3.2 Gate 1 — new scripts (both drivers, same fixture)

- `crates/veyra-devtools/tests/client/cdp-fragment-push.mjs`
- `crates/veyra-bidi/tests/client/puppeteer-fragment-push-bidi.mjs`

Fixture: one page with three fragment anchors (`#a`, `#b`,
`#c`) + a same-fragment anchor + a marker the script can read
to prove no refetch (a JS counter incremented on load, plus a
`history.state` set via pushState before clicking). Steps
(assert each, count OK-lines):

1. Load, record `history.length` baseline (relative).
2. Click `#a` → length +1, `page.url()` ends `#a`,
   `location.href` ends `#a`, `history.state` unchanged,
   hashchange logged with oldURL (no fragment) / newURL (`#a`),
   load counter still 1 (no refetch).
3. Click `#b`, `#c` → length +3 total.
4. Click `#c` again (same fragment) → length unchanged, no
   new hashchange.
5. `history.back()` (poll up to 5 s) → URL `#b`, popstate +
   hashchange logged (old `#c`, new `#b`).
6. `history.back()` → URL `#a`; `history.forward()` → `#b`.
7. `history.back()` twice → base (no fragment); click `#d` →
   forward entries dropped (length = baseline + 2: base, `#a`,
   `#d` — assert by relative length, not absolute).
8. `history.state` still the pushState value after every step.

Both scripts must pass with the SAME step list. The
regressions driver globs `cdp-*.mjs` + `puppeteer-*.mjs`, so
these two scripts grow the suite 109 → 111 automatically —
account for that in the battery/cross-check math (suite 109 →
111, engine tests +N → battery js phases +N each, cross-check
+3N).

### §3.3 Gate 2 — battery + fuzz + M11 (unchanged drivers)

Copy ALL drivers from `m103-logs-v/` into `m104-logs/`,
update `L=` in EVERY one FIRST, diff all against the previous
milestone's. `--no-fail-fast` everywhere. Expect: default /
realtext / nodefault each +N (new engine tests), stub 52/0,
TND 73/47 with an EMPTY name-set diff vs M102, fuzz 2000/2000,
M11 ✓✓, cross-check 4519 + 3N.

### §3.4 Gate 3 — regressions + raw + gate3 + probes

Regressions must be 111/111 (109 + the 2 new scripts); the
M102 hashchange gates and M100 location gates must stay green
(they pin the behavior this milestone builds on). Raw 9/9,
Gate 3 23/23, probes 11/11 both, old probe 3/3.

## §4. Deviations, open questions, follow-ups (NOT this milestone)

- Same-fragment click: no push (this milestone's rule). Whether
  Chrome pushes an entry on a same-fragment click is
  unverified from here — record the answer as a spec question
  in the eval if evidence turns up, don't change the rule.
- Scroll-to-fragment on click (browsers scroll to the element
  with the matching id): NOT in scope — no scrolling change.
- `location.hash` setter: getter-only today; assignment is a
  no-op. Separate gap.
- `HashChangeEvent` constructor (M102), `URL.href`/`toString`
  omitting the fragment (M100), `final_fragment` on redirect
  (M100) — all still open, untouched.
- Inline `onclick` not wired (M103 §7.4), BiDi late
  `waitForSelector` fails for all selectors (M103 §7.4) —
  still open, untouched.

## §5. Deliverables

- Code + engine tests (`fragment_push.rs`) + the two Gate 1
  scripts, all green per §3.
- `docs/FRAGMENT_PUSH_EVALUATION.md` §§0–6 (plan, design,
  vetting of the Chrome-behavior claims that could be checked,
  deviations, gate tallies with log-file paths). §7 is parent
  only — leave the placeholder.
- Logs in `~/workspace/m104-logs/` (builder) with the
  `m103-logs/` layout: battery, regressions, raw, gate3, gates.
