# M188 Small batch evaluation

## §1 Finding
isSecureContext + document.timeline absent; @supports/innerText
audit-first (corrected framing 2026-12-11).

## §2 Scope
See docs/M188_PLAN.md.

## §3 Implementation
Audit first: `@supports` condition evaluation already complete
for declaration/and/or/not/selector since M147
(`veyra-style/src/supports.rs`, shared with `CSS.supports`);
`innerText` already skips display:none/visibility:hidden
subtrees since M48 (`inner_text.rs`). Neither was a gap; both
pinned by gate checks 5-7. Real gaps implemented:
- `window.isSecureContext` + worker scope: live getter over
  document URL, potentially-trustworthy (https/wss/file/about,
  http/ws loopback localhost/*.localhost/127.0.0.0/8/::1).
- `document.timeline` DocumentTimeline singleton (refs-cached,
  identity stable); `currentTime` ms since the same origin as
  `performance.now()`; `originTime` 0.
Stale pins flipped: crypto-gating both drivers
(isSecureContext absent -> true).

## §4 Gate
Twin gates `playwright-small-batch.mjs` (CDP) +
`puppeteer-small-batch-bidi.mjs` (BiDi), 10 checks
(5 discriminating: isSecureContext, timeline x3, worker
isSecureContext; 3 audit pins: @supports applied/skipped,
CSS.supports logic, innerText hidden; nd1/nd2). Gate 10/10
both drivers; negctl vs M187 binary 5/10 both (audit pins +
nd pass, discriminating fail).

## §5 Verification
Builder 11-phase driver `~/workspace/m188-logs/` ALL PHASES
DONE: build sha-reproduced (debug `de058876…`, release
`8dec0595…`), gate 10/10 both, negctl 5/10 both vs M187,
gates-prev green (incl. m186/m187 added), battery
default/realtext/stub/fuzz/m11 exit 0, nodefault 1 known
flake (`m12_probe_layouts_stay_out_of_phases`, isolated rerun
pass), TND failed set identical 47, regressions 307/307
(305 + 2 new gates), raw 17/17, Gate3 23/23, jscompat green,
lib green, CDP 93/16. Driver died once mid-battery (VM
restart), resumed by phase markers.

## §6 Deviations
- `@supports font-tech()` / `font-format()` (Conditional 4)
  not evaluated; unknown function -> false.
- `isSecureContext` for about:blank is true (initial-document
  rule) while crypto.subtle stays absent there (pre-existing
  M84 gating, unchanged).
- DocumentTimeline has no getAnimations(); AnimationTimeline
  surface absent.
- innerText select-option text + text-transform remain
  recorded M48 gaps.

## §7 Parent verdict
PASS (2026-12-11). Parent verification independent in
`~/workspace/m188-logs-v/`: gate 10/10 both, negctl 5/10 both
vs M187, regressions 307/307, raw 17/17, Gate3 23/23,
jscompat green, TND 47 identical, CDP 93/16, shas reproduced.
Battery one known flake (m12_probe_layouts, isolated pass).
Audit verdicts stand: @supports (M147) and innerText hidden
(M48) were not gaps; dashboard issue 144. Deviations §6
accepted as follow-ups.
