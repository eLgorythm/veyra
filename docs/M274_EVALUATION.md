# M274 Evaluation — Embed facade tier 1

## 1. Scope
Facade 30-50 methods, opaque handles, sync thread-affine,
external embedder example, two-context isolation oracle.
No internal leakage in facade signatures.

## 2. Delivered
- `crates/veyra-engine-api/src/embed.rs`: `Embed` with 39
  methods (`EMBED_METHODS`), `ContextHandle`/`PageHandle`
  opaque (private fields), `PhantomData<*mut ()>` thread-affine
  (!Send/!Sync), primitive/String/Vec types only.
  Contexts (create/dispose/list/rendering mode), pages
  (create/close/activate), navigate/load_html/reload,
  title/url/text/html, evaluate (EmbedValue), query_text,
  click, viewport, screenshot_png, print_pdf, cookies,
  console/script errors, tick, scripts toggle, last_status.
- Example `examples/embedder.rs`: external embedder using
  only the facade; two contexts, localStorage isolation,
  screenshot PNG. Output: `embedder ok: 39 methods`.
- CDP `Veyra.getEmbedFacade` + BiDi `veyra.getEmbedFacade`
  extension surface (version + method list).
- Tests `tests/embed_m274.rs` (cfg js+skia): surface
  30-50 + no internal names in pub fn signatures;
  two-context isolation (localStorage, cookies, title,
  click, screenshot, print, dispose invalidates handle).

## 3. Gate
CDP `playwright-m274-embed.mjs` 9/9, BiDi
`puppeteer-m274-embed-bidi.mjs` 9/9. Negctl M273
(fb734816): CDP 5/9, BiDi 5/9 (extension absent).
Embedder example exit 0.

## 4. Chain (~/workspace/m274-logs/)
Battery default 2203/0, realtext 2224/1 (microbench
timing flake, single rerun pass), nodefault 2203/0,
stub 91/0, TND 107/47 exit 101 expected, fuzz/M11
exit 0, shas stable debug 6b6e879f release ac5c0605.
Gates M242-M274 exit 0, negctls exit 1, react-bench 0.
Regressions 489/494 (external modern-probe x2 +
wikipedia timeouts, antre3a font + first-use timing
flakes; first-use standalone pass). Raw 17/17,
Gate3 23/23, jscompat 149+149+6, first-use median
32.7ms. Chain died repeatedly on disk-quota linker
bus errors (target/debug/deps 78GB); resumed
per-package jobs=1 with test-binary cleanup between
packages, phases rerun in full.

## 5. Honest remainders
Legacy wide surface (198 pub fn + pub use internals)
still exists for DevTools/BiDi/CLI — facade is the
clean door, not yet the only door. No async API,
no event callbacks, evaluate returns primitives only
(objects -> Null), viewport is engine-global not
per-page, click/query via JS selector only.

## 6. Status
Built, full chain run. Not claiming DONE — §7 parent
verdict pending.

## 7. Parent verdict
Parent rerun CDP gate 9/9, sha 6b6e879f matches builder. DONE.
