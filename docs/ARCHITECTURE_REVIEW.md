# Architecture Design Review — Veyra (AUDIT ONLY)

Date: 2026-11-09. Scope: the whole workspace (`~/workspace/veyra`,
15 crates, **81,958 lines of Rust**). Method: read every
`Cargo.toml`, read the facade + hot paths, grep for the claimed
invariants. No source was changed, no test or build was run.

**Caveat on line numbers:** milestone M45 is concurrently
editing `crates/veyra-style/src/computed.rs` and
`crates/veyra-engine-api/src/lib.rs`. Line numbers cited for
those two files are as read during this review and may shift
by a few lines; structure and identifiers are stable. All other
line numbers are exact as of this review.

## 1. Crate dependency graph (verified from `Cargo.toml`)

```
veyra-dom            (leaf, 0 veyra deps)
veyra-css            (leaf, 0 veyra deps)
veyra-html           -> dom
veyra-core           -> dom, html
veyra-style          -> css, dom, html
veyra-layout         -> dom, css, style, html
veyra-net            -> core
veyra-js             -> core, css, dom, html, style   (+ boa_engine/boa_gc, optional)
veyra-resource       -> dom, core, css, style, net, html
veyra-paint          -> dom, core, css, style, layout, resource (+ skia/fontdue/png/fontdb/rustybuzz, optional)
veyra-compositor     -> dom, layout, paint             (+ dev: html, style)
veyra-engine-api     -> dom, html, core, css, style, layout, paint, compositor, net, js, resource
veyra-cli            -> dom, html, css, style, layout, paint, core, net, engine-api, js, resource, devtools, bidi
veyra-devtools       -> engine-api, core
veyra-bidi           -> devtools, engine-api, core
```

Crate sizes (lines of Rust, `src` only): layout 11,485 · js
10,993 · devtools 6,580 · html 5,955 · cli 4,771 ·
engine-api 4,699 · style 3,283 · css 3,231 · bidi 3,150 ·
paint 2,679 · net 2,365 · resource 1,782 · compositor 1,568 ·
dom 1,378 · core 1,205.

**Verdict: the graph is a DAG — no dependency cycles in
normal dependencies.** Two wrinkles, both test-only:
- `veyra-paint` has a **dev-dependency on `veyra-engine-api`**
  (`veyra-paint/Cargo.toml`, `[dev-dependencies]`), while
  engine-api normally depends on paint. Cargo-legal, but it
  means the paint crate's tests pull in the whole engine.
- `veyra-layout → veyra-html` and `veyra-style → veyra-html`
  are declared as **regular** dependencies, but every use is
  inside `#[cfg(test)] mod tests` (layout: `grid.rs:1256`,
  `inline.rs:938`, `layout.rs:1102`; style: `computed.rs:656`
  `doc_from` helper). `veyra-compositor` does this correctly
  (html/style under `[dev-dependencies]`). The shipped build
  graph of layout/style carries a parser dependency it never
  uses outside tests.

