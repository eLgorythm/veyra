# M66 PLAN — Form Submission

El picked **Form submission** (2026-11-11 13:30 WIB) as the next milestone after
the M62–M65 chain. The M65 POST primitive unblocks it: a form can finally
submit, because the document loader can now POST and render the response.

## §1. Headline (restated honestly)

There is no `page.submitForm()` in Playwright or Puppeteer. The real user
pattern is: fill the controls, then click the submit button / press Enter /
call `form.submit()` / `form.requestSubmit()` from JS, and the browser
navigates to the response. **That is what this milestone builds and gates.**
Both drivers are real gates (Playwright over CDP as Gate 1, Puppeteer over
BiDi as Gate 2) because form submission is engine behaviour visible on both
protocols — no new protocol command exists, so there is no raw gate.

## §2. Audit — what exists today (parent-verified, 2026-11-11)

1. **No submission path at all.** `grep submit` over the Rust crates finds
   only input-type names and layout sizing. M56's note stands: "Form
   submission still does NOT exist."
2. **`HTMLFormElement` exists as a global with NO members**
   (`crates/veyra-js/src/bindings.rs:1809`, M54 table). `form instanceof
   HTMLFormElement` works; `form.submit`, `form.requestSubmit`,
   `form.elements`, `form.action`, `form.method`, `form.enctype` are all
   absent (calling one is a `TypeError` today — honest, keep that for
   anything Tier 2).
3. **`dispatch_click` has no default action.** `runtime.rs:2224` fires the
   `click` event and returns whether default was prevented; nothing runs
   after it. The engine twin (`lib.rs:2023`) is the same. Clicking a submit
   button today fires listeners and nothing else. Clicking a checkbox
   toggles **nothing** — no toggle code exists anywhere.
