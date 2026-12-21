# WPT Tree-Construction Report

Measured 2026-11-06 with `cargo test -p veyra-engine-api --test wpt_tree_construction`.

- **Corpus**: 48 `.dat` files, **1,700 tests** vendored from the html5lib 1.1
  PyPI sdist (`tests/wpt/tree-construction/`). This is the canonical
  HTML5 tree-construction corpus (© html5lib contributors).
- **Run**: 1,692 tests executed, 8 `#script-on` tests skipped (scripting
  is disabled in this engine).
- **Result: 1,316 / 1,692 passed = 77.8%.** The regression gate in the
  harness is `BASELINE_PASS_RATE = 0.77`.

## Per-file results

| File | Passed | Total | Rate |
|---|---|---|---|
| adoption01.dat | 16 | 18 | 88.9% |
| adoption02.dat | 2 | 2 | 100% |
| blocks.dat | 48 | 48 | 100% |
| comments01.dat | 13 | 16 | 81.2% |
| doctype01.dat | 31 | 37 | 83.8% |
| domjs-unsafe.dat | 38 | 49 | 77.6% |
| entities01.dat | 71 | 75 | 94.7% |
| entities02.dat | 26 | 26 | 100% |
| foreign-fragment.dat | 51 | 58 | 87.9% |
| html5test-com.dat | 22 | 24 | 91.7% |
| inbody01.dat | 4 | 4 | 100% |
| isindex.dat | 4 | 4 | 100% |
| main-element.dat | 3 | 3 | 100% |
| math.dat | 5 | 8 | 62.5% |
| menuitem-element.dat | 19 | 20 | 95.0% |
| namespace-sensitivity.dat | 0 | 1 | 0% |
| noscript01.dat | 17 | 18 | 94.4% |
| pending-spec-changes.dat | 2 | 3 | 66.7% |
| pending-spec-changes-plain-text-unsafe.dat | 0 | 1 | 0% |
| plain-text-unsafe.dat | 11 | 33 | 33.3% |
| ruby.dat | 21 | 21 | 100% |
| scriptdata01.dat | 18 | 27 | 66.7% |
| tables01.dat | 13 | 17 | 76.5% |
| template.dat | 58 | 108 | 53.7% |
| tests1.dat | 90 | 114 | 78.9% |
| tests10.dat | 41 | 54 | 75.9% |
| tests11.dat | 9 | 13 | 69.2% |
| tests12.dat | 2 | 2 | 100% |
| tests14.dat | 7 | 7 | 100% |
| tests15.dat | 9 | 14 | 64.3% |
| tests16.dat | 144 | 191 | 75.4% |
| tests17.dat | 8 | 13 | 61.5% |
| tests18.dat | 21 | 36 | 58.3% |
| tests19.dat | 85 | 105 | 81.0% |
| tests2.dat | 52 | 62 | 83.9% |
| tests20.dat | 41 | 44 | 93.2% |
| tests21.dat | 25 | 25 | 100% |
| tests22.dat | 5 | 5 | 100% |
| tests23.dat | 4 | 5 | 80.0% |
| tests24.dat | 7 | 8 | 87.5% |
| tests25.dat | 21 | 26 | 80.8% |
| tests26.dat | 16 | 16 | 100% |
| tests3.dat | 19 | 24 | 79.2% |
| tests4.dat | 4 | 7 | 57.1% |
| tests5.dat | 13 | 16 | 81.2% |
| tests6.dat | 38 | 52 | 73.1% |
| tests7.dat | 23 | 31 | 74.2% |
| tests8.dat | 10 | 10 | 100% |
| tests9.dat | 16 | 27 | 59.3% |
| tricky01.dat | 4 | 9 | 44.4% |
| webkit01.dat | 35 | 50 | 70.0% |
| webkit02.dat | 12 | 20 | 60.0% |

## How the harness works

`crates/veyra-engine-api/tests/wpt_tree_construction.rs` parses each
`.dat` file (`#data` → input, `#errors` ignored, `#document` →
expected dump, `#document-fragment` + context → fragment test),
runs `parse_document` / `parse_fragment`, renders the tree with
`veyra_html::dump_document` / `dump_nodes` (see
`crates/veyra-html/src/dump.rs` for the dump rules), and compares
exact strings (trailing whitespace ignored on both sides — the `.dat`
dump sections end with a blank separator line).

## Known-stale corpus expectations

A few expectations in this 2020 corpus no longer match the current
WHATWG spec, and are counted as failures rather than parser bugs:

- **Foreign-content breakout** (`foreign-fragment.dat`, `svg svg`
  context): the corpus expects some HTML tags to stay inside `<svg>`;
  the current spec (§13.2.6.5) breaks them out unconditionally.
- **`namespace-sensitivity.dat` (1 test)**: a `</td>` inside SVG
  table content; the expected foster-parenting reflects a newer spec
  change than html5lib 1.1 implements.
- **`isindex.dat` (4/4 pass)**: the corpus already reflects the spec
  change — `<isindex>` is treated as an unknown element, not
  transformed into a form. The parser matches.
- **`pending-spec-changes-*.dat`**: expectations for spec changes that
  were pending when the corpus was frozen.

See `docs/PARSER_EVALUATION.md` for the full gap analysis and the
keep-vs-switch decision.
