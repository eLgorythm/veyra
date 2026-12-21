# FrameLocator Evaluation (M184)
## §1 Scope
Playwright frameLocator resolve+click/fill, Puppeteer frame click/type.
## §2 Audit
T-01 pins in playwright-framelocator.mjs / puppeteer-framelocator-bidi.mjs;
frame.evaluate works, input/resolution do not land in child.

Root causes found by the builder audit (all confirmed by protocol
logs / diag scripts, since deleted):
1. CDP `DOM.Node` for an iframe carried no `frameId`, so Playwright
   could not map the frame-locator element to its frame.
2. Child frames were never laid out: no child geometry
   (getBoundingClientRect empty, CDP quads error, no hit-test).
3. Input dispatch was top-document only; the actor's
   `switch_to_tab(frame_id)` failed, so BiDi input to a child
   context was a no-op.
4. The iframe box was 784×0: no UA `display`, width/height
   attributes ignored; a tall atomic line box then placed it at
   negative y.
5. The child frame's utility (isolated) world was never announced,
   so Playwright's locator waited forever for that context.
6. `DOM.getFrameOwner` did not exist (Playwright click-point
   translation asks for it; Method-not-found looped the click).
7. Frame-tagged objectIds (`f<frame_id>:<id>`) were rejected by
   `DOM.*`/`Accessibility.*` id parsing (boundingBox timed out).
8. BiDi: context locator returned `[]` (Puppeteer `frameElement()`
   null → "Unsupported frame type"); child node handles came back
   as JSHandle, not ElementHandle.
9. `getComputedStyle().paddingLeft` etc. were undefined (Puppeteer
   boundingBox offset chain went NaN).
10. Input value state was per-realm: typing in the child landed,
    but reading via the main realm's `contentDocument…value` was
    empty.
## §3 Implementation
- `dom.rs`: `node_json` emits `frameId` for iframe nodes (via
  `FrameRegistry.by_node`); `dom_geometry` falls back to the merged
  geometry map for child nodes and adds the iframe offset chain;
  connected checks accept frame roots; new `DOM.getFrameOwner`
  engine arm; frame-tagged objectIds resolve in the owning frame
  runtime (`dom_resolve_target(frame_id, …)`, threaded through
  actor + server for DOM/Accessibility id forms).
- `frames.rs`: `Engine::layout_frames` lays out each child document
  at its iframe box size (fallback 300×150), merges frame-local
  rects into the shared geometry map, sets the child viewport;
  runs on every top layout while frames exist.
- Engine input: `dispatch_mouse_event_in_frame` descends into child
  frames translating to frame-local coordinates (recursing for
  nested frames); key/insert route to the owning frame runtime
  (CDP: focused-frame heuristic). Actor resolves the owning tab +
  frame for mouse/key/insert.
- Layout/style: UA `img, canvas, iframe, video { display:
  inline-block }`; iframe intrinsic width = width attr else 300,
  height = height attr else 150; atomic line boxes grow to the
  atomic height (iframe rect [8,8,400,200] in the gate fixture).
- CDP server: utility worlds created on the main frame are also
  announced for child frames (`executionContextCreated` isolated,
  same context id — the documented no-isolation deviation) on
  frame creation/navigation; `DOM.getFrameOwner` implemented
  (CDP 92 → 93 methods / 16 domains).
- BiDi: context locator returns the owning iframe node; child node
  result forms yield ElementHandle shapes under `maxDomDepth: 0`.
- JS: computed-style camel props 7 → 13 (borderRight/BottomWidth,
  paddingLeft/Top/Right/Bottom); input state shared tab-wide via
  `Rc<RefCell<HashMap>>` installed into every realm, cleared on a
  new top document.
- Gate pins flipped to spec expectations in both twin gates; no
  deviation pins remain in the gates.
## §4 Gate
- CDP `playwright-framelocator.mjs`: 6/6 (visible, click lands
  clicks===1, fill lands value==='hello-frame', frames baseline,
  frame.evaluate baseline, textContent 'idle').
