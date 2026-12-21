# M66 — Form Submission: Evaluation

## §1. What was built

Form submission is real: fill the controls, click the submit button
(or press Enter, or call `form.submit()` / `form.requestSubmit()`),
and the browser navigates to the response — over CDP (Playwright)
and over BiDi (Puppeteer) alike. There is no `page.submitForm()`
in either driver, and none was invented: the headline is the
browser behaviour, exactly as the plan restated it.

Tier 1, as built:

- **State.** `InputState` gains `checked: bool` (default from the
  `checked` attribute); `input.checked` getter/setter, silent.
  Per-`<select>` selected-option state (indices into the option
  list, document order): defaults from the `selected` attribute,
  else the first non-disabled option for single-select, else the
  attribute set for `multiple`. `option.selected` / `select.value`
  getters + silent setters; `select.options` (indexable, `length`,
  iterable); `option.value` (attribute else text), `option.label`
  (attribute else text); `select.multiple` read-only reflection.
- **Click default action.** A non-prevented click on a checkbox
  flips checkedness; on a radio sets it and unchecks its group
  (same `name`, same form owner, same tree); both fire `input`
  then `change` on the control. A non-prevented click on a submit
  control (`type=submit`, `type=image`, `<button>` with no type
  or `type=submit`) fires the cancelable `submit` event on the
  owner form and, unless prevented, queues the navigation with
  the clicked control as the submitter. A non-prevented click on
  `type=reset` (or `form.reset()`) restores every control from
  its defaults. A prevented click toggles / submits / resets
  nothing.
- **Submission algorithm** (runtime-side, `crates/veyra-js/src/form.rs`):
  successful controls in document order, `application/x-www-form-urlencoded`
  only (space → `+`, non-ASCII → UTF-8 `%XX` uppercase hex).
  GET replaces the URL's query; POST sends the pairs as the body
  with content-type `application/x-www-form-urlencoded`, via the
  M65 `fetch_raw_with_method` (POST never touches the cache, 10 MB
  cap). `action` resolved against the document URL; absent action
  = the document URL. `method` is GET by default and for any value
  other than GET/POST (case-insensitive). Submitter `formaction` /
  `formmethod` / `formenctype` overrides read the same way.
- **Triggers.** `form.submit()` queues directly, no `submit`
  event. `form.requestSubmit(submitter?)` fires cancelable
  `submit` (with a `submitter` own-property, `null` when none);
  a non-submit-button submitter is an honest `TypeError`. Enter
  in a single-line input submits when the form has a submit button,
  else when the form has exactly one single-line text input
  (the M38 "(plan §8)" follow-up, closed). No owner form, no
  submission. `form.action` (resolved URL), `form.method`
  (lowercased, invalid → `"get"`), `form.enctype` (normalised).
- **Engine.** New `Engine::navigate_with_body(url, method, body)`
  wrapping `navigate_network_impl` with method + body; the RWS
  pre-start record, the request-phase hook query, and the
  response/auth-phase hook queries all carry the real method and
  body length (the M65 "a document navigation is always a GET"
  comment is updated, not deleted). The M50 `Continue`-with-override
  refusal is unchanged: a decision whose method disagrees with
  the navigation's own method, or with `post_data: Some(_)`, is
  still refused. The M61 response-phase and M64 auth consults
  apply to POST navigations automatically. The submit drain lives
  in `after_js_for` (single take, network-gated) — the M57 drain
  shape, one queue beside the history queue.
- **No protocol change.** BiDi methods stay 36, CDP Fetch
  unchanged. No validation: `required` / `pattern` / `minlength`
  do not block a submit (Tier 2).

## §2. Audit (what the plan found, confirmed in the code)

All ten §2 findings verified as stated before building, except
where §5 notes a correction:

1. No submission path existed (`grep submit` found only
   input-type names and layout sizing).
2. `HTMLFormElement` existed as a global with no members
   (`bindings.rs:1809`); `form.submit`, `requestSubmit`,
   `elements`, `action`, `method`, `enctype` were all absent.
3. `dispatch_click` had no default action; clicking a checkbox
   toggled nothing.
4. Enter in a single-line input explicitly did not submit
   (`runtime.rs:2538`, `:2594`).
5. No checkedness / selection state: `InputState` had no
   `checked`, `select` had no `value` accessor, no `options`,
   no `selected` on option.
6. The document loader was GET-only; the M65 client primitive
   (`HttpClient::fetch_raw_with_method`, `client.rs:385`) already
   existed and was reused, not re-built.
