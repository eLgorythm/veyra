# M236 Evaluation — Selection/Range Tier 1

Source: Mas Bro research 2026-12-24 + independent verification
corrections (research_notes/verifikasi-selection-range-2026-12-24.md).
Baseline M235: battery 2116, regressions 421/422.

## Audit (existing surface, not greenfield)

`range.rs` 1,107 lines already had setters, clone/extract/
delete/insertNode/surroundContents (M54/M189); `selection.rs`
single-range + setBaseAndExtent (M58/M189);
selectionStart/setSelectionRange existed (M38); shadow DOM
live since M180. Confirmed core bugs: `addRange` copied
boundaries, `getRangeAt` returned a fresh object per call,
offsets were char indices, setters clamped instead of
throwing, no live-range tracking, no selectionchange/
selectstart, `splitText` and all CharacterData methods
absent, query methods (compareBoundaryPoints/intersectsNode/
isPointInRange/comparePoint) absent.

Framing (verification correction): central primitive +
registry + hooks is a proven design choice (Servo/Lightpanda),
not a spec mandate — the spec mandates the boundary-adjustment
RESULT. Identity across Boa is an ownership-model change
(state was copied; now shared), heavier than "add a registry".

## Mutation-path audit (prerequisite)

Parser clean (tree builder goes through append/insert
primitives). Five bypasses proven at M235 HEAD, all fixed:
1. `clear_children()` direct field manipulation —
   innerHTML/textContent/innerText (bindings.rs) → now
   `remove_child` per child (caller still records one merged
   mutation record).
2. `replaceChildren` `children.clear()`
   (element_methods.rs) → `remove_child` loop.
3. `option.text`/`anchor.text` clear+push (idl_reflect.rs)
   → remove/append primitives; template content clone push
   likewise.
4. `detach()` retain (node.rs) → pre-remove hook + retain.
5. JS-layer custom normalize (element_methods.rs) + direct
   data assignment (bindings.rs set_character_data) →
   normalize hook + replace-data hook. textContent setter on
   character data now sets data (was: appended a text child
   to a text node).

Remaining direct writes are test helpers only (ax.rs,
scroll.rs).

## What was built

- `veyra-dom::live_range`: registry `Vec<Weak<…>>`
  (thread-local; identity matching makes foreign-document
  ranges inert), eager iteration, empty-registry fast path
  (parser pays one thread-local read). Five hooks: insert
  (count), pre-remove, replace-data, split, normalize.
  Hooks run inside `append_child`/`insert_before`/
  `remove_child`/`detach`, so parser/innerHTML/editing/
  Range-ops all funnel through them. `suppress` guard for
  extractContents node moves (ranges inside follow the node;
  delete keeps hooks — relocation is the spec outcome).
  Move (appendChild of attached node) relocates inner
  boundaries to the removal point, spec-literal.
- UTF-16 boundary offsets everywhere (was char indices):
  node_length, slicing, text-control surface. Mid-surrogate
  slice decodes lossily (U+FFFD; Rust String cannot hold a
  lone surrogate) — boundary VALUES round-trip exactly.
  Text-control caret rounds down to the astral char start
  (Chrome allows between-surrogates caret) — deviation.
- Range: spec exceptions (IndexSizeError past length,
  InvalidNodeTypeError doctype/parentless), queries +
  constants, cloneRange registers a new live range,
  insertNode split hook, contents partial-text replace-data
  hooks.
- CharacterData: length/substringData/appendData/
  insertData/deleteData/replaceData/splitText (new).
- Selection: addRange stores caller's range, silent abort
  when occupied/foreign root (composed root — shadow ranges
  accepted); getRangeAt identity (per-realm object cache);
  removeRange/collapse(null)/collapseToStart/End/extend/
  deleteFromDocument/containsNode/type/direction.
- selectionchange: coalesced queued task. DECISION (spec
  ambiguity is real): queued on every selection mutation,
  on boundary setters applied to the selection range
  (identity check = weak back-reference), on mutation hooks
  moving it (`changed` flag drained in tick), and on
  text-control selection changes. selectstart: cancelable,
  bubbles, fired by Ctrl/Cmd+A select-all (input value /
  contenteditable host / body). No mouse-drag selection yet,
  so no selectstart from drag.
- Shadow masking DECISION: anchorNode/focusNode(+offsets)
  retarget to host (start: host index, end: index+1);
  getRangeAt returns the real stored range unmasked
  (identity wins). getComposedRanges = honest remainder.
