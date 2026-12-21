# M124 — `URL.href` (and `toString`) drop the fragment (2026-11-22)

## §0. Summary

Testing #3 (JS compat, Finding F3) proved a WHATWG URL violation:
`new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href` returns
`https://example.com:8080/p/a/th?q=1&r=2` — no `#frag` — while `.hash`
correctly returns `#frag`. All other URL components parse correctly.

Root cause (parent-verified): the `URL.prototype.href` getter returns
`VeyraUrl::to_display()`, which DELIBERATELY excludes the fragment
(it is the fetch-safe form, M100). The fragment-including form already
exists — `VeyraUrl::to_href()` (`crates/veyra-core/src/url.rs:58`,
unit-tested) — and is already used by the Location `href` getter.
The fix is the same one-token change at every JS-visible URL
serialization point; every fetch/cache/hook call site keeps
`to_display()`.

## §1. Problem + evidence

- Finding F3 (`docs/JAVASCRIPT_COMPATIBILITY_RESULTS.md`, §I/F,
  verified by the testing-side parent): BiDi and CDP both
  `68 passed / 4 failed / 8 deferred` with F3 failing identically.
  Repro (from `jscompat-bidi.mjs:293-295`, `jscompat-cdp.mjs` mirror):
  `new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href`
  `=== 'https://example.com:8080/p/a/th?q=1&r=2#frag'` is FALSE on
  both paths (actual: no `#frag`).
- The JS compat scripts already encode the fixed expectation: the
  composite URL check (`jscompat-bidi.mjs:290-291`) accepts either
  form today (pre-fix tolerance), and the strict `hrefFrag` check
  (:293-295) is the failing one. After this fix both branches take
  the `#frag` form.
- Spec (URL Standard, "URL serializer"): serialization of a URL
  includes the fragment (`#fragment`, including a bare `#` for an
  empty fragment). `URL.prototype.href` and `URL.prototype.toString`
  both return the serialization; `HTMLAnchorElement.href` and
  `HTMLImageElement.src` IDL getters likewise return the resolved
  URL's serialization. The builder MUST cite the exact URL Standard
  section(s) in the eval doc (§2.4 below) — one line per getter, no
  uncited spec claims (M119 precedent: verify from the live standard).

## §2. Design (as audited by the parent)

All in `crates/veyra-js/src/bindings.rs`. Change `to_display()` →
`to_href()` at exactly these four JS-visible serialization points:

| # | Location | Current | Notes |
|---|---|---|---|
| 1 | `URL.prototype.href` getter, `build_url_proto` (:4319) | `this_url(this)?.borrow().to_display()` | The F3 finding itself. |
| 2 | `URL.prototype.toString`, same proto (:4402) | `this_url(this)?.borrow().to_display()` | WHATWG: `toString()` returns the same serialization as `href`. Same bug, same token. |
| 3 | `HTMLAnchorElement.href` getter (:2387) | `url.to_display()` on the resolved attribute URL | Same serialization rule; JS-visible only (Rust navigation reads the attribute directly, not this getter — verify with a grep before changing). |
| 4 | `HTMLImageElement.src` getter (:2291) | `url.to_display()` on the resolved attribute URL | Same rule; JS-visible only. |

**DO NOT CHANGE** (fetch-safe form — fragment must never reach the wire):

- `img_src_url` (:2263) — feeds the image FETCH path.
- `Location` getters — already `to_href()` (M100); verify, do not touch.
- Fetch/hook/cache sites: `:4783`, `:4897`, `:4948`, `:5322` (and any
  other `to_display()` caller outside the four above — the builder
  MUST grep all `to_display()` callers in `bindings.rs` and list the
  verdict for each in the eval doc: changed (one of the four) or
  untouched (with the one-line reason)).

`VeyraUrl::to_href()` itself is unchanged (already unit-tested:
`url.rs:398, 418, 423` — fragment, empty fragment, multi-`#`).

### §2.1 Non-goals

- `location.href` SETTER (F4 — M125, separate milestone).
- Anchor/img navigation behavior, `URLSearchParams`, `URL` setters
  (`hash`/`search`/etc. — `search` already has a setter; `hash`
  setter is a separate question, NOT this milestone).
- Any of the other findings (M125–M130).

## §3. Implementation steps

1. The four one-token changes (§2 table) + the §1 spec citations in
   the eval doc. Verify by grep that no Rust-internal caller reads
   the anchor `href` / img `src` IDL getters for navigation/fetch
   (they must read the attribute or `img_src_url`).
