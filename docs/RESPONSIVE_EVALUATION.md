# Veyra Milestone 12 Fase B — Responsive Evaluation

Media query evaluation + the resize path. Fase A (per-phase
sensors) is documented in `PERFORMANCE_EVALUATION.md` §7;
Fase C (reflow bench) in §8.

## §1. What was built

### B1. Media condition evaluation

The CSS parser already produced `CssRule::Media { condition,
rules }` (M2) — Fase B did NOT re-implement the parser. New
code evaluates the condition string against a viewport:

- **`veyra-css/src/media.rs`** (new): `Viewport { width, height
  }` (CSS px; default 800×600, the engine default) and
  `media_query_applies(condition, viewport) -> bool` — a small
  hand-rolled cursor parser over the lowercased condition
  (media keywords are ASCII case-insensitive).
- **`veyra-style/src/cascade.rs`**: `media_applies` now takes
  a `&Viewport` and delegates to the evaluator (the M2 subset —
  empty / `all` / `screen` — is a special case of it).
- **`veyra-style/src/compiled.rs`**: `compile_sheets` /
  `compile_rules` take the viewport; `@media` rules compile
  only when their condition applies at that viewport. Nested
  `@media` requires the outer condition to apply too (the
  recursion only visits inner rules when the outer condition
  holds) — so both must hold. `@supports` is still treated as
  applying (M2 behaviour); media rules inside `@supports` are
  evaluated like anywhere else.
- **Design choice (recorded, per the plan): media evaluation
  happens at COMPILE time, per viewport.** The compiled rules
  + rule index from M11 keep working unchanged; a viewport
  change recompiles only when the sheets are media-dependent
  (see §3). Cost: a recompile per resize on media pages
  (measured in the Fase C reflow bench); the alternative
  (match-time evaluation) would have touched the hot
  per-element path on every page, media or not — rejected.

### B2. Resize path

- **`Engine::resize(w, h)`** (new public API, `veyra-engine-api`):
  no-op when the viewport is unchanged (no dirty flag, no
  recompute, no JS update); otherwise layout is always
  dirtied, and styles are dirtied ONLY when the document has
  media-dependent rules. Paint/compositor follow the existing
  dirty chain — no new invalidation system.
- **`Engine::layout(w, h)` / `layout_with_measurer`** route
  through the same viewport-setting (`apply_viewport`, private)
  BEFORE `computed_styles()`, so a direct `layout()` call with
  a new size behaves identically to `resize()` + `layout()`.
  `paint()` / `composite()` pick up the new layout with no
  extra work from the caller.
- **`StyleEngine`** (`veyra-style/src/computed.rs`): holds the
  viewport + a `has_media_dependent_rules` flag;
  `set_viewport(vp) -> bool` (true iff the viewport changed AND
  the sheets are media-dependent — only then does it dirty);
  `set_stylesheets()` replaces the sheet set and refreshes the
  flag. `Engine::computed_styles` now uses `set_stylesheets`
  (instead of assigning the field directly) and passes the
  engine viewport to `media_applies` for external `<link
  media="…">` sheets.
- **`Engine::style_version()`** (new public API): the
  `StyleEngine` version counter, so tests (and shells) can
  prove a media-free resize does not recompute styles.
- **JS:** `window.innerWidth` / `window.innerHeight` did NOT
  exist — exposing them is part of B2 (recorded). They are
  getters on the global object (`veyra-js/src/bindings.rs`)
  reading `HostState::viewport`, a `Cell<(f32, f32)>` set by
  `BoaRuntime::set_viewport` (called by `Engine` on resize and
  when a fresh runtime is created, so the first script already
  sees the current viewport). Getter only: assigning them is
  ignored in sloppy mode / throws in strict mode, like
  `location.href`. No runtime rebuild on resize.

## §2. Media condition coverage

