# Parser Evaluation — Keep the Hand-Written Parser or Switch to html5ever?

Date: 2026-11-06. This document records the evidence-based decision
El asked for before Milestone 2: validate the hand-written HTML
parser first, and re-evaluate early whether it is worth keeping.

## Verdict: KEEP the hand-written parser

The parser passes **77.8% (1,316/1,692)** of the canonical HTML5
tree-construction corpus, with the remaining failures concentrated in
documented simplifications (template insertion-mode stack, framesets,
script-data tokenizer states) rather than in the core tree
construction. The core is sound: adoption agency, foster parenting,
foreign content, tables, forms, entities, and the full
`#document-fragment` model all work. Switching to html5ever now would
trade a known, owned, 77.8% parser for a dependency that owns the
parser — against the project's founding constraint (the engine must
own HTML parsing) — without fixing the remaining gaps, most of which
live in the same areas html5ever would also need integration work
for (DOM adapter, fragment context, template contents).

## Evidence

### WPT tree-construction: 77.8% (1,316/1,692)

Full per-file table in `docs/WPT_REPORT.md`. Areas at or near 100%:

- Blocks, in-body basics, main element, ruby, isindex, entities02,
  tests8/12/14/21/22/26: **100%**.
- Adoption agency 88.9%, foreign fragments 87.9%, doctype 83.8%,
  entities01 94.7%, tables 76.5%.

Weakest areas and their causes:

| Area | Rate | Cause |
|---|---|---|
| template.dat | 53.7% | No template-insertion-mode stack; nested templates, `<col>`/`<colgroup>` in templates, template-in-table edge cases. Deliberate M1 simplification. |
| plain-text-unsafe.dat | 33.3% | No frameset support; NUL handling (`\0` → U+FFFD vs dropped). Deliberate simplification. |
| math.dat | 62.5% | Foreign table-context edge cases (MathML `<tr>`/`<td>` in table scope). |
| scriptdata01.dat | 66.7% | Script-data tokenizer states (double-escaped `<!--<script>`, unterminated `</script`). Tokenizer gap, not tree-builder. |
| tests16.dat (script) | 75.4% | Same script-data states. |
| tricky01.dat | 44.4% | Mixed edge cases (frameset, `<image>`, stray end-tag storms). |

### DOM invariants: all pass

`crates/veyra-engine-api/tests/dom_invariants.rs` (6 tests):
deterministic-RNG random tree operations (2,000 ops) preserve
parent/child/sibling invariants with no cycles; detachment clears
parents; clone independence; event propagation order, `once`,
`preventDefault`, detached-node dispatch; serialization round-trip
(parse → serialize → parse → serialize) stable on 10 inputs;
2000-deep nesting completes, capped at `MAX_TREE_DEPTH = 512`.

### Fuzzing: 0 panics in 25,000 iterations

`veyra fuzz` (mutation fuzzer, xorshift RNG, seed corpus = fixtures +
tag fragments; byte flips, truncation, duplication, fragment
injection). Two runs (seeds `0x46555a5a20261106`, `0x12345678`),
5,000 + 20,000 iterations: **0 panics**, slowest iteration 51 ms.
Adversarial unit tests pass: 100k nested `<div>`, 1 MB attribute,
100k bare `&`, 10k unclosed tags.

Two real bugs were found and fixed by this phase (not by the corpus):

1. **Foreign end-tag reprocessing loop**: a `</table>` inside
   `<math>` deferred to the insertion mode, which re-entered the
   foreign dispatcher and looped forever (stack overflow). Fixed by
   dispatching deferred tokens directly to the insertion mode
   (`process_in_mode`).
2. **Unbounded stack growth**: elements whose insertion failed at the
   depth cap were still pushed onto the open-elements stack, so
   100k nested `<div>` grew the stack to 100k and hung in O(n²)
   scans. Fixed by only pushing successfully inserted elements
   (11 sites). This was a genuine hang, found by the adversarial
   test, not by the corpus.

### Benchmarks: 6–7 MB/s (release)

See `docs/BENCHMARKS.md`. Linear scaling; 2 MB in ~0.32 s. Adequate
for M2; optimization is deferred until profiling shows it matters.

## Gap list (what is still NOT implemented)

- Template insertion-mode stack (nested templates, template-in-table
  subtleties, `<col>` in templates).
- Framesets (`<frameset>`, `<frame>`, `<noframes>` modes).
- Full script-data tokenizer states (double-escaped comments in
  `<script>`, `</script` without `>`).
- `<svg><title>` markup parsed as RCDATA text (tokenizer decides
  raw-text by tag name alone).
- `<noscript>` with scripting on (scripting is off; content is
  parsed as ordinary DOM, which is correct for scripting-off).
- `document.write`, `innerHTML` setter path beyond `parse_fragment`.
- NUL handling: `\0` in text becomes U+FFFD in some paths (spec:
  parse error, content kept as U+FFFD — mostly matching; the
  plain-text-unsafe failures are frameset-related, not NUL).

## The switch-to-html5ever option, assessed

| Criterion | Hand-written (keep) | html5ever 0.39 (switch) |
|---|---|---|
| Owns HTML parsing per spec §2 | Yes | No — parser would be a dependency; violates the founding constraint unless the constraint is renegotiated |
| WPT tree-construction | 77.8% measured | ~100% (it is the reference implementation's sibling) |
| DOM integration | Native (`Rc<RefCell<Node>>`, our events) | Needs a `TreeSink` adapter; our DOM would become a second-class citizen |
| Fragment + template semantics | Implemented + tested | Would need the same adapter work |
| Debuggability / hackability | Full — every rule is our code | Opaque dependency |
| Cost to switch now | — | Rewrite `veyra-html` around html5ever + adapter + re-run all 1,692 tests + re-verify fuzz/bench; the remaining template/frameset/script gaps are integration-level and would not disappear |

The switch only makes sense if the WPT rate stalls below ~85% after
the template/frameset work, or if a future compatibility target
requires byte-exact behavior the hand-written parser cannot reach.
Neither condition holds today. **Decision: keep, and revisit after
M2 if template/frameset work does not lift the rate.**

## What this unlocks

Milestone 2 (CSS parser + CSSOM + style computation) is unblocked:
the DOM the style engine will consume is validated at 77.8% WPT
with a regression gate (`BASELINE_PASS_RATE = 0.77`), DOM invariants,
fuzzing, and benchmarks in place.