7. The JS→engine deferred-action pattern existed (M57
   `HistoryAction` + `after_js_for` drain) and was reused with a
   separate submit-action queue.
8. Driver facts (Playwright `selectOption` needs `select.options`
   + `option.value`/`label` + silent `option.selected`/`select.value`
   setters; `check()` is a mouse click) verified from
   `coreBundle.js` before building.
9. Fixtures: `/form-echo` + `/page-form.html` added to the
   TestServer (`server.rs`) and mirrored in the node fixtures of
   both gate scripts.
10. Interception shape: `Continue` with `post_data: Some(_)`
    is still refused on a document navigation; the form's own
    body is the request's body, not an override.

Step 0 probe (`~/workspace/m66-logs/step0-probe.log`) proved the
gap pre-code: `formSubmitType: "undefined"`,
`formRequestSubmitType: "undefined"`, `formResetType: "undefined"`,
`formAction: null`, `formMethod: null`, `formEnctype: null`,
`selectOptionsType: "undefined"`, `selectValue: null`,
`optionSelected: null`, submit click → `navigated: false`.
(`checkedReadback: true` in the probe is inconclusive — assigning
to a missing accessor creates an own JS property that reads back;
the prototype absence is the real proof.)

## §3. Design decisions (as built)

- **Runtime-side submission, engine-side navigation.** The
  runtime owns the input state + checked + selection + the DOM,
  so it builds the submission; the engine owns navigation, so
  the drain calls `navigate_with_body`. Same boundary as M57.
- **One queue, single take.** The drain in `after_js_for` takes
  the submit actions once (not a loop like history): each action
  navigates, and actions queued by the NEW document's own scripts
  are drained by that navigation's own `after_js`. A loop would
  let a page that submits on load recurse the drain unboundedly.
- **The `submit` event's `submitter` is Tier 1** (see §5(d)):
  `dispatch_event_at_node` takes a pre-built event object, so
  setting the own-property before the walk is cheap.
- **Silent setters.** Programmatic `.selected = true` /
  `.value = x` fire no events — the drivers dispatch `input` +
  `change` themselves; a setter that also fired them would
  double-fire.
- **The M57 lifecycle-burst pattern extends to input dispatch.**
  See §5(h): the CDP actor's mouse/touch/key arms now snapshot
  the loader id and emit the navigation burst on a change — the
  same shape as `Evaluate` / `CallFunctionOn` since M57.
- **`focus()` no longer collapses the selection.** See §5(i):
  the state is born with the caret at the end; the collapse
  destroyed a `select()`-made selection and broke `fill()` on
  non-empty inputs.
- **Multipart / `text/plain` submit as urlencoded in Tier 1**
  (see §5(j)): the navigation and the fields still arrive, only
  the encoding differs — documented, never silently claimed.

## §4. Gates

- Gate 0 (lib): veyra-net **28/28**, veyra-resource **57/57**,
  veyra-js lib **116/116** (M65: 97; +19 = 12 new `form.rs`
  tests + 7 new runtime tests: checkbox toggle + `input`/`change`
  order, radio-group uncheck, click-submit queues a POST +
  prevented `submit` queues nothing, `form.submit()` skips the
  event / `requestSubmit()` fires it with the submitter, Enter
  rule ×3 shapes, prevented keypress submits nothing, reset
  restores defaults), veyra-bidi lib **57/57**,
  veyra-engine-api **245/245** (all binaries).
- Gate 1 (`playwright-form.mjs`, Playwright over CDP, PRIMARY):
  **ALL STEPS OK, 35 assertions**.
- Gate 2 (`puppeteer-form-bidi.mjs`, Puppeteer over BiDi):
  **ALL STEPS OK, 34 assertions**. Evaluate-driven (see §5(b));
  Enter-submit is CDP-only.
- Gate 3: CDP 4 scripts all `{"ok":true}`
  (`playwright-intercept`, `cdp-intercept`,
  `playwright-network`, `cdp-network`) + M59–M65 BiDi scripts
  14/14 ALL STEPS OK, unmodified.
- Regressions: **69/69 runner + 7/7 raw = 76/76** (M65: 74;
  +2 new scripts, both through the runner, raw stays 7).
  Wikipedia passed in the runner's own run (no 30 s copy needed).
