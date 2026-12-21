# M174 — `location.hash` setter + `location.assign` / `replace` / `reload` (chain item 18)

## §1 Goal and scope

Close chain item 18: the last missing `Location` surface. `location.hash`
has a getter only (read-only since M100); `assign`, `replace` and
`reload` do not exist at all on the `Location` object. The fragment
machinery they need already exists — `apply_fragment_only` (M104)
pushes a fragment entry and fires `hashchange`, the drain arm
(`engine-api lib.rs:2363`) tries it before every full navigation,
`history.replace_current` exists (`veyra-core/src/history.rs:60`),
and the engine has a reload path (`reload_with_loader`, engine-api
`lib.rs:6301`, the same path CDP `Page.reload` uses).

### §1.1 IN — `location.hash` setter

- Strip a single leading `#` from the value, parse it as a fragment
  against a copy of the current URL (fragment state), navigate to the
  copy via the existing queued-`NavigateAction` → drain path (so a
  fragment change goes through `apply_fragment_only`: push + carry
  `history.state` + `hashchange` with full-href old/new URLs).
- Spec step 8 bailout: when the parsed fragment equals the current
  fragment, return without queuing anything (no push, no
  `hashchange`). This bailout is specific to the hash setter — it does
  NOT apply to `href` / `assign`.
- Empty string is NOT special-cased (unlike `<a>`/`<area>`): setting
  `""` removes the fragment and navigates (fires `hashchange`).
- Never navigate inline from the binding: queue only; the engine drain
  navigates (the M125 rule).

### §1.2 IN — `location.assign(url)`

- Identical to the M125 `href` setter: resolve against the document
  URL, `SyntaxError` on unparseable input, `javascript:` never
  queues, queue a push `NavigateAction`. (The `href` setter steps are
  `Location`-object navigate = `assign()` per the M125 code comment.)
- Byte-identical URL: stays the M125 pinned no-op deviation (Chrome
  reloads, Veyra no-ops, M125 gate check 5). M174 does NOT change it;
  explicit reload is `reload()`.

### §1.3 IN — `location.replace(url)`

- Same parse / `SyntaxError` / `javascript:` rules as `assign`.
- Navigates with REPLACEMENT: no new history entry, `history.length`
  unchanged, the current entry is replaced (its `history.state` is
  kept — replace does not clear state).
- Fragment-only replace: the current entry's fragment is replaced in
  place (no new entry, length unchanged) and `hashchange` fires when
  the fragment changed. `apply_fragment_only` always PUSHES, so the
  builder needs a replace variant of that path (a `replace` flag on
  `NavigateAction`, or a separate action — builder's choice, recorded
  in §4).
- `replace` intentionally has no security check per the spec note.

### §1.4 IN — `location.reload()`

- Reloads the current page: re-fetch / re-run the document, NO new
  history entry, NO `hashchange`, fragment preserved (the current URL,
  fragment included, is what reloads).