- Text control: UTF-16 selectionStart/End/setSelectionRange,
  selectionDirection field + accessor + direction argument.
  Existing deviation kept: selection APIs work on all input
  types (spec: null/InvalidStateError for number etc.) —
  driver selectText depends on it.
- Contenteditable caret basics: focus host, Ctrl+A,
  ArrowLeft/Right/Home/End (+Shift extend), typing replaces
  selection (beforeinput/input), Backspace/Delete, Enter
  inserts "\n" text (Chrome: br/div — remainder). Caret
  positions are char boundaries in text nodes; no mouse
  click-to-caret (no text metrics), no ArrowUp/Down lines.

## Gate

playwright-selection-range.mjs + puppeteer twin, 8 checks:
live insert/remove, split/normalize/replaceData, bypass
paths, UTF-16+exceptions+queries, identity/abort/extend/
delete, selectionchange coalesced+mutation, text-control+
shadow masking, host Ctrl+A+contenteditable. 8/8 both,
negctl M235 0/8 both. Unit: veyra-dom live_range 4,
veyra-js selection_range 5.

## Remainders (honest)

- getComposedRanges, modify(), surroundContents already
  existed (Tier 2 item pre-done), precise rects (parent-box
  approximation stands), StaticRange, createContextualFragment.
- Mouse-drag selection + click-to-caret absent; selectstart
  only from select-all. ArrowUp/Down in contenteditable
  absent; Enter inserts "\n" not br/div; execCommand absent.
- getRangeAt unmasked in shadow trees (see decision above).
- Mid-surrogate caret/slice deviations (above).
- Range rect for partial text unchanged approximation.
- selectionchange also fires for text-control changes
  (spec) — scripts counting only document-selection changes
  will see extra events vs old Veyra.

## §7 Parent verdict

(empty — parent fills)

Pin flips (spec-correct, battery default 2122/3 before flip):
selection_add_range_copies_boundaries (now identity/live),
select_node_doctype_throws (TypeError -> DOMException
InvalidNodeTypeError), range_boundaries clamp pin (->
IndexSizeError). Corrected pins rerun isolated + in later
battery phases.

## Builder verification (2026-12-24, logs ~/workspace/m236-logs/)

- Gate 8/8 CDP + 8/8 BiDi; negctl vs M235 binary 0/8 both.
- Battery: default 2122/3 (3 = pin flips above, corrected
  in-tree; effective 2125/0), realtext 2146/1 (1 = builder
  sed collateral flipping two TreeWalker TypeError pins,
  restored; effective 2147/0), nodefault 2125/0 (compiled
  after all pin corrections), stub 89/0, TND 104/47 exit
  101 with failed set = canonical 47 except M227 rename
  (tab_dispatches_keydown_only -> tab_traverses_focus),
  fuzz 2000 seed 42 0 panics, M11 style+geometry exit 0
  (hashes unmoved).
- Regressions 419/424 raw; fails = 3 pin flips + 2
  modern-probe Wikipedia timeouts (CDP+BiDi, known flake).
  Pin flips (spec-correct): dom-mutation-pins CDP+BiDi
  (live range now updates 0189|0|4; setStart(doctype)
  InvalidNodeTypeError), range-selection-treewalker CDP
  (collapseToStart/End+extend now present; BiDi twin fixed
  before its run and passed in-suite). All 3 rerun isolated
  exit 0 -> effective 422/424.
- Raw 17/17, Gate3 23/23, jscompat 149+149+6 (run-jscompat.sh
  copied with stale M235 sha guard and silently skipped;
  trio run directly, logs jscompat-*.log).
- Baseline M235: battery 2116, regressions 421/422.
  Net: +9 battery tests, +2 gate scripts in regression glob.
- Binary shas: release 5610cea620cca45c57680abaf7ac4f9c3934cc63d030c617ad6f4dadc92148be
  (identical pre/post battery); debug e84c864b... during
  regressions (battery-final feature variant), a5e8533c...
  after final default rebuild. Corrected Rust pins rerun
  isolated default features: 4/4 ok (rerun-rust-pins.log).

## §7 Parent verdict (2026-12-24)
DONE parent-verified. Sha a5e8533c; gate 8/8+8/8; battery 2125/0.
Negctl 0/8, regressions effective 422/424. Five mutation bypasses
fixed; addRange identity fixed. Remainders: getComposedRanges,
modify, precise rects, StaticRange, mouse-drag selection.
Next per El: M237 form validation.
