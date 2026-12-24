# M237 Plan — form validation Tier 1
Chosen by El 2026-12-24. Audit: checkValidity/validity/
setCustomValidity absent entirely; requestSubmit/submit click queue
navigation with no constraint validation, no invalid event — required
empty form submits (active spec deviation).
Scope: ValidityState + core constraints (valueMissing, typeMismatch
email/url, patternMismatch via Boa RegExp flag v or defer honestly,
tooLong/tooShort, rangeUnder/Overflow, stepMismatch, badInput,
customError), willValidate, validationMessage, checkValidity,
reportValidity, setCustomValidity; validation on submit path honoring
novalidate/formnovalidate, invalid events at controls, form.submit()
bypasses per spec; :valid/:invalid pseudo-classes if cheap.
Gate 8 CDP+BiDi negctl M236. Full suites dashboard live no commit.
