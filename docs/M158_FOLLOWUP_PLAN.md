# M158 Follow-up Plan — A: HTMLCollection iterable, then B: stale regression scripts

## §0. Context

M158 (live `HTMLCollection`/`NodeList`) parent verification: gates 20/20 CDP +
19/19 BiDi, battery 1801/1821/1801/66, TND 103/47, fuzz 2000/2000 — but the
regression run landed **182/189**: 7 scripts fail on ONE root cause (live
collections are not iterable in the engine) plus 3 stale assertions.
El ordered 2026-12-01 19:49 WIB: **A dulu lanjut B** (A first, then B).

Failing scripts (from `~/workspace/m158-logs-v/regressions-resume-driver.out`):
`playwright-nested-tr`, `playwright-table-label-idl`,
`playwright-table-mutation`, `cdp-get-properties-enumerable`, plus the BiDi
twins of the first three.

## §1. Spec ground for A (live text, read 2026-12-01)

WebIDL §3.7.9 step 1 ("define the iteration methods", live
https://webidl.spec.whatwg.org/):

> 1. If *definition* has an indexed property getter, then:
>    1. Perform DefineMethodProperty(*target*, `%Symbol.iterator%`,
>       `%Array.prototype.values%`, false).
>    2. If *definition* has a value iterator, then: define `entries`,
>       `keys`, `values`, `forEach`.

`HTMLCollection` declares `getter Element? item(unsigned long index)` — an
indexed property getter. So a conforming browser installs `@@iterator`
(=== `Array.prototype.values`) on `HTMLCollection.prototype` **without any
`iterable<>` declaration**. The `iterable<Node>` declaration (which
`NodeList` has) only adds `entries`/`keys`/`values`/`forEach` (step 1.2).

Consequences, all pinned by gates:
- `[...document.body.children]`, `[...table.rows]`, `for...of` over any
  `HTMLCollection` WORK in Chrome. M158's "HTMLCollection is not iterable"
  (eval §3, gate checks c10/c18, `collection_bindings.rs` module doc "NO
  `iterable`") was a MISREAD of the IDL — the gate was wrong (M112/M127
  precedent: correct the gate, don't bend the engine).
- `entries`/`keys`/`values`/`forEach` must NOT be installed on
  `HTMLCollection` (no value-iterator declaration). `NodeList` keeps them.
- The Array iterator re-reads `length` + indices per `next()`, so iteration
  over a live collection is live (same shape as the M158 NodeList iterator).

## §2. A — engine: make HTMLCollection iterable

Scope: `crates/veyra-js` ONLY (zero engine changes outside `veyra-js`, same
rule as M158).

1. In `crates/veyra-js/src/bindings.rs`, flip the `iterable` argument from
   `false` to `true` at EVERY `HTMLCollection` construction site
   (`cached_collection` / `fresh_collection`): `children`, `table.rows`,
   `tBodies`, section `rows`, row `cells`, `getElementsByTagName` (Node +
   Document), `getElementsByClassName` (Node + Document). Identify each site
   by its accessor — do NOT flip by line number; the `false` sites today are
   at bindings.rs:1926, 3601, 3633, 3722, 3765, 4218, 4246, 4255, 4838,
   4865, 4874 (verify by reading each surrounding function). `NodeList`
   sites (`childNodes`, `.labels`, `querySelectorAll`) are already `true` —
   leave them. `select.options` is already `true` — leave it. After the
   flip, NO `false` may remain for an `HTMLCollection` accessor (grep to
   prove it).
2. The `if iterable` branch in `collection_bindings.rs`
   (`install_collection_members`, ~line 450) already installs `@@iterator`
   on the target — no new iterator machinery. Verify the installed iterator
   is the live re-reading one (same as NodeList).
3. Correct the module doc in `collection_bindings.rs`: the "NO `iterable`"
   claim and the `CollectionTrapData` doc ("`HTMLCollection` never") are
   wrong — replace with the §3.7.9 step 1 rule above, citing it.
4. Update the M158 gate in BOTH drivers
   (`playwright-live-collections.mjs`, `puppeteer-live-collections-bidi.mjs`):
   - c10: `[...host.children]` must now WORK (spread + live re-read).
     Recompute the oracle from the fixture (was `'5,true,6,TypeError'`).
   - c18: `for (var r of t1.rows)` must now WORK (count ===
     `t1.rows.length`). Recompute the oracle.
   - Change NOTHING else in the gate scripts.
5. New unit tests in `collection_bindings.rs`: `HTMLCollection` has
   `@@iterator`; spread / `for...of` yields live values (append mid-iteration
   is visible on the next `next()`); `entries`/`keys`/`values`/`forEach`
   are ABSENT on an `HTMLCollection`; `NodeList` still has
   `entries`/`keys`/`values`/`forEach`.

## §3. B — scripts only: retire the stale demands (no engine change)

Rule: pin the CORRECT behavior, don't just delete assertions. Update the CDP
script AND its BiDi twin where one exists.

1. `playwright-table-label-idl.mjs` + BiDi twin:
   - Check 1: `rowsIsArray === true` → pin `=== false`
     (`Array.isArray` of a live collection is false, correct per spec).
   - Check 3 (`rowsEmpty` take): drop the `&& Array.isArray(t3.rows)`
     conjunct — the take becomes `t3.rows.length === 0`, still expects `true`.
   - Check 14 (`snapshot` take): `snap.push(...)` on a live collection is a
     `TypeError` (no `push` method) — rewrite the check as a LIVENESS pin:
     hold `t4.rows`, append a `tr`, the held reference's `length` grows,
     and the held object is `[SameObject]`-identical to a fresh `t4.rows`.
     New oracle computed by the builder from the fixture.
   - Check 24 (`labelsEmpty` take): expects `'0,true'` → pin `'0,false'`.
   - Checks 7, 9, 12, 15 are spread-based (`ids()` / `[...cells]`) — fixed
     by A. VERIFY they pass; do NOT rewrite them.
2. `playwright-nested-tr.mjs` + BiDi twin, checks 4/5 (`topAfter`,
   `titleBodyTables` — both `[...document.body.children]`): fixed by A.
   VERIFY only.
3. `playwright-table-mutation.mjs` + BiDi twin, checks 14/16/18 (c14/c16/c18
   — all `[...t.children]`): fixed by A. VERIFY only.
4. `cdp-get-properties-enumerable.mjs` line 152: `assert(arrayProps.length
   === 4, ...)` → expect **3** (indices `0,1,2` only; `length` has NO own
   property descriptor — the M158 §4.5 adjudication, already proven by the
   corrected integration test). Keep line 156 (`length` NOT enumerable).

## §4. Builder verification (all in the builder's own log dir)

- Log dir: `~/workspace/m158-followup-logs/`. Copy ALL FOUR drivers from
  `~/workspace/m158-logs-v/` (battery, regressions, raw, gate3), update the
  hardcoded `L=` in EVERY one, diff before the first run.
- `cargo build --offline` (debug + release) BEFORE any gate. Preserve the
  new binaries (shas) in the log dir.
- M158 gates: **20/20 CDP + 19/19 BiDi** (with the corrected c10/c18).
- Negctl vs the M157 binary (debug `934d9147…`, in
  `~/workspace/m157-logs-v/`; verify sha before the swap, restore + cmp
  after): expect **2/20 CDP + 1/19 BiDi** — the SAME passing checks as
  M158 ({8, 20} CDP / {8} BiDi). c10/c18 now FAIL on the old binary (they
  asserted non-iterability before); record the exact failed sets.
- Battery (full, `--no-fail-fast`): expect 1801/1821/1801/66, TND 103/47,
  fuzz 2000/2000, M11 ✓✓. Any deviation from these tallies must be
  explained check-by-check, not hand-waved.
- Regressions: **189/189**. Raw: 16/16. Gate 3: 23/23. Probes: modern 11/11
  both + old 3/3. jscompat: 80/0/0 both + 6/6. `veyra-js --lib` (new total
  incl. the §2.5 tests).
- Suites SEQUENTIALLY, never beside a live run. `pgrep -x veyra` + kill
  stragglers by PID before any binary swap. After any `cargo test`, restore
  the preserved `cargo build` binary (cmp + sha256) before gate suites.

## §5. Report-back

One concise report: A diff summary (files + the flipped sites), B diff
summary (scripts + the retired/rewritten demands), gate/negctl/battery/
regressions/raw/Gate 3/probes/jscompat tallies with the new binary shas,
and any deviation from §4 expectations with its cause. All long output in
the log dir, never in the report.
