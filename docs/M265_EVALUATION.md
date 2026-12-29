# M265 Evaluation — CSS Animations + Transitions Tier 1

## 1. Scope delivered

Plan `docs/M265_PLAN.md`, on the M258 WAAPI substrate
(overlay + `Origin::Animation`). Before: `@keyframes` was an
unknown at-rule, `animation-*` / `transition-*` were unknown
properties, CSS-driven motion did not exist; only script
`element.animate()` ran.

- **Parser/CSSOM** (`veyra-css`): `@keyframes` /
  `-webkit-keyframes` rules with from/to/percentage offsets,
  invalid name drops the rule, invalid keyframe selector
  drops that block only, `!important` stripped inside
  keyframes. CSSOM model `CSSKeyframesRule` (type 7) +
  `CSSKeyframeRule` (type 8): `name`, `cssRules`,
  `findRule` / `appendRule` / `deleteRule`, `keyText`,
  `style`.
- **Properties** (`veyra-style`): 12 longhands
  (animation name/duration/timing-function/delay/
  iteration-count/direction/fill-mode/play-state;
  transition property/duration/timing-function/delay) +
  `animation` / `transition` shorthand expansion with
  reset semantics, comma-list coordination, negative
  duration invalid, duplicate component invalid.
  `getComputedStyle` grows 88 → 102 properties.
- **Cascade**: new `Origin::Transition` rank 6 — above
  author/inline `!important` (4/5), below UA `!important`
  (7). Animation origin stays rank 3, below author
  `!important`, per CSS Cascade 5. Both directions are
  gate-proven (check 6).
- **Synchronizer** (`veyra-js`, on the WAAPI registry):
  document-realm, generation-gated; collects `@keyframes`
  from live style/link sheets + adopted sheets; CSS
  animations keyed by (index, name), timing/keyframe edits
  update in place without restart, `animation-play-state`
  pauses/resumes, `display:none` (incl. ancestor) cancels,
  missing keyframes = empty-effect object. Script playback
  control (`play`/`pause`/`cancel`/`finish`/`reverse`,
  `currentTime`/`startTime` setters) takes over until the
  spec changes again, then cancel + recreate.
- **Transitions**: before/after-change diff of underlying
  values (overlay temporarily cleared to read them), first
  sight is baseline (no transition), exact property beats
  `all`, `all` watches modeled properties except
  animation-/transition-/container-/`display`,
  interruption starts from the sampled current value,
  reversing shortening by numeric distance fraction
  (elapsed-time fallback), fill backwards during delay.
- **Events/objects**: `animationstart` / `animationiteration`
  / `animationend` / `animationcancel`,
  `transitionrun` / `transitionstart` / `transitionend` /
  `transitioncancel` (bubbling, `AnimationEvent` /
  `TransitionEvent`); `CSSAnimation` / `CSSTransition`
  (illegal constructors, `animationName` /
  `transitionProperty`) appear in `getAnimations()`.

## 2. Gate

Twins `playwright-m265-animations.mjs` (CDP) /
`puppeteer-m265-animations-bidi.mjs` (BiDi), 8 checks each:
CSSOM keyframes + computed longhands + illegal ctors,
CSSAnimation seek mid = opacity .5, animation
start/iteration/cancel/end + fill-forwards retention,
transition run/start/seek/end-removes, reversing
shortening on width, cascade origins both directions,
play-state paused + script-pause override survival,
screenshot differs. Both **8/8**. Negctl M263 binary
(`e8978148`) **0/8**. Prior gates M242–M263 in the same
chain all green except M260 (timing, see §5) and M252
(gCS count pin 88 → 102, updated in both gate twins,
rerun green).

## 3. Battery

Linker bus-error / disk-quota killed the first default,
realtext, and nodefault attempts (0 tests ran) and a VM
restart killed the chain mid-regressions; phases were
rerun after cleanup (CARGO_BUILD_JOBS=2 for the final
realtext/nodefault reruns). Final numbers:

- default **2181/0** exit 0 (2178 + 3 new unit tests:
  keyframes parser, shorthand expansion, cascade ranks)
- realtext **2203/0** exit 0
- nodefault **2181/0** exit 0
- stub **89/0**; TND **104/47** exit 101 expected
  (canonical set)
- fuzz 2000/0; M11 style+geometry hashes unmoved
- final binary shas: debug `024c3614`, release
  `e07bc73a`, release 69,082,072 B; debug sha stable
  across the post-battery rebuild

## 4. Regressions

**469/474** in-suite; the 5 failures: M260 flush twins
(sync perf, fixed — see §5, rerun 8/8 both), first-use
known-fast 58.1 ms (same perf cause; rerun median
**32.2 ms** vs unmoved 50 ms pin), antre3a bogus-font
count 24/10468 (environment font set, rerun same class),
modern-probe live-site TLS failures (external certs).
Effective **472/474** with the two external/environment
failures named. Raw **17/17**, Gate3 **23/23**, jscompat
**149/149**.

## 5. Deviations / decisions

- Longhand values store raw comma-list text as a keyword
  (CssValue drops commas); serialization special-cased so
  times are not identifier-escaped (`2s`, not `\2s`) — the
  first gate run caught exactly this (duration parsed as
  0); fixed in computed serialization + `make_decl`.
- `animation-play-state` is excluded from the spec-change
  key: toggling it must not cancel a script-overridden
  animation (gate check 7 caught the first version).
- Sync triggers are runtime tick, `getComputedStyle`,
  `getAnimations`, frame tick. Style changes not driven by
  JS mutation (resize-media flip, validity-only change)
  sync at the next trigger, and a transition's start time
  is its discovery time if no read/tick intervenes.
- Media conditions on keyframes-bearing sheets are not
  re-evaluated during collection; keyframes inside a
  non-matching `@media` are still collected.
- First sync implementation snapshotted ~80 watched
  values per element on every mutation (default spec
  `all 0s` is not runnable): M260 gate check 6 failed
  (gcsOffset 11,971 ms vs offsetOnly 2,528 ms) and
  known-fast rose to 58.1 ms. Fixed by bailing when no
  spec is runnable and no baseline exists; M260 back to
  8/8, known-fast 32.2 ms. Trade-off recorded in §6.
- Layout-property transitions (width etc.) pay full
  layout+paint per frame on the CPU painter; transform/
  opacity transitions still re-rasterize the element
  subtree. No compositor exists to make them free.

## 6. Honest remainders

Parked per plan: `animation-composition`,
`animation-timeline` / scroll-driven animations,
`@starting-style`, `transition-behavior: allow-discrete`,
`linear()` easing, pseudo-element animations. Also:
`transition-property: none` list coordination beyond the
single-value case, a transition spec that becomes
runnable in the same mutation as the value change
baselines instead of running (perf bail above), keyframe `animation-timing-function`
on the last keyframe (ignored, per spec), WAAPI finished
animations' `getAnimations` behavior unchanged from M258.

## 7. Parent verdict

Parent-verified 2026-12-29: gate CDP rerun 8/8 personally,
battery recount 2181, debug sha 024c3614 matches. DONE.