- Battery (driver `~/workspace/m66-logs-v/run-battery.sh`,
  1,110 s): default **1151/0** (M65: 1132; +19 exactly),
  real-text **1171/0** (1152; +19), no-default **1151/0**
  (1132; +19), stub **45/0**, paint **38/0**, bidi **78/0**
  (lib 57 + integration 21), devtools **106/0**; M11 style +
  geometry hashes unchanged (✓✓); fuzz **2000/2000, 0 panics**
  (slowest 14,419 µs); true-no-default **70/47**, failure set
  normalized-diff **identical 47/47** to M65's
  (`~/workspace/m66-logs-v/true-nodefault-failures.txt`).

## §5. Deviations

(a) **Fragment preservation is impossible.** The plan's §3.2
    says the fragment is preserved on a GET submission.
    `VeyraUrl` drops fragments at parse
    (`crates/veyra-core/src/url.rs:252-253`, M8 standing
    limitation — `hash` is always `""`). The GET gate asserts
    the query string only, never the fragment.

(b) **BiDi has NO `input.performActions`.** Verified by grep of
    `crates/veyra-bidi/src/dispatch.rs` (no `input.` arm at all)
    and of Puppeteer-core 25.16.0 (`bidi/Input.js` — `click`,
    `keyboard.press`, `type` all go through
    `browsingContext.performActions` → `input.performActions`,
    `bidi/core/BrowsingContext.js:395-396`). The plan's Gate 2
    as written (`page.click`, `keyboard.press('Enter')`) cannot
    run — Puppeteer fails with `unknown method:
    input.performActions`. Gate 2 drives clicks via
    `page.evaluate(() => el.click())` (the JS `click()` binding
    runs the default action) and `page.select()` (JS injection);
    Enter-submit is CDP-only in Gate 1. Implementing
    `input.performActions` is its own milestone, not M66.

(c) **The plan's §2.7 drain premise needed a correction in the
    runtime.** The engine's `dispatch_click` routes through
    generic `dispatch_event`, NOT `BoaRuntime::dispatch_click`
    (which is test-only). The click default-action hook therefore
    lives in `BoaRuntime::dispatch_event` (js impl) +
    `dispatch_mouse_event` + the `click()` / `dispatchEvent`
    bindings — not in `dispatch_click` (which reverted to a
    one-liner). Each choke point runs the default action exactly
    once: `dispatch_mouse_event` calls `dispatch_event_at_node`
    directly, not `dispatch_event`; the toggle's own
    `input`/`change` and the `submit` event go through
    `dispatch_js_event`/`dispatch_event_at_node`, not
    `dispatch_event`.

(d) **`submitter` on the `submit` event is Tier 1, not Tier 2.**
    `dispatch_event_at_node` (`events.rs`, `pub(crate)`) takes a
    pre-built event object, so setting the `submitter`
    own-property before the walk is cheap — implemented in
    `request_submit` (`null` when no submitter).

(e) **`form.submit()` on a form with no document URL throws
    `TypeError`** (honest error, never a guessed URL) —
    `build_submission` returns `None` and the binding throws.

(f) **Checkbox `"on"` default and submit-input `"Submit"`
    default apply on the WIRE only** (in `collect_form_data`);
    the `value` IDL still returns `""` when no `value` attribute
    (pre-existing M38 behaviour) — a known inconsistency,
    recorded, not fixed here.

(g) **`select.options` is a plain JS Array snapshot**, not a live
    `HTMLOptionsCollection` — the minimal shape Playwright's
    injected `selectOptions` needs (indexable, `length`,
    iterable); documented in the code.