4. **Enter in a single-line input explicitly does NOT submit.**
   `runtime.rs:2538` ("`Tab`, `Enter` in a single-line input, `Escape` …
   dispatch `keydown` only — no focus traversal, no form submit (plan
   §8)") and `:2594` ("nothing in a single-line input (no submit — plan
   §8)"). The "(plan §8)" is the M38 keyboard plan's named follow-up.
   **M66 closes it.**
5. **No checkedness state, no selection state.** `InputState`
   (`runtime.rs:529`) is `{value, default_value, selection_start,
   selection_end, anchor, value_at_focus}` — no `checked`, no selected
   option. `grep checked|selected` finds no state anywhere. `select` has
   no `value` accessor (the one `define_accessor("value")` at
   `bindings.rs:2098` is input/textarea only), no `options`, no `selected`
   on option. `HTMLSelectElement` / `HTMLOptionElement` exist as globals
   (M54 table) with no members of their own.
6. **The document loader is GET-only.** `navigate_network_impl`
   (`lib.rs:2964`) fetches via `client.fetch_raw_with_headers` /
   `fetch_raw_with_headers_no_cache`; the M50 hook consult builds the query
   with hardcoded `method: "GET"` (`lib.rs:~3020`); the M50 pre-start
   records the RWS with method `"GET"`, body length 0, with the comment
   "a document navigation is always a GET with no body" (M65). **M66
   changes that sentence**: a form POST navigation is a document navigation
   with method POST and a body. The M65 client primitive it needs already
   exists: `HttpClient::fetch_raw_with_method` (`client.rs:385`), which
   enforces `use_cache = use_cache && is_get` and the 10 MB cap.
7. **The JS→engine deferred-action pattern exists (M57).** JS queues
   `HistoryAction`s in the runtime; `after_js_for` (`lib.rs:1431`) drains
   them after every JS entry point (`after_js`, `:1423`) and from the tick
   loop (`tick_js`, `:1842`). **M66 reuses the drain, not the enum**:
   a separate submit-action queue in `HostState`, drained in
   `after_js_for` right after the history actions. The builder MUST verify
   the CDP mouse path (`Input.dispatchMouseEvent`) and the BiDi input path
   reach `after_js`/`after_js_for` after dispatching — a trigger that
   queues a submit but never drains is a silent no-op. If a path does not
   reach the drain, adding the call there is in scope (same class as the
   M60 pump fix).
8. **Driver facts (parent-read from driver source).**
   - Playwright `selectOption` (`coreBundle.js`, `_selectOption` →
     `injected.selectOptions`) spreads `select.options`, reads
     `option.label` / `option.value`, then does `select.value = void 0`,
     `selectedOptions.forEach((option) => option.selected = true)`, and
     dispatches `input` + `change` on the select itself. So a
     Playwright-driven gate needs: `select.options` (indexable, `length`,
     iterable), `option.value`, `option.label`, `option.selected` setter,
     `select.value` setter. The setters must be **silent** (Chrome fires
     no events for a programmatic `.selected = true` or `.value = x` —
     the injected script dispatches the events itself; a setter that
     also fired them would double-fire).
   - Playwright `check()` clicks the element (mouse path) — engine-side
     click-toggle covers it. Puppeteer's `page.select()` works the same
     way as Playwright's (JS in the page).
   - Playwright `fill()` already works (M38).
9. **Fixtures.** The TestServer (`crates/veyra-engine-api/tests/server.rs`)
   has `/echo-post` (M65: JSON `{method, body, contentType}`) and
   `/page-post.html`. **M66 adds** `/form-echo` (returns an HTML page
   echoing the method + the parsed received fields, so a gate asserts the
   navigated document's content) and `/page-form.html` (a form with text /
   hidden / checkbox / radio / select / textarea / submit / reset, plus a
   second GET form). The route table has no header column (M42/M64
   precedent) — parse query/body inside the handler like `/echo-post`
   does.
10. **Interception shape.** `InterceptQuery` carries `method` but no
    `post_data` field; the `Continue` decision carries `post_data` as an
    OVERRIDE, and the engine honestly refuses a non-GET method override
    or a postData override on a document navigation (`lib.rs:~3035`,
    M50/M60 rule). **That rule stays.** For a form POST the engine keeps
    its own body: the query carries the real method (`"POST"`), and a
    `Continue` decision with `post_data: None` fetches with the form's
    body; a decision with `post_data: Some(_)` is still refused exactly
    as today (it is an override, not the request's own body). The M61
    response-phase and M64 auth consults live inside
    `navigate_network_impl` after the fetch, so a POST navigation gets
    them automatically once the fetch carries method + body.

## §3. Design

### §3.1 State (the prerequisite — no state, no submission)

- **Checkedness.** Checkbox/radio checked state lives beside `InputState`
  (same map, new field, or a parallel map — builder's choice, but it must
  survive exactly like `value` does: same keying, same lifetime). Default
  from the `checked` ATTRIBUTE. `input.checked` getter/setter (silent —
  Chrome fires no events). `defaultChecked` is a follow-up (the attribute
  is the source of truth for reset).
- **Selection.** Per-`<select>` selected-option state (indices into the
  option list, in document order). Default: options with the `selected`
  attribute; if none and the select is single-select, the first
  non-disabled option (spec default; `disabled` on an option is an
  attribute read — no new state). `multiple` selects keep the attribute
  set. `option.selected` getter/setter (silent), `select.value`
  getter/setter (silent; setting an unmatched value selects nothing),
  `select.options` (indexable + `length` + iterable — the minimal shape
  Playwright's injected script needs), `option.value` (the `value`
  attribute, else the option's text), `option.label` (the `label`
  attribute, else the option's text), `select.multiple` (attribute
  reflection, read-only).
- **Click toggle.** A non-prevented click on a checkbox flips its
  checkedness; on a radio it sets it checked and unchecks the other
  radios of the same group — same `name`, same form owner (both formless
  counts as the same group), same tree (no shadow DOM exists, so
  same-document is the tree). A toggle fires `input` then `change` on
  the control (Chrome order). A prevented click toggles nothing.
- **Reset.** A non-prevented click on `type=reset` (or `form.reset()`)
  restores every control from its defaults: value ← `value` attribute
  (via the existing `default_value`), checked ← `checked` attribute,
  select ← default selection. Same state machine as §3.1, no new
  mechanism. `form.reset()` is Tier 1 with it.

### §3.2 The submission algorithm (engine/Rust, urlencoded only)

The runtime builds the submission (it owns the input state + checked +
selection + the DOM); it queues a submit action carrying
`(url, method, body)`; the engine navigates. **Why runtime-side:**
the engine cannot read `InputState` without a runtime call, and the
M57 drain already crosses that boundary in the other direction.

- **Successful controls** (spec order = document order): named, not
  disabled. Checkbox/radio only when checked. Select → each selected
  option contributes `name=value`. Input/textarea → `value`. The
  submitter (when one triggered it) contributes `name=value`. `type=file`
  contributes nothing (no files exist in Veyra). `type=button` /
  `type=reset` contribute nothing. `<datalist>` does not exist.
  **Disabled `<fieldset>` is Tier 2** (fieldset/legend layout itself is
  still an open M55 follow-up; a lone `disabled` attribute on a control
  IS honoured).
- **Encoding:** `application/x-www-form-urlencoded` — percent-encode per
  spec (space → `+`). `enctype="multipart/form-data"` and
  `"text/plain"` are **Tier 2**; in Tier 1 a form declaring them submits
  as urlencoded and the deviation is documented in the eval and in
  COMPATIBILITY (same class as M55's select-width divergence — the
  navigation and the fields still arrive, only the encoding differs;
  never a silent claim of multipart).
- **Target:** `action` resolved against the document URL (no `<base>`
  support — standing limitation, already documented); absent action =
  the document URL. `method` is GET by default and for any value other
  than GET/POST (case-insensitive — `method="put"` submits as GET, per
  spec). Submitter overrides `formaction` / `formmethod` /
  `formenctype` are read from the submitter the same way — **Tier 1**.
- **GET:** the encoded pairs replace the URL's query; the fragment is
  preserved. **POST:** body = the encoded pairs, content-type
  `application/x-www-form-urlencoded`, via `fetch_raw_with_method`
  (M65: POST never touches the cache, 10 MB cap applies).
- **Navigation:** the submission pushes a history entry and loads the
  response as a document — i.e. a new engine entry
  `navigate_with_body(url, method, body)` wrapping
  `navigate_network_impl` with method + body parameters. The GET path
  is the existing call with `("GET", None)`; the M52 no-push twin keeps
  working (traversals are GET). The RWS pre-start record carries the
  real method + body length (the M65 "always a GET" comment is updated,
  not deleted).
- **JS reflections (cheap, spec-visible, Tier 1):** `form.action` (the
  RESOLVED URL, per spec — not the raw attribute), `form.method`
  (lowercased, invalid → `"get"`), `form.enctype` (normalised value).
  `form.elements` and the `FormData` constructor are **Tier 2**.

### §3.3 Triggers and the `submit` event

The chain is the same for every trigger: **event → not prevented →
`submit` event (cancelable) → not prevented → queue the navigation.**

- `form.submit()` — NO `submit` event (spec), queues directly.
- `form.requestSubmit(submitter?)` — fires cancelable `submit` at the
  form; prevented → nothing. A submitter that is not a submit button →
  honest `TypeError`. The event's `submitter` property is Tier 2 if
  the `Event` struct cannot carry it cheaply (document it either way).
- **Click** on a submit control (`type=submit`, `type=image`,
  `<button>` with no type or `type=submit`): the click dispatches; if
  its default was NOT prevented, the default action fires `submit` on
  the owner form; if THAT is not prevented, the navigation queues with
  the clicked control as the submitter. `type=image` submits like a
  submit button in Tier 1; its `name.x` / `name.y` coordinates are
  **Tier 2** (the CDP mouse path has coordinates, the synthetic
  `dispatch_click` does not — do not fake them).
- **Enter** in a single-line input inside a form: the M38 no-submit
  branch in `dispatch_key_event` gains the implicit-submission rule —
  submit when the form HAS a submit button, else submit when the form
  has exactly ONE single-line text input. A prevented keydown/keypress
  submits nothing. Textarea Enter stays a line break. This is the
  "(plan §8)" M38 named.
- **No owner form, no submission.** A control outside any `<form>`
  (and with no `form` attribute — the attribute is Tier 2) has no
  submit default action. `form.submit()` on a form that is not in a
  document still navigates (spec: it does — the form's owner document
  URL is the base; if there is no document URL, honest error, never a
  guessed URL).

### §3.4 What does NOT change

- No protocol change (BiDi methods stay 36, CDP Fetch unchanged).
- No engine change to the hook consults beyond threading method + body
  through the existing two sites (§2.10).
- No validation: `required` / `pattern` / `minlength` do NOT block a
  submit in Tier 1 (constraint validation is Tier 2). A submit always
  proceeds. Document it — do not claim validation exists.
- JS `fetch()` still bypasses interception (M50 limitation, unchanged).

## §4. Gates

- **Gate 0 (lib):** the urlencode encoder (space → `+`, reserved chars,
  non-ASCII → UTF-8 percent-encoded); successful-controls collection
  (disabled excluded, unchecked box excluded, unchecked radio excluded,
  select multi-value, submitter name/value, file contributes nothing);
  checkbox toggle + radio-group uncheck; select default selection
  (attribute set / first option / `multiple`); submit-event prevention
  (a prevented `submit` queues nothing); the Enter rule (button present
  → submit; single text input, no button → submit; two text inputs, no
  button → no submit).
- **Gate 1 — Playwright over CDP (PRIMARY, new script
  `playwright-form.mjs`):** fill text (`fill()`), `check()` on checkbox
  + radio, `selectOption()` (single + multiple), click submit →
  `waitForNavigation` → assert the landed URL + the `/form-echo` page
  shows the fields; GET form (query string in the URL, fragment kept);
  POST form (body echoed, method POST); `requestSubmit()` via evaluate
  (submit listener fires); `form.submit()` via evaluate (submit
  listener does NOT fire); Enter in a single text input submits;
  a `submit` listener calling `preventDefault()` → no navigation;
  reset button restores defaults (value + checked + selection).
- **Gate 2 — Puppeteer over BiDi (new script
  `puppeteer-form-bidi.mjs`):** the same assertions over BiDi
  (`page.click`, `keyboard.press('Enter')`, `evaluate`).
- **Gate 3:** CDP 4 scripts + M59–M65 BiDi scripts green, unmodified.
  Regression total becomes **76** (74 + the 2 new scripts; both go
  through the runner, raw count stays 7).
- **Step 0:** before writing code, a probe log proving the gap — e.g.
  `form.submit is: undefined`, a submit click that does not navigate,
  `input.checked = true` reading back `undefined`. Keep the probe in
  `~/workspace/m66-logs/step0-probe.log`.

## §5. Deviations (builder fills; parent judges)

Log every deviation from this plan with (a) what changed, (b) why,
(c) the evidence. Pre-known candidates: the `submitter` property on
the `submit` event; multipart fallback; anything in §3.4 that turns
out to need code after all.

## §6. Tier 2 (named, NOT built)

`multipart/form-data` + `text/plain` encodings; file inputs
(`setInputFiles`, file bytes); image-button `name.x`/`name.y`;
`target` (`_blank` / named browsing contexts); `method=dialog`;
constraint validation (`required`/`pattern`/blocking submit);
the `formdata` event; `form.elements` + `FormData` constructor;
disabled `<fieldset>`; the `form` attribute (control outside its
form); `defaultChecked`; `submitter` on the `submit` event (if not
done in Tier 1).

## §7. Parent verification (parent fills after the build)

## §8. Numbers to beat / hold

Battery baselines post-M65: default 1132, real-text 1152, no-default
1132, stub 45, paint 38, bidi 78, devtools 106, true-no-default 70/47,
M11 hashes unchanged, fuzz 2000/2000, regressions 74/74. Gate 0 adds
only the new tests; every other total must move by exactly the new
test count.
