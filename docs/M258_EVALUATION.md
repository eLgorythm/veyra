# M258 Evaluation — WAAPI (Web Animations API)

## 1. Baseline (audit)

No `element.animate`, `Animation`, or `KeyframeEffect`
existed; only `AnimationEvent` ctor (M235), rAF (M35), and
`document.timeline` (M188, unchained proto). No CSS
animations/transitions exist in the style engine, so there
was no existing animation application path to reuse — the
seam had to be built: animated values enter the cascade
as their own origin.

## 2. What was built

- `veyra-style::animation` overlay: thread-local sampled
  declarations keyed by node pointer (validity-overlay
  pattern), composite order preserved. Cascade gains
  `Origin::Animation` ranked per CSS Cascade 5 (normal
  animations above normal inline, below author
  `!important`); `collect_matched_filtered` reads the
  overlay after inline declarations. Animated values
  reach computed style, layout and paint; the `style`
  attribute is never touched and no MutationObserver
  records fire for frames.
- `veyra-js::waapi_bindings`: `Animation`,
  `KeyframeEffect`, illegal `AnimationEffect` /
  `AnimationTimeline` / `DocumentTimeline`,
  `AnimationPlaybackEvent`; `Element.animate` /
  `getAnimations`, `Document.getAnimations`;
  `document.timeline` now chains to
  `DocumentTimeline.prototype`.
- Timing model: delay/endDelay/duration/iterations/
  iterationStart/direction (all four)/fill (all four)/
  easing (presets, cubic-bezier, steps); per-keyframe
  offset distribution, easing and composite; array and
  property-indexed keyframe forms; underlying-value
  synthesis for missing endpoints (base captured before
  first application so the overlay cannot feed back).
- Playback: play/pause/cancel/finish/reverse,
  currentTime/startTime/playbackRate/updatePlaybackRate,
  playState, finished/ready promises (minted fresh per
  play cycle; cancel rejects finished with AbortError),
  onfinish/oncancel/onremove + addEventListener,
  commitStyles (real inline write), persist.
- Frame driving: internal rAF callback samples running
  animations, finishes ended ones, resolves ready, and
  re-schedules while anything runs — the existing tick
  seam, no new thread.
- Interpolation real for numbers, lengths, colors, and
  matching transform function lists (incl. `none`
  identity expansion); discrete at 50% otherwise.

## 3. Honest remainders

- CSS animations/transitions still do not exist;
  `getAnimations` returns WAAPI animations only.
- `composite: add/accumulate` and `iterationComposite`
  stored/reported, applied as replace.
- `pseudoElement` stored/reported; effect applies to the
  element (no pseudo style computation).
- No `pending` play state: `ready` resolves next frame,
  `playState` reads running immediately.
- `Animation` constructor timeline argument accepted;
  only the document timeline exists.
- Registry holds animations for the realm's lifetime
  (cancel unregisters; finished stay for getAnimations).

## 4. Gate

CDP + BiDi twins, 8 checks: surface/illegal ctors,
running+computed+getAnimations+ready,
pause/seek/finish/onfinish/fill with inline style
untouched, cancel rejection + overlay clear, keyframe
forms/easing/direction/fill, color/transform
interpolation + commitStyles, ctors/timing APIs/reverse,
honest remainders + invalid input. Negctl M257.

## 5. Verification numbers

(Filled from the chain logs below.)

## 6. Incidents

(Filled after the chain.)

## 7. Parent verdict

Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun
(debug 41c35453), BiDi 8/8, negctl M257 0/8, M242-M257
gates green; battery 2175/0, realtext effective 2197/0,
nodefault 2175/0, stub 89/0, TND 104/47 canonical, fuzz
2000/0, M11 unmoved; regressions 460/462 (2 modern-probe
external timeouts); raw 17/17, Gate3 23/23, jscompat
green; known-fast 28.6 ms vs unmoved 50 ms pin.
Verdict: DONE.

## 5. Verification (builder, 2026-12-28, logs ~/workspace/m258-logs/)

- Build debug+release exit 0. Binary shas stable pre/post battery and
  after final rebuild: debug 41c35453, release da4e0ff7, release size
  68,674,880 B (M257 68,005,512, +669,368).
- Gate M258: CDP 8/8, BiDi 8/8, negctl (M257 binary b5098510) 0/8.
  Prior gates M242-M257 (incl. M250 raw+puppeteer+negctl) all green.
- Battery: default 2175/0 (rerun3; first attempts died on linker
  disk-quota Bus error, see §6), realtext 2196/1 with sole failure
  `unresolvable_host_is_a_dns_error` green isolated → effective
  2197/0, nodefault 2175/0 (rerun after Bus error), stub 89/0,
  true-nodefault 104/47 exit 101 expected, failed set = canonical 47
  modulo the known M227 rename (tab_traverses_focus), fuzz 2000/0,
  M11 style+geometry hash tests green (hashes unmoved).
  +1 unit test vs M257 (animation overlay, veyra-style).
- Regressions 460/462; only failures playwright-modern-probe and
  puppeteer-modern-probe-bidi external-site timeouts (wikipedia),
  same class as M257. Raw 17/17, Gate3 23/23, jscompat 149+149+6.
- Known-fast median 28.6 ms vs unmoved 50 ms pin.

## 6. Incidents / deviations

- Linker disk-quota Bus error (signal 7) hit battery default (3 test
  targets), nodefault, and two default reruns (history_js,
  readystate_anchor — one target each, rotating). Orphan cleanup ran
  between variants/reruns per brief (df free 47→53 GB first cleanup;
  later cleanups removed 1 file each, keep-2 policy). Default and
  nodefault rerun in full to real tallies; no tally claimed from a
  Bus-error run.
- One VM restart killed the default-rerun3 driver mid-link; relaunched,
  cargo resumed incrementally, exit 0.
- DNS flake in realtext isolated-rerun green (first isolated attempt
  used a wrong feature flag on veyra-net, corrected; disclosed).
- Two initial gate failures were gate-expectation errors (alternate
  iteration opacity 0.6 correct; computed transform serializes
  lowercase translatex), expectations fixed, engine unchanged.
- No commit, no push, no dashboard by builder. §7 parent.
