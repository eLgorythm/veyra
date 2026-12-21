# cloneNode Evaluation (M186)
## §1 Scope
cloneNode/append/prepend.
## §2 Audit
Testing re-run 7: absent total.
## §3 Implementation
- `Node.cloneNode(deep)` on node proto, delegating to existing
  veyra-dom `clone_node` (attrs copied; listeners/shadow root
  not cloned; shadow root clones as fragment).
- ParentNode `append`/`prepend` installed on Element, Document,
  DocumentFragment protos only: args converted first (strings
  become text nodes), inserted in order via insert_before,
  MutationObserver childList records for removals + addition.
- Document-fragment gate pin 8 flipped absent -> present.
## §4 Gate
Twin gates playwright-clonenode.mjs / puppeteer-clonenode-bidi.mjs:
10/10 both (shallow/deep clone, listener non-copy, append/prepend
order, move semantics, fragment, text/fragment clone; nd1/nd2).
Negctl vs M185: 2/10 both (only nd baselines).
## §5 Verification numbers
Builder 11-phase driver ~/workspace/m186-logs/, all DONE.
Binaries debug f5f70dcf…, release a3184221…, sha-reproduced.
Gate 10/10 both, negctl 2/10 both, gates-prev green (incl.
M184 6+4, M185 8x2), battery clean 1963/0, 1983/0, 1963/0,
stub 83/0, TND 104/47 set-identical, fuzz/M11 unchanged,
regressions 303/303 (301+2 new gates; first run 301/303 was
the fragment absent-pin, flipped, rerun green), raw 17/17,
Gate3 23/23, jscompat green, CDP 93/16. Driver died once
mid-battery (VM restart), resumed by markers.
## §6 Deviations
- replaceChildren/before/after not in scope.
- cloneNode options-object form not supported (boolean only).
- Form control value/checked cloning follows attribute copy
  only (no dirty-value cloning).

## §7 Parent verdict (2026-12-11)

PASS. Parent-measured: gate 10/10 both drivers, negctl 2/10 both
vs M185 (checks 1-8 fail, 9-10 control pass), regressions
303/303, raw 17/17, Gate3 23/23, jscompat green both + 6/6,
battery clean (default/realtext/nodefault/stub/fuzz/m11 exit 0),
TND 104/47 set identical, M11 hashes unchanged, CDP 93/16,
matrix 205/99, both binary shas reproduced. Deviations as §6:
replaceChildren/before/after out of scope; cloneNode boolean
form only; form dirty-value not cloned. This closes the last
item of the Testing re-run 7 fix queue (M184 frameLocator,
M185 worker-throw, M186 cloneNode).
