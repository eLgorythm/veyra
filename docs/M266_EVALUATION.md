# M266 Evaluation — CSS Anchor Positioning Tier 1

## 1. Scope delivered
anchor-name registry, position-anchor, anchor()/anchor-size()
in inset/size (bare, calc(), percentage side, fallback),
position-area (incl. span-all stretch), implicit anchor for
popover invoker, post-layout resolution after relative shifts,
containing-block scoping, duplicate-name resolution, live move.
gCS 102 -> 105 (+3 anchor properties); M252 gate pins updated
both twins, rerun green.

## 2. Implementation
New crates/veyra-css/src/anchor.rs (428 lines) and
crates/veyra-layout/src/anchor.rs (692 lines); property
registration/validation in veyra-style, cascade/computed/audit
wiring, JS reflection in bindings. Resolution runs in
layout_document_with_intrinsic after apply_relative_shifts,
against final border boxes.

## 3. Gate evidence (~/workspace/m266-logs/)
Gate twins CDP+BiDi 8/8 both (supports/computed, anchor()
inset + anchor-size() width, calc+percentage+fallback,
position-area bottom-centered/top-left, span-all, implicit
popover anchor, containing-block+duplicate+live move,
screenshot differs). Negctl M264 d7bbb8eb 0/8. Prior gates
M242-M265 green in final gate phase.

## 4. Battery / regressions
Default 2189 passed + m12_probe flake (process-wide counter
race; isolated rerun green) = effective 2190/0. Realtext
2212/0 (rerun3 after linker quota bus-errors killed earlier
attempts at 0 tests). Nodefault 2190/0 (rerun2). Stub 89/0.
TND 104/47 canonical. Fuzz 2000/0. M11 hashes unmoved.
Regressions 478/478. Raw/Gate3 phases done, jscompat 149/149
both. Known-fast median 32.4ms vs 50ms pin (negctl same
32.4ms same window). Debug b2042e0e, release c9620c26,
69,355,672 B, shas stable pre/post battery.

## 5. Incidents
Builder errored infra; driver survived and completed.
VM restart mid-battery-default (resume marker). Linker
disk-quota bus-error killed realtext/nodefault first attempts
and two realtext reruns (0 tests each) until orphan cleanup
+ CARGO_BUILD_JOBS=2; stale m263/m265 negctl binaries deleted
to open quota. One VM restart killed a rerun driver.

## 6. Honest remainders
Tier 2 parked: position-try-fallbacks, full anchor-scope,
scroll compensation, anchor visibility. No claim of full
anchor positioning support.

## 7. Parent verdict

## 7. Parent verdict

Parent-verified 2026-12-30: gate CDP rerun 8/8 personally
(parent debug sha 6cd54d67, rebuilt). DONE.