**Documented deviation, verified:** `veyra-bidi` depends on
`veyra-devtools` (not only on engine-api) to reuse the
`EngineActor`. The `veyra-bidi/Cargo.toml` header comment
states the reason honestly (actor types are parameterized by
engine-api types; no actor-level helper exists). It is a
server-on-server dependency, not a layering accident — but it
is one, and the doc should say so (see §7, debt #8).

## 2. Layering: what `ARCHITECTURE.md` §2 claims vs reality

`docs/ARCHITECTURE.md` §2 ("Layering (strict, bottom-up)")
states four rules. Verification:
- **Rule 1** ("a lower crate never imports an upper crate"):
  HOLDS for normal dependencies (DAG above).
- **Rule 2** ("platform code depends only on
  `veyra-engine-api`"): HOLDS in spirit, VIOLATED in letter
  twice — `veyra-cli` depends on `veyra-devtools` +
  `veyra-bidi` directly (defensible: the CLI *is* the host
  binary that launches the servers), and `veyra-bidi` depends
  on `veyra-devtools` (see §1).
- **Rule 3** (engine owns parsing/DOM/style/layout/paint/
  navigation/resources): HOLDS.
- **Rule 4** (plain Rust APIs between crates): HOLDS.

**The §2 diagram itself is stale and should not be used as a
map.** It still shows layout/paint/compositor/js as
"(future)" with "DONE (M3–M5)" annotations, and it omits
`veyra-resource`, `veyra-cli`, and `veyra-bidi` entirely.
The rules survived; the picture did not keep up with
M3–M22. (Also note: `ARCHITECTURE.md` §3 runs to §3.47
(M44); there is no §3.x for the M43 probe — correct, it was
diagnostic, not a milestone.)

## 3. Request flow: one navigation end-to-end

`Engine::navigate_network` (`crates/veyra-engine-api/src/
lib.rs:2255`, cfg-gated twin at :2348):

1. `begin_navigation` (:2161) — mints the loader id, fires
   the `NavigationMilestone::Started` hook (M44).
2. Document fetch — `http_client.borrow_mut().fetch_raw(...)`
   through `Rc<RefCell<Box<dyn HttpClient>>>` (shared with
   the resource loader and the `fetch()` hook).
3. `load_html` (:2360) — `browser.load_html_in_active`
   (core `Tab` parses via `veyra_html::parse_document`,
   `crates/veyra-core/src/tab.rs:57`); `mark_style_dirty()`;
   `setup_js_for` (builds the tab's `BoaRuntime`); fires
   early DCL (M44) — after parse, before subresources.
4. `load_subresources` (:2453) — M44 batched `fetch_many`
   (stylesheets+scripts → `computed_styles()` → images),
   results applied in document order.
5. `computed_styles()` (:1934) — `StyleEngine::compute`
   (`crates/veyra-style/src/computed.rs:557`) → `compute_map`
   (:440): pre-order walk over **all** descendants, one
   `compute_element` (:310) each. Cached by document pointer
   + dirty flag; `layout()` re-enters it first
   (`layout_with_measurer`, :2860: `let _ =
   self.computed_styles();`).
6. `layout()` (:2855) → `paint()` (:2910, display list) →
   `composite()` (:3004, layers + damage + software backend).

**Seams (real abstractions):**
- `HttpClient` trait (`crates/veyra-net/src/client.rs:223`,
  `: Send`) — 5 implementors (Hyper/Null/Counting/Stub/
  Canned); `fetch_many` has a sequential default, Hyper
  overrides it (M44).
- `JsRuntime` trait (`crates/veyra-js/src/runtime.rs:387`)
  with a clean value type: `JsValue` (:68) is a plain enum
  (`Undefined/Null/Bool/Number/String/Object(JsObjectId)`) —
  it contains **no Boa types**.
- `TextMeasurer` trait (`crates/veyra-layout/src/text.rs:13`)
  with a stub measurer and a real fontdb+rustybuzz one
  behind `real-text`.

**Where concrete types leak through (the seam is not used
at the composition point):**
- `TabJs.runtime` is `Option<BoaRuntime>` — **concrete**
  (`lib.rs:124`), constructed as `BoaRuntime::new(doc)`
  (:829). `engine-api` imports `JsRuntime` (:52) but never
  holds a `Box<dyn JsRuntime>`. Swapping the JS runtime
  means editing engine-api, not just implementing the trait.
  The spec's "Boa behind a replaceable abstraction" is
  half-true: the trait exists and the value types are clean,
  but composition is Boa-concrete.
- `bindings.rs` (`crates/veyra-js/src/bindings.rs:61-71`)
  imports `boa_engine`/`boa_gc` directly — DOM bindings are
  Boa-specific by construction. That is contained inside
  veyra-js (good), but it means a runtime swap also rewrites
  every binding, not just the trait impl.

## 4. The `Engine` facade: measurement

`crates/veyra-engine-api/src/lib.rs`: **3,170 lines**;
crate total 4,699 (`dom.rs` 677, `network.rs` 852).
`pub struct Engine`: **30 fields**. **101 `pub fn` + 23
private `fn`** in `lib.rs`, across 4 `impl` blocks.
Largest `pub fn` families (by name prefix): `set_*` ×11,
`composite*` ×6, `layout*` ×5, `dispatch*` ×5, `paint*` ×4,
`navigate*` ×4, `mark_*` ×4.

**Judgement: a large coordinator on the way to a god struct,
but not one yet — and the drift is being managed.**
Mitigations already in place: `dom.rs` (M27 DOM registry)
and `network.rs` (M39 `NetworkLog`) were extracted out of
`lib.rs`; per-tab state lives in `TabJs` (`lib.rs:121`, 11
fields: runtime, dom_registry, geometry_map,
style_snapshot, active_touches, scripts_run, network_log,
current_loader_id, network_sink, max_touch_points,
js_setup_errors); the sub-engines (`StyleEngine`,
`LayoutEngine`, `PaintEngine`, `Compositor`,
`ResourceLoader`, `HyperClient`) own their domains.
What is still inline in `Engine`: navigation orchestration
(begin/load/subresources), the browser-context registry
(`browser_contexts`, `next_browser_context_id`), init
scripts, the navigation hook, and all CDP/BiDi-facing
input-dispatch helpers. If it grows another ~30 methods
without extraction, the "facade" becomes the codebase's
center of gravity. Extraction candidates, in order:
navigation → a `Navigator`; `dispatch_*` (mouse/key/touch)
→ an `InputDispatcher`; context registry → a
`ContextRegistry` module.

## 5. Memory management axis

### 5.1 Caches: which have budgets, which do not

| Cache | Bound | Eviction | Evidence |
|---|---|---|---|
| HTTP cache (`MemoryCache`) | 100 entries / 20 MiB **per context** | **FIFO, oldest-first, tested** | `crates/veyra-net/src/cache.rs:54`, `NetConfig` (`client.rs:28-41`); test `eviction_oldest_first` (`cache.rs:312`) |
| Resource loader (per document) | 64 resources / 5 MiB each / 32 MiB total | hard reject (`TooManyResources`) | `crates/veyra-resource/src/loader.rs:262-264,376` |
| Image cache (`ImageCache`) | **none** | **none** — only manual `clear()` | `crates/veyra-resource/src/cache.rs:24-41` |
| `fetched_sheets` / `script_sources` | **none** | **none** — only `Engine::clear_data` | `lib.rs:2685-2690` |
| `CookieJar` (per context) | **none** (count) | expired-only purge | `crates/veyra-net/src/cookies.rs:130-186` (`purge_expired`, replace-same-key) |

The HTTP cache is the **only** cache with real eviction.
`ImageCache` holds decoded RGBA pixels (`w × h × 4` bytes
each) with no cap and no eviction; it is shared across
navigations until someone calls `clear_data`. Same for
`fetched_sheets`/`script_sources`: unbounded `HashMap<(String,
String), …>` that grow with every distinct URL for the whole
engine lifetime. `CookieJar` is bounded only by context
disposal (M42) and expiry purging. A long-lived session
grows without bound in four of five caches.

Two extra per-load costs worth naming:
- `ImageCache::entries()` / `entries_for()` **clone the
  whole map into a fresh `HashMap` on every call**
  (`cache.rs`, `entries`/`entries_for`/`sizes`/`sizes_for`);
  `paint_engine.set_images(self.image_cache.entries_for(&ctx))`
  (`lib.rs:2646`) therefore copies every cached entry once
  per navigation.
- `StyleEngine::compute` clones the whole `StyleMap` into
  its cache (`computed.rs:557`: `self.cached =
  Some(map.clone())`) — cheap per entry (`Rc` clones), but
  it is a full `Vec` copy per style pass.

### 5.2 The known leak: still there, still justified

`Box::leak` at `crates/veyra-layout/src/text.rs:505`
(face cache, M15). The justification is documented in the
code (`text.rs:222-240`): `rustybuzz::Face<'a>` borrows its
bytes and has no owning constructor, so the bytes are
leaked once per distinct font file; the leak is **bounded
by the sum of distinct font files resolved in the process
lifetime** and accounted by `leaked_font_bytes()`
(`text.rs:465-466`, `Cell<usize>` counter). M15 measured
1,468,640 bytes. The comment explicitly warns that webfonts
would need an evicting cache. **Verdict: still justified
for system fonts; the hazard is documented, not hidden.**
It becomes a real leak the day webfonts land.

### 5.3 Allocation pressure on hot paths (measured context)

Style (`computed.rs`): 27 `.clone()` call sites in the
file. Per element, `compute_element` does
`parent_customs.clone()` + `customs.clone()` into the new
`ComputedStyle` (full custom-property map clone per
element), a ~72-property `all_props` loop with a linear
`regular.iter().find()` per property, and
`RuleIndex::candidates()` allocates + sorts + dedups a
`Vec<usize>` per element. (M45 is profiling/fixing this
right now — this review does not duplicate that work.)
No `unsafe impl Send` / `unsafe impl Sync` anywhere in the
workspace: `!Send` is by construction (`NodeRef =
Rc<RefCell<Node>>`, `crates/veyra-dom/src/node.rs:15`),
with no unsafe escape hatches.

## 6. Design strengths (genuinely good)

1. **Real modularity.** 15 crates, a DAG with no normal-dep
   cycles, feature flags (`skia`/`network`/`js`/`resources`)
   that let the engine build reduced (stub JS, no network,
   no raster). Leaves (`veyra-dom`, `veyra-css`) have zero
   veyra dependencies. The CLI is the only crate that sees
   everything — and it is a binary, not a library.
2. **Honest errors instead of fake success.** Unimplemented
   Web APIs are absent (`ReferenceError`), unsupported CDP
   commands return `-32601`, unknown contexts `-32602`;
   `createIsolatedWorld` returning the main context id is a
   *documented* deviation, not a silent lie. This is the
   project's most consistent design virtue.
3. **The `EngineActor` pattern.** One engine thread (64 MiB
   stack, `crates/veyra-devtools/src/actor.rs:535-537`),
   `std::sync::mpsc` commands + `tokio::sync::oneshot`
   replies + a broadcast channel for events; **42**
   `EngineCommand` variants (`actor.rs:149`) form the whole
   protocol-agnostic surface, shared by CDP and BiDi.
   `recv_timeout` ticking (M32) keeps JS timers alive
   without a second thread. It is the reason a `!Send`
   engine can serve two async protocol servers.
4. **Trait seams where they matter.** `HttpClient`,
   `TextMeasurer`, `JsRuntime`/`JsValue` are clean; the
   resource loader enforces caps per document; the HTTP
   cache has tested FIFO eviction.
5. **Measurement discipline as design.** M11 equivalence
   hashes guard every optimization; per-phase timers and
   probe counters instead of guesses; `ENGINE_DECISIONS.md`
   (§§1–52) records each decision with its rejected
   alternatives. The docs are part of the architecture, not
   an afterthought.
6. **Per-context isolation done at the right layer.**
   (M42) The context registry is engine-owned, a single
   source of truth for CDP + BiDi; jars/caches are
   partitioned by `(context, url)`, not by the servers.

## 7. Design debts (ranked, with evidence and cost)

1. **`!Send` DOM blocks all parallelism.** `Rc<RefCell<Node>>`
   (`dom/node.rs:15`) + Boa single-threaded + synchronous
   engine. Cost: the structural ceiling on performance —
   parallel style (Stylo-style), parallel layout, and
   parallel decode-on-DOM are all impossible without an
   `Arc<RwLock>` refactor across all 15 crates. The M44
   Phase A data says the next wins are *inside* the
   single-threaded phases, so this is not urgent — but it
   is the wall every future optimization eventually hits.
2. **Full style recompute per navigate.** `compute_map`
   walks **all** descendants on every style pass
   (`computed.rs:440`); a grep for `incremental|restyle|
   dirty_element` finds nothing. Cost: 2.62 s release on
   Wikipedia (M44 Phase A); every dynamic DOM mutation
   pays the full-document price. M45 (in progress) attacks
   the constant factor, not this structure.
3. **Four unbounded caches** (§5.1): `ImageCache`,
   `fetched_sheets`, `script_sources`, `CookieJar`. Cost:
   long-lived sessions grow without bound; decoded pixels
   are the heaviest entries. Only `clear_data` / context
   disposal reclaims them, and nothing calls those on a
   schedule.
4. **`Engine` facade drift** (§4): 30 fields, 101 `pub fn`,
   3,170-line `lib.rs`. Cost: every new capability lands
   in the same file; review burden and merge conflicts
   concentrate there; the "facade" is becoming the engine.
5. **`JsRuntime` trait not used at composition**
   (§3): `TabJs.runtime: Option<BoaRuntime>` concrete.
   Cost: the "replaceable JS runtime" claim is half-true;
   a runtime swap is an engine-api rewrite, and the trait
   currently serves tests/stubs more than composition.
6. **Init scripts are per-engine, not per-target**
   (`lib.rs:342`, pushed :1438, read :1223). Cost:
   `Page.addScriptToEvaluateOnNewDocument` cannot be
   scoped or removed per target; a target created later
   inherits scripts it never asked for. Documented M21
   deviation, still open.
7. **Style-snapshot coupling.** `getComputedStyle` /
   `checkVisibility` read a snapshot `HashMap` rebuilt on
   every `computed_styles()` call (`lib.rs:1998`,
   `TabJs.style_snapshot`). Cost: a second full copy of the
   style map's keys per pass, and a stale-read hazard if
   any path reads styles without refreshing first
   (currently safe because `layout()` refreshes, but the
   invariant is implicit, not enforced).
8. **Server-on-server dependency.** `veyra-bidi →
   veyra-devtools` (§1). Cost: BiDi cannot build or be
   reasoned about without the CDP crate; moving the actor
   to its own crate (or into engine-api) would end it.
   Low cost today, real if the servers ever diverge.
9. **Synchronous engine boundary.** Every navigate blocks
   the actor; the CDP server needed live-event forwarding
   (M44, `await_with_live_events`) to work around it, and
   the reply-at-DCL follow-up is still open. Cost: every
   long load is a head-of-line block for all other commands
   on that connection.
10. **Test-only regular dependencies + stale diagram**
    (§1–2). Cost: small (build-graph noise) and
    documentation drift (the §2 diagram misleads new
    readers about M3–M22). Cheapest debts on this list.
11. **`entries()` whole-map clones per navigation**
    (§5.1). Cost: O(cached images) memcpy per load; grows
    with the unbounded image cache (debt #3). Fix is
    trivial once a budget exists (pass a view, not a copy).

## 8. Recommendations (ordered by value / risk)

1. **Cap + evict the unbounded caches** (debt #3, #11).
   What: byte budget + FIFO eviction for `ImageCache`
   (mirror `MemoryCache`'s tested pattern), a per-context
   entry cap for `fetched_sheets`/`script_sources`, a count
   cap for `CookieJar`; pass a borrowed view instead of
   `entries()` clones. Unblocks: long sessions, the
   "embeddable engine" story (an embedder cannot accept
   unbounded growth). Risk: **low** — local, tested
   pattern already exists in-tree.
2. **Incremental style (dirty-subtree restyle)** (debt #2).
   What: track dirtied subtrees from DOM mutations and
   restyle only them; keep the full pass as the fallback
   (guarded by the M11 hashes). Unblocks: the biggest
   remaining single-threaded win after M45, and dynamic
   pages generally. Risk: **high** — invalidation
   correctness is the hard part; do it after M45 lands,
   as its own milestone with a hash-guarded gate.
3. **Extract navigation + input + contexts out of `Engine`**
   (debt #4). What: `Navigator`, `InputDispatcher`,
   `ContextRegistry` modules; `Engine` keeps orchestration
   + the public facade. Unblocks: reviewability, parallel
   work on the facade, and the embeddable-API story.
   Risk: **low–medium** — mechanical moves, but the
   facade's method surface is also its public API, so
   keep signatures stable.
4. **Make `JsRuntime` a real composition seam — or retire
   the claim** (debt #5). What: either `TabJs.runtime:
   Box<dyn JsRuntime>` (plus a construction seam) or a
   one-line doc decision that Boa *is* the runtime and the
   trait exists for testing. Unblocks: an honest answer to
   "can I embed Veyra with another JS engine". Risk:
   **low** for the doc decision, **medium** for the
   `Box<dyn>` refactor (every `BoaRuntime::` call site in
   engine-api moves behind the trait).
5. **Per-target init scripts** (debt #6). What: store init
   scripts in `TabJs` (or a per-target map), not on the
   engine. Unblocks: correct CDP semantics for
   `addScriptToEvaluateOnNewDocument` /
   `removeScriptToEvaluateOnNewDocument`. Risk: **low**.
6. **Fix the cheap debts** (#10, and #8 if the actor moves):
   move `layout`/`style` html deps to `[dev-dependencies]`,
   redraw the §2 diagram, move `EngineActor` to its own
   crate or into engine-api. Risk: **trivial–low**.
7. **Thread-safe DOM refactor** (debt #1). What:
   `Rc<RefCell<Node>>` → `Arc<RwLock<Node>>` across all
   crates, plus a sendable JS story. Unblocks: parallel
   style/layout/decode and multi-core use. Risk: **the
   highest on this list** — touches every crate and every
   invariant the test suite guards. Do it only when
   measurement proves single-threaded work is exhausted
   (M44 Phase A says it is not, yet).

## 9. Claims checked and found accurate

- "No dependency cycles" — TRUE (normal deps; one
  test-only dev-dep cycle, §1).
- "Engine is `!Send`" — TRUE by construction, no unsafe
  escape hatches (grep: zero `unsafe impl Send/Sync`).
- "HTTP cache evicts" — TRUE (FIFO, tested).
- "Box::leak is bounded and accounted" — TRUE
  (`leaked_font_bytes()`, documented caveat).
- "CDP + BiDi share one engine thread" — TRUE
  (`EngineActor`, 42 commands, one `mpsc` channel).
- "Boa behind a trait" — **HALF-TRUE** (§3, debt #5).
- "Strict bottom-up layering" (§2 diagram) — **rules TRUE,
  diagram STALE**.
- "Init scripts per-engine" — TRUE, documented deviation.
- "Full style recompute" — TRUE, no incremental path.