| Feature | Supported | Notes |
|---|---|---|
| `all`, `screen` (media types) | ✅ | Case-insensitive; `only screen` = `screen`. |
| `print`, unknown types | ❌ (never applies) | This engine has no print output. `not print` applies. |
| `(max-width: Npx)` | ✅ | Inclusive (`<=`); decimals allowed (`600.5px`). |
| `(min-width: Npx)` | ✅ | Inclusive (`>=`). |
| `(max-height: Npx)` | ✅ | |
| `(min-height: Npx)` | ✅ | |
| `(orientation: portrait)` | ✅ | Portrait iff `height >= width` (per spec). |
| `(orientation: landscape)` | ✅ | Landscape iff `width > height`. |
| `and` | ✅ | All features must hold. |
| `,` (or) | ✅ | Any query in the list may hold. |
| `not` | ✅ | Negates a well-formed query. |
| `only` | ✅ | No-op (legacy compat). |
| Nested `@media` | ✅ | Both conditions must hold. |
| Empty condition | ✅ (applies) | M2 behaviour, kept. |
| `(width: Npx)` / `(height: Npx)` (exact) | ❌ (false) | Documented gap. |
| Range syntax `(width > 600px)` | ❌ (false) | Malformed for this parser; documented gap. |
| `em` / `rem` / `%` in conditions | ❌ (false) | Unit is not `px` → feature false. Documented gap. |
| `resolution`, `hover`, `pointer` | ❌ (false) | Unknown features → false. |
| `prefers-*` (`prefers-color-scheme`, `prefers-reduced-motion`, …) | ❌ (false) | Unknown features → false. |
| `aspect-ratio` | ❌ (false) | Unknown feature → false. |
| `or` keyword | ❌ (false) | Only `,` is the or-combinator; `or` is malformed. |

**Fail-closed rules.** A malformed condition (unbalanced
parens, missing colon/value, garbage tokens, negative length,
unitless non-zero length) makes the whole query false — it is
never negated into true by `not`. An unsupported feature
(unknown name, non-px unit, exact width/height) evaluates the
feature to false; `not` then negates the query result normally
(spec-consistent for unknown features). Nothing in the
evaluator can panic or crash on hostile input (no indexing
into the string, no unwraps on parse results).

## §3. Dirty-flag rules (resize)

| Situation | Styles | Layout | Paint | Compositor |
|---|---|---|---|---|
| `resize` to the same viewport | untouched | untouched | untouched | untouched |
| `resize` to a new viewport, no media-dependent rules | untouched (cached `StyleMap` reused; `style_version` unchanged) | dirty | dirty (via chain) | dirty (via chain) |
| `resize` to a new viewport, media-dependent rules | dirty (recompile + recompute; `style_version` +1) | dirty | dirty (via chain) | dirty (via chain) |
| `layout(w, h)` with a new size (no `resize` call) | same as the resize rows above (shared `apply_viewport` path) | dirty iff viewport changed | via chain | via chain |

**How media-dependence is detected.** `StyleEngine` probes
each `@media` condition in the current sheets at four extreme
viewports — (1,1), (100000,1), (1,100000), (100000,100000) —
and flags the sheets dependent when any condition evaluates
differently across them. The extremes separate every
supported feature: width features differ between the 1px and
100000px widths, height features between the heights,
`orientation` between (100000,1) landscape and (1,100000)
portrait. Static conditions (`screen`, `all`, `print`,
malformed, `prefers-*`, …) agree at all four probes, so a
page with only those never pays for a style recompute on
resize. The probe runs only when sheets are added/replaced
(not per resize, not per element).

## §4. Tests (Fase B)

- **veyra-css** (`media.rs`, 5 tests): M2 subset still applies
  (`""`/`all`/`screen`/`only screen`, `print` never, `not
  print` applies); width/height features incl. inclusive
  bounds and decimals; combinators (`and` chains, `,` lists,
  `not`, `not print and …`); orientation incl. the square
  case (600×600 is portrait); 17 malformed/unsupported
  conditions that must fail closed (empty value, unitless,
  `em`/`rem`, negative, missing colon, unbalanced parens,
  `screen and` with nothing after it, bare `not`, exact
  width/height, range syntax, `resolution`,
  `prefers-color-scheme`, `aspect-ratio`).
