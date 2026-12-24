# M237 Evaluation — form validation Tier 1

Chosen by El 2026-12-24. Baseline M236 (`e6371aa`): battery
2125 effective, regressions effective 422/424, TND 104/47 with
the known M227 rename delta, M11 hashes unmoved.

## Before

Constraint validation was absent entirely (`validity`,
`checkValidity`, `setCustomValidity`: 0 occurrences in
`crates/`) and actively deviating: `requestSubmit` / submit
click queued navigation with no validation and no `invalid`
event, so a form with an empty `required` input submitted.

## Built

- `crates/veyra-js/src/validation.rs` (new): `ValidityState`
  flags (valueMissing incl. checkbox/radio-group/select
  placeholder/file, typeMismatch email/url, patternMismatch,
  tooLong/tooShort, rangeUnderflow/rangeOverflow,
  stepMismatch, badInput, customError), `willValidate`
  (barred: hidden/reset/button types, disabled incl. disabled
  fieldset with first-legend exception, applicable readonly,
  datalist ancestor, fieldset/output always), 
  `validationMessage`, `checkValidity`, `reportValidity`
  (focuses first uncanceled invalid control),
  `setCustomValidity` (shared per-tab store) on
  input/textarea/select/button/fieldset/output; form-level
  `checkValidity` (static: `invalid` at every failing
  candidate) and `reportValidity` (interactive).
- Submit path: `request_submit` interactively validates
  before the `submit` event, honouring `novalidate` /
  `formnovalidate` and skipping `method=dialog`;
  `form.submit()` still bypasses validation and the event.
  Invalid submission fires cancelable non-bubbling `invalid`
  per failing control and focuses the first uncanceled one;
  no navigation, no `submit` event.
- `patternMismatch` compiles via Boa's `RegExp` flag `v`,
  anchored `^(?:…)$`; an uncompilable pattern imposes no
  constraint (spec). No hand-written regex engine.
- `HTMLFieldSetElement` added to the element table (was
  `HTMLUnknownElement`): validation members, `disabled`
  reflection, `type`, `form` owner. `form.noValidate`,
  `input/button.formNoValidate`, `output.form`,
  `ValidityState` abstract constructor.

## Honest remainders

- No `:valid` / `:invalid` (etc.) pseudo-classes: the style
  engine has no live value/checkedness state, so attribute-only
  matching would lie after script edits. Deferred.
- `tooLong` / `tooShort` dirty flag approximated by
  value ≠ default value (no dirty tracking in `InputState`).
- `reportValidity` has no validation bubble UI (focus only).
- `validationMessage` strings are generic English, not
  Chrome's exact per-cause wording/localization.
- Week step check skipped (range compare only);
  `valueAsNumber`/`stepUp`/`stepDown`/`showPicker` not in
  scope.

## Evidence

- Gate `playwright-form-validation.mjs` (CDP) and
  `puppeteer-form-validation-bidi.mjs` (BiDi): 8/8 both;
  negative control vs the M236 binary: 0/8 both.
- Unit: `crates/veyra-js/tests/form_validation.rs`, 6 tests.
- Full suites: see §7 / builder report (logs
  `~/workspace/m237-logs/`).

## §7 Parent verdict


## §7 Parent verdict (2026-12-24)
DONE parent-verified. Sha 402a18c1; gate 8/8+8/8; battery 2131/0.
Negctl 0/8, regressions 424/426. Remainders: :valid/:invalid
pseudo-classes deferred (style engine has no live value), dirty-flag
approximation, reportValidity focus-only.
