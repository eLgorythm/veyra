# M262 Evaluation — Popover tuntas

## 1. Scope delivered

Plan `docs/M262_PLAN.md` verified against code at M261
(`6cefb21`): popover state lived only in a JS-side shared set,
UA sheet had no `[popover]` rule (closed popover rendered),
no `:popover-open`, no invoker, no exclusivity/light-dismiss.
All confirmed before building.

- Single source of truth moved to the DOM node
  (`popover_open` + `popover_top_seq`, dialog_modal pattern);
  the JS shared set is deleted. Style, paint, hit-test and JS
  read the same state. Style-sharing key gained bit 128 for
  `:popover-open` sensitivity.
- UA stylesheet: `[popover]:not(:popover-open){display:none}`
  plus open-popover fixed/centered/bordered defaults.
- `:popover-open` pseudo-class in selector parser + matching.
- Top layer generalized: modal dialogs and open popovers paint
  in one shared sequence space (dialog seq scan includes
  popover seqs), each preceded by its `::backdrop` (dialog
  default dim, popover default transparent). Normal-flow paint
  skips both.
- Invoker: `popovertarget`/`popovertargetaction`
  (toggle/show/hide) in click default action, wins over
  submit/reset; `popoverTargetAction` IDL reflection on
  button+input.
- Auto exclusivity (auto closes auto+hint, hint closes hint,
  manual closes nothing), light-dismiss on trusted press
  outside auto/hint (invoker press exempt), manual never
  light-dismisses, Esc closes topmost top-layer element
  (popover above modal first, else dialog cancel flow).
- `beforetoggle` cancelable on show only; `toggle` queued as
  a task (tick drain, dialog-close pattern) instead of
  synchronous. Removing the `popover` IDL attribute hides an
  open popover.

## 2. Gate

Twins `playwright-m262-popover.mjs` /
`puppeteer-m262-popover-bidi.mjs`, 8 checks: closed not
rendered (computed display none + screenshot byte-identical
to forced-hidden), show/`:popover-open`/fixed/queued toggle,
beforetoggle cancel + InvalidStateError, invoker real click,
exclusivity, light-dismiss, Esc order vs modal, top-layer
stacking + open screenshot differs.
CDP **8/8**, BiDi **8/8**, negctl M261 (`0622aa02`) **0/8**
(negctl binary sanity: M261 caches gate 8/8 on it).
Prior gates M242–M261 all exit 0 after the M246 pin update
below.

## 3. Stale pin updated (diagnosed, not weakened)

M246 document-batch twins pinned synchronous `toggle`
(`before:closed>open toggle:closed>open` in the same task).
M262 makes toggle a queued task per spec, so the pin now
expects beforetoggle only synchronously. Both twins updated,
rerun 8/8 each; regression copies ran with the new pin.

## 4. Battery / regressions

Logs `~/workspace/m262-logs/`.
- Default **2178/0** (rerun3; first attempts killed by linker
  Bus error disk-quota, freed by deleting 291 orphan test
  binaries keep-1-per-target, df 105G→84G used).
- Realtext **2199/1**, the 1 = `m18_microbenchmark_split_sane`
  timing flake (identical tally on M261 rerun2), passes
  isolated rerun → effective 2199/0.
- Nodefault **2178/0**, stub **89/0**, TND **104/47** with
  failed set exactly canonical modulo the M227 rename
  (diff-verified), fuzz **2000/0**, M11 style+geometry green.
- Regressions **470/470**, raw **17/17**, Gate3 **23/23**,
  jscompat green both protocols (149 each).
- Known-fast median **26.7 ms** vs unmoved 50 ms pin.
- Binary shas stable pre/post battery: debug `7225a190`,
  release `897da850`, release 68,946,240 B.

## 5. Incidents (disclosed)

Two VM restarts killed the chain (battery default, then
regressions at 376/470); resumed via exit markers, green
phases not rerun. Linker Bus error disk-quota killed battery
default three times before orphan cleanup freed space.

## 6. Honest remainders

Nested-popover ancestor exceptions (exclusivity/light-dismiss
are flat rules), anchor positioning, `command`/`commandfor`,
`@starting-style` transitions, `popoverTargetElement` IDL,
focus steps on show (autofocus descendant), light-dismiss on
mousedown rather than pointerdown (engine press event),
fullscreen (own queue item).

## 7. Parent verdict

Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun,
BiDi 8/8, negctl M261 0/8, M242-M261 gates green; battery
2178/0, realtext effective 2199/0, nodefault 2178/0, stub
89/0, TND 104/47 canonical, fuzz 2000/0, M11 unmoved;
regressions 470/470; raw 17/17, Gate3 23/23, jscompat
green; known-fast 26.7ms vs 50 pin. Closed-popover
screenshot byte-identical to forced-hidden.
Verdict: DONE.