- **veyra-style** (`computed.rs`, 6 tests): `max-width`
  applies at 500px and not at 700px (and at exactly 600px);
  `min-width` the inverse; `orientation` flips with the
  viewport; `and` requires both; `,` requires either; `not`
  inverts; nested media needs both conditions; malformed
  conditions never apply; `set_viewport` dirties only when
  media-dependent (version counter proof, incl. the
  static-`@media screen` case staying clean and the same-
  viewport no-op).
- **veyra-engine-api** (`tests/media.rs`, 7 tests):
  2-column flex row at 800px → 1-column at 400px with
  hand-computed geometry at both widths (a at (0,0,200,50);
  b at (200,0,200,50) → (0,50,200,50)) and back to row at
  800px, with a `style_version` bump on the media resize;
  a direct `layout(400, 600)` (no `resize` call) gives the
  column geometry; resize without media rules leaves
  `style_version` unchanged while `layout_count` advances
  exactly once; resize to the same viewport is a no-op
  (`style_version` and `layout_count` unchanged, and a
  following `layout()` reuses the cached tree);
  `composite_now` pixels after resize (blue b at (250,25)
  at 800px → canvas white at (250,25) and blue at (25,75)
  at 400px); `window.innerWidth`/`innerHeight` read
  `800x600` then `400x300` after `resize` + reload (scripts
  run once per load, so the probe script re-runs on reload).
- **No M1–M11 test was weakened.** The M11 style/geometry
  hash tests stay green and byte-identical (their fixtures
  have no media rules — the `@media screen` rules in the
  style-hash fixtures still apply at the default 800×600
  viewport, so their hashes are unchanged).

## §5. Known gaps (not implemented, by design)

- No `resize` / `orientationchange` events (no `load` /
  `DOMContentLoaded` event system exists yet).
- No `resolution` / `hover` / `pointer` / `prefers-*` /
  `aspect-ratio` / exact `width`/`height` / range syntax /
  `em`/`rem` in media conditions (see §2).
- No `@import` fetch (pre-existing M8 gap — external sheets
  still come only from `<link>`).
- Loading is still synchronous/blocking (M6 design); a resize
  during a load is not a defined operation.
- `window.innerWidth` / `innerHeight` are getters only
  (assigning them does nothing, like `location.href`).
- The resize bench (per-resize cost + per-phase table) is
  Fase C — see `PERFORMANCE_EVALUATION.md` §8.

## §6. Deviations from the plan

1. **Media-dependence probe, not a syntactic flag.** The plan
   suggested tracking "does any stylesheet contain a
   width/height/orientation condition" — implemented as a
   semantic probe (evaluate each condition at four extreme
   viewports) instead of a name check. It is strictly more
   accurate: a condition like `(max-width: 200px)` is
   width-dependent even though it never applies at any
   realistic size, and a malformed/unknown condition is
   correctly static. Same public behaviour, better precision.
2. **`window.innerWidth` / `innerHeight` did not exist.**
   The plan allowed for them existing already; they did not
   (verified by grep in `bindings.rs`), so exposing them is
   part of B2, as the plan anticipated. Implemented as
   getters over a shared `Cell` (no runtime rebuild).
3. **`@media` inside `@supports` is evaluated.** The plan
   lists it as out of scope "beyond what already parses" —
   parsing already handled the nesting, and the compiler
   already recursed into `@supports`; evaluating the inner
   media condition consistently (rather than ignoring it)
   follows from the existing recursion, not from new parsing.
   The media-dependence probe walks it the same way.
4. **No new dependencies.** No bench fixture was changed. No
   test expectation was changed.
