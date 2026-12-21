# Dynamic Loading Evaluation (M211)
## 1. Scope
Dynamic img/script/link per M211_PLAN.
## 2. Baseline
M210 12f556e, regresi 373, jscompat 149, matrix 221/136, gate READY.
## 3. Implementation
Engine-side scan+queue in `crates/veyra-engine-api/src/lib.rs`: `DynLoad` +
per-tab `dyn_seen`/`dyn_nodes`/`dyn_queue`/`dyn_seeded` on `TabJs`;
`scan_dynamic_loads(seed_only)` walks the active document for
img/input[type=image]/link[stylesheet]/script (external classic/module +
inline), resolves URLs (blob:/data: raw, javascript: skipped), dedups by
(node, kind, url), caps seen 4096 / queue 256; seeded at end of
`load_subresources` so static elements never re-run and anything page
scripts create during the initial run counts as dynamic.
`process_dynamic_loads()` runs in `tick_js` after `after_js_for` (async
relative to the creating script; `drive_await` ticks settle awaited
evaluates), FIFO sequential (script insertion order), rescans after each
batch (dynamic script appending another). `run_dynamic_load`: inline text /
blob registry (CSP-gated per kind) / else `fetch_many_logged`
(CSP/SRI/interception/network log included); applies image cache +
`image_states` + `apply_image_sizes` + style dirty, stylesheet into
`fetched_sheets` + style dirty, script via `veyra_js::run_scripts` (inline
CSP nonce gate; load fires even if the script throws); then dispatch
`load`/`error` at the element, no bubble.
Root-cause find during gate: `script.src`/`link.href` setters were plain JS
properties (attribute never set, scan saw nothing). Added reflected members
in `crates/veyra-js/src/bindings.rs`: `install_script_members`
(src/type resolved-reflected, async/defer boolean) and
`install_link_members` (href/rel/type). `BoaRuntime::lookup_blob` in
`runtime.rs` wraps `blob_bindings::lookup_blob_url`, cfg-gated for the stub
build (battery stub initially red E0433, fixed, rerun 85/0; TND same root).
Pin flips (deliberate, behavior now exists): resize-blob check 12 (pw+bidi)
no-load pin -> blob img loads; open-pins-depth check 6 (pw+bidi) dynamic
link pin -> stylesheet applies `#060606`; playwright-element `img late`
complete false -> true (404 settles).
## 4. Gate
New `playwright-dyn-load.mjs` + `puppeteer-dyn-load-bidi.mjs`, 8 checks
each: dynamic script order+load, dynamic inline, dynamic stylesheet
applies+load, dynamic img natural 1x1, img src-change to 404 error, blob
script, blob img, script/link 404 error. **8/8 both paths; negctl M210
(`a805d080`) 0/8 both paths.** Rerun green on final binary.
## 5. Verification (builder)
Battery: default 2081/0, realtext 2102/1 (known flake
`microbenchmark_split_sane`), nodefault 2081/0, stub 85/0 (rerun after cfg
fix), TND 104/47 set identical to canonical, fuzz ok, M11 style+geometry
hashes unchanged. Regresi 368/375 in-suite; 7 reds all green isolated
rerun (5 pin flips above + `playwright-framelocator-depth` timeout flake +
`puppeteer-first-use-bidi` timing flake) = efektif 375/375. Raw 17/17,
Gate3 23/23, jscompat 149+149+6, matrix 221/136 unchanged. Final binary
debug sha256 `f7f3c65b…`, release `d52c4c69…` (cfg-only fix after chain;
default-feature code unchanged, gate+flips rerun on final binary).
## 6. Honest remainders
Detached `new Image()` (not inserted) not scanned; background-tab dynamic
loads processed only when the tab is active; slow fetch blocks the tick
(not the creating script); module dynamic script credentials fixed
SameOrigin (crossorigin attr not read); `<base>` not honored in resolution
(same as collect_resources); dynamic `<style>` append still not applied
(open-pins check 4 pin stands).

## 7. Parent verdict (2026-12-18)
DONE parent-verified. Gate 8/8 dua jalur negctl 0/8; battery 2081/2102/2081 stub 85/0 TND identik M11 utuh; regresi parent 375/375; raw 17/17; Gate3 23/23; jscompat 149+149+6; matrix 221/136. Gate READY terjaga.
