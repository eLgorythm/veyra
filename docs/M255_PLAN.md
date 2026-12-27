# M255 Plan — Intl spike intl_bundled

Gassed by El 2026-12-27. Research: Guin Intl subset 2026-12-27,
premise verified: Boa 0.22 Intl is opt-in feature, not absent.
`intl_bundled` = Intl + bundled ICU4X data provider; `intl` =
implementation + custom provider (smaller).

## Spike first, measure, then decide in-milestone
1. Enable `intl_bundled` on boa_engine 0.22 in veyra-js (feature
   wiring must keep js-off/TND build intact).
2. Measure: binary delta debug+release, compile time delta,
   known-fast median vs unmoved 50 ms pin, realm install cost.
3. Gate en/id/fr behaviour: constructors present (Collator,
   DateTimeFormat, ListFormat, Locale, NumberFormat, PluralRules,
   Segmenter), resolvedOptions honest (unsupported locale never
   reported as itself while formatting default), getCanonicalLocales,
   NumberFormat en/id grouping, DateTimeFormat en/id, Collator id.
4. Label partial honestly: NumberFormat currency throws
   unimplemented in Boa 0.22, percent wrong, RelativeTimeFormat/
   DisplayNames/DurationFormat absent, DateTimeFormat no-timeZone
   resolves Etc/UTC. Record each in evaluation; do not fake.
5. If binary delta is unacceptable (>15 MB release growth or
   known-fast pin threatened): stop, report measurements, propose
   `intl` + datagen subset en/id/und as follow-up. Do not silently
   switch scope.
6. navigator.language interplay: emulation locale override (M249)
   does not automatically drive Intl default locale — record gap
   honestly, wire only if a clean seam exists.

## Verification
Gate CDP+BiDi twins + negctl M254 (09236d70), prior gates
M242-M254, battery variants, regressions, raw, Gate3, jscompat,
known-fast. Evaluation §1-6, §7 parent. No commit/push/dashboard.