(h) **Engine-side navigations from input dispatches were
    invisible to the drivers — the milestone's central find.**
    The submit itself worked from the first probe (evaluate
    `click()` and `form.submit()` navigated; the fixture saw the
    POST). But a Playwright mouse click's navigation never
    reached the driver: `page.url()` stayed stale, no
    `framenavigated`, `waitForURL` timed out — while the engine
    had already loaded the echo document (proven by a debug
    probe: the fixture was hit with the POST, and a later
    `evaluate` read the echo page's DOM). Cause: the CDP actor's
    `DispatchMouseEvent` / `DispatchTouchEvent` /
    `DispatchKeyEvent` arms never snapshotted the loader id and
    never emitted the navigation burst — the M57 pattern existed
    only for `Evaluate` / `CallFunctionOn` (where a JS `history`
    traversal via the drain was the case). Fix, in
    `crates/veyra-devtools/src/actor.rs` (the three arms, same
    shape as `Evaluate`): snapshot `current_loader_id` + the URL
    before the dispatch; on a loader change, send
    `broadcast_navigation_started`, then
    `broadcast_network_events` (drains the new document's
    events), then `broadcast_navigation_burst`; on a
    same-document URL change, send `NavigatedWithinDocument`.
    BiDi needed no change: its `script.evaluate` /
    `script.callFunction` go through the actor's
    `evaluate_on_tab` / `call_function_on_tab`, whose burst is
    emitted on the shared broadcast channel both servers listen
    to. After the fix the debug probe shows `framenavigated` +
    `domcontentloaded` + `load` for the POST navigation and
    `page.url()` updates. The touch arm is included because a
    tap's compatibility mouse sequence can submit; the key arm
    because Enter submits.

(i) **`focus()` collapsed the selection — a pre-existing M38
    bug, found by Gate 1 step 1.** Playwright's `fill()` does
    `input.select(); input.focus();` then `insertText`. Veyra's
    `focus_element` (`bindings.rs`) collapsed the selection to
    caret-at-end on every focus, so the select-all was lost and
    the insert appended: `q=default-qhello world`,
    `bio=helloline one`. The M38 fill gate only ever filled an
    empty input, so it never saw it. Fix: `focus_element` no
    longer touches `selection_start` / `selection_end` /
    `anchor` — it only snapshots `value_at_focus`. The state is
    born with the caret at the end (`ensure_input_state`,
    `bindings.rs:602-603`), and the value setter moves it to the
    end on assignment, so no M38 behaviour is lost; Chrome
    preserves a pre-focus selection. Gate 1 step 1 (fill into a
    default-valued input) is the pin.

(j) **Multipart / `text/plain` submit as urlencoded in Tier 1.**
    `form_enctype` normalises the value, but the submission
    always encodes urlencoded (plan §3.2). The navigation and
    the fields still arrive; only the encoding differs — the
    same class as M55's select-width divergence, documented
    here and in COMPATIBILITY, never silently claimed.

(k) **Gate 1 steps 3/4 proof shape.** A `submit` listener's
    count cannot be read after a navigation (the old document
    is gone). Both steps use a counting + preventing listener:
    `requestSubmit()` → count 1, no navigation (the event
    fired); `form.submit()` → the navigation proceeds despite
    the preventing listener (the event never fired). The same
    shape is used in Gate 2.

## §6. Tier 2 (named, NOT built)

- `multipart/form-data` + `text/plain` encodings.
- File inputs (`setInputFiles`, file bytes).
- Image-button `name.x` / `name.y` coordinates.
- `target` (`_blank` / named browsing contexts).
- `method=dialog`.
- Constraint validation (`required` / `pattern` / blocking
  submit).
- The `formdata` event.
- `form.elements` + the `FormData` constructor.
- Disabled `<fieldset>`.
- The `form` attribute (control outside its form).
- `defaultChecked`.
- `input.performActions` over BiDi (surfaced by §5(b) — its
  own milestone; Puppeteer `page.click` / `keyboard.press` /
  `type` need it).
- Everything carried from M65 §6 unchanged: redirect-after-POST
  method conversion (301/302/303 → GET), CDP
  `Network.getRequestPostData`, non-string fetch bodies,
  PUT/PATCH/DELETE, JS-`fetch()` interception at both phases,
  JS-`fetch()` cache bypass.

## §7. Parent verification

Parent-verified independently (2026-11-11): own debug + release
builds exit 0 (incremental, nothing to rebuild after the builder's
last fix); Gate 1 + Gate 2 re-run from the parent shell; Gate 0
counts read from the builder's logs; the three load-bearing code
sites read in full; regressions re-run; battery re-run (numbers
appended below when it lands).

**Gate 1 (Playwright, parent run): ALL STEPS OK, 35 assertions,
exit 0** (`~/workspace/m66-logs-v/gate1-parent.log`). **Gate 2
(Puppeteer, parent run): ALL STEPS OK, 34 assertions, exit 0**
(`~/workspace/m66-logs-v/gate2-parent.log`, 35 `OK` lines =
34 + summary). **Gate 0 (builder logs, parent-read):** js lib
**116/116** (12 `test form::` lines = the 12 new `form.rs`
tests), bidi **57/57**, net **28/28**, resource **57/57**;
engine-api 245/245 is the builder's count and is re-checked by
the parent battery's default suite.

**Deviations — all accepted:**
(a) Fragment: `VeyraUrl` drops fragments at parse (M8 standing
limitation); the GET gate asserts the query only. Real, scoped.
(b) No `input.performActions` over BiDi: verified — Puppeteer's
`click` / `keyboard.press` / `type` all need it, so Gate 2
evaluate-driven is the honest shape and Enter-submit is CDP-only.
`input.performActions` is now a named follow-up milestone.
(c) Hook placement: verified — the engine's `dispatch_click`
(`lib.rs:2023`) routes through generic `dispatch_event` and the
runtime's `dispatch_click` (`runtime.rs:2224`) is a one-liner, so
the hooks belong in `dispatch_event` / `dispatch_mouse_event` /
the bindings, as built.
(d) `submitter` Tier 1: accepted, cheap via the pre-built event
object.
(e) `form.submit()` with no document URL → `TypeError`: honest,
accepted.
(f) `"on"` / `"Submit"` defaults wire-only: accepted, but it is a
real inconsistency (the `value` IDL still returns `""` with no
attribute — pre-existing M38 behaviour). Follow-up: unify the
IDL default with the wire default.
(g) `select.options` as an Array snapshot: accepted — the minimal
shape the driver needs, documented in code.
(h) **Central find — verified by parent read.** The mouse arm
(`actor.rs:2065`) snapshots loader + URL before dispatch and
emits `broadcast_navigation_started` → `broadcast_network_events`
→ `broadcast_navigation_burst` on a loader change (and
`NavigatedWithinDocument` on a same-document change); the touch
and key arms (`:2118`, `:2166`) carry the identical three-call
sequence. The mechanism is right, and it fixes a latent gap for
ANY engine-side navigation from an input dispatch (a click
handler calling `history.back()` had the same invisibility),
not just forms. Gate 1 step 1 (click submit → `waitForURL`) is
the pin.
(i) **`focus()` collapse — verified by parent read, real M38
bug.** `focus_element` (`bindings.rs:693`) now only snapshots
`value_at_focus`; the state is born caret-at-end, so no M38
behaviour is lost and Chrome's preserve-selection holds. The
M38 fill gate only ever filled an empty input, which is why it
never saw the append (`q=default-qhello world`). Gate 1 step 1
(fill into a default-valued input) is the pin.
(j) Multipart / `text/plain` as urlencoded: accepted as a
documented deviation, M55 class.
(k) Counting + preventing listener proof shape: accepted — the
old document is gone after a navigation, so there is no other
way to read the count.

**Parent findings:**
1. **Gate-contention incident (not a code bug).** The parent's
   first two Gate 1 runs failed while the parent battery ran
   beside them — run 1 `waitForURL: net::ERR_FAILED` at step 1,
   run 2 `page.goto: SendRequest` at step 7 — both engine-side
   network failures against a live in-process fixture server.
   With the battery killed, the clean re-run passed 35/35. The
   standing rule extends: gate scripts run on an idle VM, never
   beside a live cargo run. The builder's 35/35 stands and the
   parent's clean 35/35 confirms it.
2. **Regressions (parent run): 68/69 runner + 7/7 raw.**
   The one failure is `playwright-wikipedia.mjs` (10 s goto
   timeout, live fetch) — proven environmental with the release
   30 s copy: `{"ok":true,"ms":3905,"title":"Internet -
   Wikipedia"}` (copy created inside the client dir, only the
   four `10_000` → `30_000` strings changed, deleted after).
   Effective 76/76 modulo the known flake.
3. **Drain-failure silence (minor observation, not a gate
   failure).** The submit drain ignores `navigate_with_body`'s
   `Result` (`lib.rs:~1512`): a submission whose navigation
   fails (network down) leaves the page silently on the old
   document with no error surface. Same shape as history-action
   failures. Follow-up: surface a failed submission (error page
   or event), do not fake a success.
4. **Battery (parent run, 2026-11-11, `~/workspace/m66-logs-v/battery-run-parent.log`, exit 0, 14:36:34–14:48:17):** default **1151/0**, real-text **1171/0**, no-default **1151/0** (each exactly +19 over M65 — the 19 new `veyra-js` tests), stub **45/0**, paint **38/0** (11 + 17 + 10), bidi **78/0** (57 + 21), devtools **106/0** (5 + 101), M11 hashes **✓✓** (style + geometry), fuzz **2000/2000, 0 panics**, true-no-default **70/47** with the failure set normalized-diff **identical 47/47 to M65**. Every count matches the builder's battery exactly.