- Wired to the engine reload path (`reload_with_loader` /
  `navigate_network_no_push` for http(s)), the same path CDP
  `Page.reload` uses — a new queued action (or a `reload` flag on
  `NavigateAction`; builder's choice, recorded in §4).
- Takes no arguments in the modern IDL; extra arguments are ignored
  per WebIDL (`reload(true)` behaves like `reload()`).

### §1.5 OUT

- The other `Location` setters (`protocol`, `host`, `hostname`,
  `port`, `pathname`, `search`) stay getter-only — a later item.
- `URL.prototype.hash` setter (URL Standard, different object) —
  follow-up, not this item.
- `location.ancestorOrigins` — not in Veyra, not this item.
- Fragment scrolling (scroll to the element with the matching id on
  fragment navigation) — Veyra does not scroll on fragment navigation
  today (same for anchor clicks, pre-existing); follow-up, not gated.
- The M125 byte-identical-reload deviation for `href` / `assign`
  (Chrome reloads, Veyra no-ops, M125 gate check 5 pin) — NOT
  changed by M174; `reload()` is the explicit reload.
- Cross-origin `Location` access (`SecurityError` on `assign` step 2)
  — not observable in Veyra: no cross-origin `Location` objects
  exist (single-origin per tab). Recorded as a pinned non-gap, not a
  build item.

## §2 Live HTML Standard text (parent's read, 2026-12-07)

Crawled `html.spec.whatwg.org/multipage/nav-history-apis.html`
§7.2.4, 2026-12-07 16:49 UTC.

- `hash` getter: fragment null or empty → `""`; else `"#"` + fragment.
- `hash` setter steps: (1) document null → return; (2) document's
  origin not same origin-domain with the entry settings object →
  `SecurityError`; (3) `copyURL` = copy of this's URL; (4)
  `thisURLFragment` = copyURL's fragment or `""`; (5) `input` = given
  value with a single leading `#` removed, if any; (6) set copyURL's
  fragment to `""`; (7) basic URL parse `input` with copyURL as url
  and fragment state as state override; (8) **if copyURL's fragment
  is `thisURLFragment`, return** — "necessary for compatibility with
  deployed content, which redundantly sets `location.hash` on scroll.
  It does not apply to other mechanisms of fragment navigation, such
  as the `location.href` setter or `location.assign()`"; (9)
  `Location`-object navigate to `copyURL`. The hash setter does NOT
  special-case the empty string.
- `assign(url)` steps: (1) document null → return; (2) not same
  origin-domain → `SecurityError`; (3) encoding-parse `url` relative
  to the entry settings object; (4) failure → `SyntaxError`;
  (5) `Location`-object navigate to the record.
- `replace()` "intentionally has no security check" (spec note);
  steps are the assign parse with a replacement navigation.
- `reload()`: "Reloads the current page."
- `href` setter "intentionally has no security check."

## §3 Verification targets

- Gate: paired scripts `puppeteer-location-hash-reload-bidi.mjs`
  (BiDi) + `playwright-location-hash-reload.mjs` (CDP), same 16
  checks, each check passing only when the behavior holds on its
  driver. Expected: **16/16, negctl 0/15** vs the M173 binary, with
  check 3 non-discriminating (see §4).
- Gates-prev: M153 44/44, M163 13/13, M164-raw 12, M164 2, M165 10/10,
  M166 14/14, M167 14/14, M168 17/17, M169 17/17, M170 28/28,
  M171 18/18, M172 18/18, M173 15/15 + 3/3, M120 BiDi/CDP/raw green,
  cors-fetch 32/32.
- Battery vs M173 parent baseline (default 1918/0, realtext 1938/0,
  nodefault 1918/0, stub 83/0, TND 104/47 set-identical, fuzz
  2000/2000, M11 hashes unchanged): no count may fall, no new
  failure outside the canonical TND 47.
- Regressions **242/242** (240 + the two new gate scripts), raw 17/17,
  Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib
  (`veyra-js` 352 + workspace 995 = 1347 baseline, counts may only
  grow), matrix **199 rows / 89 VERIFIED** (one new row, counted
  independently in `.md` and JSON), CDP 92/16 (no protocol change).
- Probes (parent-run): modern BiDi 34/36, modern CDP 34/36, old 3/3
  (M173 baseline; the two modern failures are the known site-side TLS
  cert rejections).
- Binaries: debug + release shas reproduced exactly by the parent's
  touch-forced rebuild.

## §4 Gate design (16 checks)

Every check runs on a served test page (local HTTP server, same as
M125/M160 gates) so `assign`/`replace`/`reload` exercise real
navigation. Checks 1–7 hash, 8–11 assign, 12–14 replace, 15–16 reload.

1. `location.hash = "section2"` on a page at `#section1` →
   `location.hash === "#section2"`, `location.href` ends `#section2`,
   `history.length` +1.
2. `hashchange` fires on the hash set, with `oldURL`/`newURL` the
   full href forms.
3. Same-fragment set (`location.hash = location.hash`) → no history
   growth, no `hashchange` (spec step 8). NON-DISCRIMINATING: the old
   binary has no setter, so the assignment is a silent sloppy-mode
   no-op and the check passes vacuously there too — a regression pin,
   not a discriminator.
4. `location.hash = ""` → fragment removed, `href` has no `#`,
   `hashchange` fires (empty string NOT special-cased).
5. `location.hash = "a b"` → fragment percent-encoded in `href`
   (`#a%20b`); `location.hash` returns the encoded form.
6. `location.hash = "nohash"` (no leading `#`) → `hash === "#nohash"`.
7. Hash set changes the hash AND `history.state` (set earlier via
   `pushState`) survives the fragment push — bundled so the check is
   discriminating (the state half alone would pass vacuously on the
   old binary).
8. `location.assign("/page2")` → navigates, `history.length` +1, new
   document loaded (`document.title` is page2's).
9. `location.assign(location.href)` (byte-identical) → no-op: no
   reload, no push, no `hashchange` (M125 pinned deviation, carried).
10. `location.assign("http://bad url")` → `SyntaxError`.
11. `location.assign("javascript:alert(1)")` → no navigation, no
    alert.
12. `location.replace("/page2")` → navigates, `history.length`
    UNCHANGED, and `history.back()` lands on the page before the
    replaced entry (the replaced entry is gone).
13. `location.replace("#frag")` fragment-only → URL changes, length
    unchanged, `hashchange` fires.
14. `location.replace("javascript:alert(1)")` → no navigation.
15. `location.reload()` after a DOM mutation (script changed
    `document.title`) → title returns to the served title (document
    re-ran), `history.length` unchanged, no `hashchange`.
16. `location.reload(true)` → same as `reload()` (extra arg ignored).

Negctl expectation (to be VERIFIED by live probe on the M173 binary,
not trusted from this plan — the M173 lesson: the plan's negctl set
was wrong twice): discriminating 15 checks {1, 2, 4, 5, 6, 7, 8, 9,
10, 11, 12, 13, 14, 15, 16}; nondiscriminating [3]. Rationale: the
old binary has no hash setter (sloppy-mode assignments silently
no-op, so checks 1, 2, 4, 5, 6, 7 fail) and no `assign`/`replace`/
`reload` methods at all (calls throw `TypeError`, so checks 8–16
except 3 fail); check 3 passes vacuously on both.

## §5 Expected deviations

- **D1 (plan): byte-identical `href` / `assign` is a no-op, not a
  reload.** Chrome reloads; Veyra no-ops (M125 §2.2, gate check 5
  pin, carried into M174 check 9). A source tag on `NavigateAction`
  (distinguishing a setter/assign from an anchor click) is the
  follow-up if the setter ever needs to reload. `reload()` is the
  explicit reload and is NOT affected by this deviation.
- **D2 (plan): fragment scrolling is not implemented.** Fragment
  navigation updates the URL, history and `hashchange` but does not
  scroll to the element with the matching id (same for anchor clicks,
  pre-existing). Follow-up, not gated.
- **D3 (plan): `assign`'s `SecurityError` step is not observable.**
  Veyra has no cross-origin `Location` objects; the check can never
  fire. Pinned non-gap, not a build item. (`href` and `replace`
  intentionally have no security check per the spec.)
- **D4 (plan): `reload()` on `about:blank` / non-http(s) URLs.**
  The engine reload path falls back to re-rendering the current
  entry's html for non-http(s) (see `reload_with_loader`); the gate
  covers reload on a served http page (check 15) and pins
  `about:blank` reload as no-crash / URL-unchanged only.
- **D5 (plan): load-time replace.** M125 §5: "Veyra always pushes.
  Only observable for assignments made while the document is still
  loading; gates run on loaded pages." Unchanged by M174; `replace()`
  is the explicit replacement API.

## §6 Follow-ups (not this milestone)

- The other `Location` setters (`protocol`, `host`, `hostname`,
  `port`, `pathname`, `search`).
- `URL.prototype.hash` setter.
- `location.ancestorOrigins`.
- Fragment scrolling (D2).
- Byte-identical reload for `href` / `assign` via a source tag on
  `NavigateAction` (D1).
- `document.write` Tier 2 (standing alternative, El's pick at each
  milestone choice).