2. Gates (§4.1): two small driver scripts (BiDi + CDP, in the
   regressions globs), green on the fixed tree; negative control
   (fail on the unmodified tree) recorded.
3. Engine test if the existing harness makes it trivial (e.g. a
   `veyra-js` test evaluating `new URL(...).href` — check how
   neighboring binding tests are written; do NOT invent a new harness
   for this milestone). If no trivial seam exists, the driver gates
   are the proof — record that explicitly in the eval doc.
4. Full verification battery (§4.2) on the final tree. **Never edit
   sources while the battery runs** (M121 lesson).

## §4. Gates

### §4.1 Gate 1 — URL serialization, permanent regressions (driver)

- `crates/veyra-bidi/tests/client/puppeteer-url-href-bidi.mjs`
  (in the `puppeteer-*.mjs` glob) and
  `crates/veyra-devtools/tests/client/playwright-url-href.mjs`
  (in the `playwright-*.mjs` glob). Local `data:`-URL or loopback
  fixture (no live network): assert, on each driver —
  1. `new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href`
     `=== 'https://example.com:8080/p/a/th?q=1&r=2#frag'`.
  2. `new URL(...).toString()` returns the same string.
  3. An `<a href="...#frag">` element's `.href` includes `#frag`.
  4. An `<img src="...#frag">` element's `.src` includes `#frag`.
  5. A URL WITHOUT a fragment serializes unchanged (no trailing `#`
     invented): `new URL('https://example.com/a').href ===
     'https://example.com/a'` (and an empty-fragment URL keeps its
     bare `#`: `new URL('https://example.com/a#').href` ends `#`).
  6. Sanity: a fetch/navigation to a `#frag` URL still works
     (fragment never reaches the wire — assert the page loads and
     the title reads; the wire side is covered by the unchanged
     `to_display()` fetch sites).
- Negative control: both scripts MUST fail on the unmodified tree
  (assertions 1–4 fail); record the failure in the eval doc.
- The JS compat scripts (`jscompat-bidi.mjs` / `jscompat-cdp.mjs`)
  already encode the fixed expectation — after this milestone their
  F3 checks pass; the parent will re-run them as a cross-check, not
  as the gate (they are NOT in the regressions globs).

### §4.2 Gate 2 — full parent verification suite (parent runs these)

Builds debug + release exit 0 (warnings = the 3 pre-existing only);
battery default/realtext/nodefault/stub/TND/fuzz/M11; regressions;
raw; Gate 3; modern probes 11/11 both drivers; old probe 3/3 as-run.
**Battery tallies:** if the builder adds engine tests, the tallies
move by exactly that count × 3 phases (same discipline as M122/M123)
— report the exact numbers; if the delta differs, stop and
investigate. If no engine tests are added, tallies must match M123
exactly (1568/1588/1568/52, cross-check 4849/47). Regressions move
138→139 (M123's gate) → **141** (the two new scripts: +1 bidi glob,
+1 devtools glob) — verify the count, do not wave it through.

## §5. Risks

- **Fragment leaking into a fetch URL:** bounded by §2 — every
  fetch/cache/hook site keeps `to_display()`; the gate's check 6
  plus the full battery/probes cover it. If any fetch regresses,
  the milestone is RED, not "fixed with a caveat".
- **Anchor/img getters feeding navigation internally:** the builder's
  §3.1 grep must prove they are JS-visible only before changing
  them. If EITHER is read by Rust code for navigation, that getter
  stays `to_display()` and is recorded as a follow-up with the
  call-site evidence — do not change it blindly.

## §6. Wrap-up numbers

Next free: ENGINE_DECISIONS **§131**, ARCHITECTURE **§3.127**.
Eval doc: `docs/URL_HREF_FRAGMENT_EVALUATION.md` (§§0–6 builder, §7 parent,
§8 logs). Builder logs `~/workspace/m124-logs/`; parent logs
`~/workspace/m124-logs-v/`. **Builder logs live in `m124-logs/`, NEVER
in `m124-logs-v/`.** Copy ALL drivers from `~/workspace/m123-logs-v/`
and update the hardcoded `L=` in EVERY one FIRST, then diff all of
them against the previous milestone's. The `L=` line is
`L=$HOME/workspace/m124-logs` — read the `grep ^L=` output itself
before running suites (M119/M120/M121/M122 lesson).

## §7. [PARENT — to be written by the parent agent]

## §8. [LOGS — builder fills in paths + commands]
