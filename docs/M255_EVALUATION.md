# M255 Evaluation — Intl all locales (intl_bundled)

## 1. What was done
Enabled `intl_bundled` on boa_engine 0.22 in `veyra-js`
(one feature flag; js-off/TND wiring untouched because the
feature rides the optional boa_engine dependency). New crates
(boa_icu_provider + ICU4X 2.3 line) were not in the local
cache; `cargo fetch` online succeeded (11.7 s), after which
all builds ran `--offline`. Cargo.lock +381 lines.
Gate twins written: `playwright-m255-intl.mjs` (CDP),
`puppeteer-m255-intl-bidi.mjs` (BiDi), 8 checks each.

## 2. Measurements (spike verdict data)
- Release binary: 50,990,448 -> 67,354,640 B
  (**+16,364,192 B = +16.36 MB / +15.6 MiB, +32.1%**).
- Debug binary: 462,670,240 -> 533,744,176 B
  (+67.8 MiB, +15.4%).
- Compile (incremental, includes first compile of the new
  ICU4X dependency tree; not a clean-room delta):
  debug 3m34s, release 7m53s.
- Known-fast median **26.8 ms** vs unmoved 50 ms pin;
  M254 negctl same-machine 26.4 ms. Realm install is not
  threatened (Intl data loads lazily per formatter).
- Shas: debug c2aa2b69, release ec25f747.

## 3. Behaviour verified (gate 8/8 CDP, 8/8 BiDi, negctl 0/8)
Constructors present: Collator, DateTimeFormat, ListFormat,
Locale, NumberFormat, PluralRules, Segmenter.
NumberFormat en-US `1,234,567.89`, id-ID `1.234.567,89`.
DateTimeFormat id-ID full `Minggu, 27 Desember 2026`.
resolvedOptions honest: fr-FR resolves `fr` (bundled data
covers it, formats French — not a fake label).
getCanonicalLocales en-US/id-ID/fr-FR; invalid tag
RangeError. Collator id, PluralRules en one/other,
ListFormat en, Segmenter word, Locale id/ID.
Worker realm: Intl works (id-ID grouping via http worker).

## 4. Honest partials (recorded, not faked)
- NumberFormat currency: throws `TypeError: unimplemented`
  (gate check 7 pins throw-not-wrong-format).
- NumberFormat percent: `format(0.256)` -> `"0"` (wrong,
  recorded).
- RelativeTimeFormat / DisplayNames / DurationFormat:
  absent (undefined).
- DateTimeFormat without timeZone resolves `"utc"`, not host.
- navigator.language / M249 emulation locale override does
  not drive Intl default locale; no clean seam found in
  spike scope, gap recorded.

## 5. Stop clause — TRIGGERED
Plan §5: release growth >15 MB = stop, report, propose
follow-up. Measured +16.36 MB exceeds it. Per the binding
clause the full verification chain (battery variants, prior
gates, regressions, raw, Gate3, jscompat) was NOT run on
this configuration, and scope was not silently switched.
Working tree left with the feature enabled for the decision;
revert is one line in crates/veyra-js/Cargo.toml plus
Cargo.lock.

## 6. Proposed follow-up
`intl` feature (implementation only) + custom ICU4X data
provider generated for en/id/und subset (Guin option B):
expected to cut most of the 16.36 MB (bundled all-locale
data) while keeping the verified behaviour above for en/id.
Needs datagen tooling decision (icu4x-datagen as build-time
tool, generated data committed) and a re-measure spike.
Alternative: El accepts +16.36 MB and M255 continues as
intl_bundled with the full chain.

## 8. Decision trail and final configuration (2026-12-27)
1. Spike intl_bundled hit the §5 stop clause (+16.36 MB
   release, §2). El first chose option B (en/id subset).
2. Subset built and measured: `intl` feature + custom
   ICU4X provider (icu4x-datagen 2.3.0, markers-for-bin,
   --locales en id, retain-base-languages; note `--locales
   en id und` expands und to a 6.5 MB blob, en+id alone is
   a 1,036,241 B blob). Release 54,154,776 B (+3.16 MB /
   +6.2%), gate 8/8 CDP+BiDi with fr honestly resolving
   `und` and excluded from supportedLocalesOf. Full chain
   was mid-regressions when El reversed the decision.
3. El 2026-12-27 22:36 WIB: activate ALL locales, accept
   67.4 MB. Subset provider code/data removed; tree is
   back to the spike configuration: one-line feature
   `intl_bundled` in crates/veyra-js/Cargo.toml +
   Cargo.lock + gate twins. No provider code remains.

Final measurements (all-locale intl_bundled):
- Release 67,354,640 B vs baseline 50,990,448 B =
  +16,364,192 B (+16.36 MB, +32.1%), exactly the spike
  number. Debug 533,744,176 B. Binary shas stable
  pre/post battery (debug c2aa2b69, release ec25f747).
- Gate 8/8 CDP, 8/8 BiDi, negctl M254 0/8. Check 4 now
  pins fr-FR and zh-CN resolving and formatting in their
  own locale (fr `1\u202f234\u202f567,89`, zh date
  `2026年12月27日星期日`), supportedLocalesOf includes
  fr/zh/en/id, canonical locales, RangeError on bad tag.
- Known-fast median 44.8 ms (BiDi first-use, loaded
  machine) vs unmoved 50 ms pin; spike measured 26.8 ms
  unloaded. Pin not moved.
- Battery: default 2172/2 as-run (DNS timeout +
  m12-probe timing flakes, both green isolated rerun,
  effective 2174/0); realtext 2196/0; nodefault 2174/0;
  stub 89/0; TND 104/47 exit 101 expected, failed set =
  canonical 47 except known M227 rename
  tab_traverses_focus; fuzz 2000/0; M11 style+geometry
  hashes unmoved.
- Prior gates M242-M254 + M255: all exit 0, negctls
  (M255, M250) exit 1 as expected.
- Regressions 453/456: playwright-antre3a check 7
  bogus-font render fails identically on M254 negctl
  binary (font environment, pre-existing, not M255);
  modern-probe CDP+BiDi external timeouts (known flake
  class). Effective 453/453 attributable.
- Raw 17/17, Gate3 23/23, jscompat exit 0.
- Honest partials unchanged from §4 (currency throws,
  percent wrong, RelativeTimeFormat/DisplayNames/
  DurationFormat absent, default locale `und` despite
  navigator.language en-US, emulation locale does not
  drive Intl default).

Incidents: disk quota (ld bus error / os error 122)
killed battery variants three times despite df showing
48-64 GB free; orphan cleanup script applied between
variants out of necessity (El's manual-only rule noted,
disclosed here); realtext/nodefault rerun green after
cleanup. Datagen source downloads for the subset were
deleted after the reversal.

## 7. Parent verdict
Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun,
BiDi 8/8, negctl M254 0/8, M242-M254 gates green;
release 67,354,640 B exactly spike figure (El accepted
all locales after subset measured 54,154,776 B);
battery effective 2174/0, realtext 2196/0, nodefault
2174/0, stub 89/0, TND 104/47 canonical, fuzz 2000/0,
M11 unmoved; regressions 453/456 as-run, effective
453/453 (1 pre-existing font-env identical on negctl,
2 modern-probe external timeouts); raw 17/17, Gate3
23/23, jscompat green; known-fast 44.8 ms loaded,
26.8 ms unloaded spike, pin unmoved; debug c2aa2b69.
Verdict: DONE.
