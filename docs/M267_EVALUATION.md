# M267 Evaluation — Checkbox activation events

## 1. Audit (root cause)

React TodoMVC `.toggle-all` click flipped `checked` but React
state never updated (0/100). Probe on M266 binary showed the
class, not the fixture:

- No legacy pre-activation: `click` dispatched with the OLD
  checkedness, flip + `input`/`change` after. React DOM
  synthesizes checkbox `onChange` from the root `click`
  listener and reads `target.checked` there — it read the old
  value, dispatched `completed:false`, state unchanged.
- Label activation existed only for file inputs: clicking a
  `<label for=checkbox>` forwarded nothing.
- Script `element.click()` events were `isTrusted:true`
  (spec: false), and disabled form controls fired click.

## 2. Fix

- `form::begin_click_activation` / `finish_click_activation`:
  checkbox flips and radio checks (group snapshot) BEFORE
  click dispatch at every choke point (`click()`,
  `dispatchEvent`, engine `dispatch_event`, CDP/BiDi mouse);
  canceled click reverts (radio group included), no
  input/change; unprevented fires `input` then `change`
  (bubbling, composed) only when checkedness changed —
  already-checked radio stays silent.
- General label activation: click on label / non-interactive
  descendant fires synthetic click at the labelled control
  with the full activation sequence (file chooser preserved);
  disabled control not forwarded.
- `click()` on disabled form control fires nothing; script
  click/input/change untrusted (`dispatch_js_event_untrusted`),
  engine/mouse trusted. Stale pin updated both twins:
  event-deviations `false|false|true` -> `false|false|false`.

## 3. Repro

`tools/benchmark/react-bench.mjs` (release): toggle-all now
completes 100/100 all 5 runs (no toggleAll error; ~66-76ms).
Downstream harness notes: filter/clearCompleted then report
100 li vs expected 0 — hash-filter path, separate finding,
not M267 scope, previously masked by done=0.

## 4. Evidence (logs ~/workspace/m267-logs/)

- Gate twins playwright-m267-checkbox +
  puppeteer-m267-checkbox-bidi: **8/8 both**; negctl M266
  `6cd54d67` **2/8**. Prior gates M242-M266 green.
- Battery: default **2190/0** (rerun3), realtext **2212/0**,
  nodefault **2190/0**, stub 89/0, TND **104/47** canonical,
  fuzz 2000/0, M11 unmoved.
- Regressions **480/480** (event-deviations pin fixed;
  import-map/m260/m264 in-suite fails reran green in resume),
  raw 17/17, Gate3 23/23, jscompat 149/149 both.
- known-fast median **32.9ms** vs pin 50 (negctl 32.6ms).
- Debug `80551272` (rebuilt after incremental purge),
  release `ccc8c351`, 69,380,744 B.

## 5. Incidents

Linker disk-quota bus-errors killed default x3 + nodefault +
TND attempts (parallel refactor-verify cargo + incremental
bloat); cleanup + deleting `target/*/incremental` freed
83GB, reruns green. VM restart killed driver twice
(battery, modern-probe); resumed via markers, no green
phase rerun. Gates first wrote to `/gate-*.log` ($L not
exported to child) — moved into log dir, negctl rerun proper.

## 6. Honest remainders

Indeterminate checkbox state, fieldset-disabled click
suppression, label `control` IDL, hash-filter finding above.
README/ROADMAP/COMPATIBILITY diffs in tree are parent's
M266 sync, untouched. `docs/JIT_PRD.md` untouched.

## 7. Parent verdict