- BiDi `puppeteer-framelocator-bidi.mjs`: 4/4 (frames, click lands,
  type lands, evaluate baseline).
- Negctl vs the M183 binary: CDP 2/6 (only frames/evaluate
  baselines pass), BiDi 2/4 (only frames/evaluate pass) — see §5.
## §5 Verification numbers
Builder 11-phase driver in `~/workspace/m184-logs/`
(`run-verification.sh`, tally `builder-verification-tally.txt`),
all phases DONE. Binaries: debug `cbc27437…`, release
`5ff8408c…` (touch-forced rebuild reproduced both shas exactly).
- Gate: CDP 6/6, BiDi 4/4. Negctl vs M183: CDP 2/6 (1/2/3/6
  fail), BiDi 2/4 (2/3 fail).
- Gates-prev: M153 44, M163 13, M164 12+2, M165 10, M166 14,
  M167 14, M168 17, M169 17, M170 28, M171 18, M172 18, M173
  15+3, cors-fetch 32, M120 ok×3, M174 15+1 ×2, M128 7×2, M175
  20+1 ×2, M176 12+4 ×2, M178 12+1 ×2, M177 17+1 ×2, M179 16×2,
  M180 15×2, M181 13×2, M182 14×2, M183 6×2 — all green.
- Battery (`--no-fail-fast`): default 1963/0, realtext 1982/1,
  nodefault 1962/1, stub 83/0, true-nodefault 104/47 with the
  failed set identical to the canonical 47. The realtext +
  nodefault failure is the known `m12_probe_layouts_stay_out_of_phases`
  flake (isolated re-run 1/1 ok, `m12-isolated.log`). Fuzz exit 0;
  M11 style + geometry hashes unchanged (exit 0).
- Regressions 301/301, raw 17/17, Gate3 23/23, jscompat
  96/0/0 both paths + cross 6/6, lib veyra-js 371/371, workspace
  lib sum 1023, matrix 205/99, CDP 93 methods / 16 domains.
- Run-1 incidents (fixed, driver re-run in full): battery sole
  failure was `dom_out_of_scope_methods_unknown` still listing
  the now-implemented `DOM.getFrameOwner`; regressions 300/301
  was playwright-keyboard button y (atomic ascent = height for
  every atomic) — fixed with per-atom `baseline_off`, pin now
  y=17.2. A VM restart killed the re-run mid-battery; resumed
  from phase markers.
## §6 Deviations
- External child-frame stylesheets are not applied in child layout
  (UA + inline author sheets only) — Tier 1.
- Touch/wheel input is not frame-routed (mouse/key/insert only).
- `borderRightWidth`/`borderBottomWidth` computed values reuse the
  left/top shorthand logic (approximation).
- CDP key/insert routing uses a focused-frame heuristic (child
  runtime holds the active element while the top active element is
  absent/body/html/iframe/frame).
- Isolated/utility worlds share the frame's main context id (the
  pre-existing no-isolation deviation, now also for child frames).
- Child-frame paint is still not composited (M179 deviation,
  unchanged).
## §7 Parent verdict
PASS — parent-verified 2026-12-10. Independent driver in
`~/workspace/m184-logs-v/` (copied drivers, L= updated in all six,
diff vs builder = L only): both binary shas reproduced exactly
(debug cbc27437…, release 5ff8408c…); gate CDP 6/6 + BiDi 4/4;
negctl vs M183 CDP 2/6 + BiDi 2/4; gates-prev all green; battery
default 1963/0, realtext 1982/1 (sole failure known timing flake
`timings_recorded_for_simple_page`), nodefault 1963/0, stub 83/0,
true-nodefault 104/47 set-identical canonical; fuzz + M11 hashes
unchanged; regressions 301/301, raw 17/17, Gate3 23/23, jscompat
96/0/0 both + 6/6, matrix 205/99, CDP 93/16. Driver died twice
mid-battery (VM restart + watchdog tick timeout); resumed by phase
markers, clean phases not re-run. §6 deviations accepted as
recorded follow-ups.
