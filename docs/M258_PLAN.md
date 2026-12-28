# M258 Plan — WAAPI (Web Animations API)

Gassed by El 2026-12-28. Audit queue #8. Baseline: no
element.animate / Animation / KeyframeEffect (only
AnimationEvent ctor + rAF exist).

## Scope (honest tier 1)
1. element.animate(keyframes, options) -> Animation with real
   timeline driven by existing frame/clock seam: play/pause/
   cancel/finish/reverse, currentTime, playbackRate,
   playState, finished/ready promises, onfinish/oncancel.
2. KeyframeEffect: keyframes array + property-indexed forms,
   timing (duration/delay/endDelay/iterations/direction/
   fill/easing incl. cubic-bezier/steps presets), composite
   replace (add/accumulate labelled if not real).
3. Effect application to computed style/paint for common
   properties (opacity, transform subset, color/background,
   width/height/top/left) — interpolated for real, sampled
   at frame time; getComputedStyle reflects animated value.
4. document.getAnimations() + element.getAnimations(),
   AnimationTimeline/document.timeline currentTime.
5. commitStyles/persist subset honestly; pseudoElement option
   labelled. CSS animations/transitions integration: report
   existing state, do not fake unification.

## Verification
Gate CDP+BiDi twins + negctl M257 (b5098510), timing probes
with tolerance, prior gates M242-M257, battery variants,
regressions, raw, Gate3, jscompat, known-fast vs unmoved
50ms. Evaluation §1-6, §7 parent. No commit/push/dashboard.
Disk-quota orphan cleanup between variants if needed, disclose.
