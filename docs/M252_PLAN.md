# M252 Plan — :valid/:invalid + getComputedStyle completion

Gassed by El 2026-12-27 06:24 WIB. Gate READY. Baseline
M251 local e752b07, public 2394891, dispatch 62/69+24/24,
battery effective 2166/0, regressions 446/448, known-fast
26.9 ms, audit 905/280/18. Audit tier-1 queue item 3.
M237 built form validation Tier 1 and deferred the
pseudo-classes; M239 CSSOM Tier 1 left getComputedStyle
gaps. Audit both from code first, baseline real.

## Scope

1. `:valid` / `:invalid` / `:user-valid` / `:user-invalid`
   if honestly derivable from M237 validity state, on
   form controls + form/fieldset aggregation per spec;
   selector matching + computed style + invalidation on
   value/attribute change. `:required`/`:optional`/
   `:read-only`/`:read-write`/`:placeholder-shown`/
   `:default`/`:indeterminate` audit: fix absent/wrong
   in same family if small, record rest.
2. getComputedStyle completion: audit returned property
   set vs CSSOM/CSS spec from code; fill missing
   longhands/shorthands honestly derivable from computed
   values (no fabricated used values where layout absent
   — label), pseudo-element argument behavior, custom
   properties, CSSStyleDeclaration surface (length, item,
   getPropertyValue/Priority, cssText honest).
3. Style invalidation correctness for the new pseudos:
   typing/attribute/programmatic value changes restyle.

## Rules

- Honest labels, known-fast under 50 ms pin, M11 hashes
  unmoved unless justified and recorded.
- Gate 8-check CDP+BiDi; negctl M251 majority fail;
  M242-M251 gates green.
- Full suites sequential, drivers copied L= updated:
  battery x4+TND 104/47, fuzz, M11, regressions, raw,
  Gate3, jscompat. Resume exit markers.
- Evaluation §1-6, §7 parent. Docs real counts.
  No commit/push/dashboard.
