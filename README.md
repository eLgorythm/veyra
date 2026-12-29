# Veyra

**Veyra by 0xFND Labs — _A lighter way to explore the web._**

![Status](https://img.shields.io/badge/status-work%20in%20progress-orange)
![Rust](https://img.shields.io/badge/Rust-2021%20edition-dea584)
![License](https://img.shields.io/badge/license-MIT-blue)

Veyra is an experimental, independent browser engine written in Rust. It is
not a Chromium wrapper and does not embed Blink, WebKit, Gecko, Servo, CEF,
Electron, QtWebEngine, or Android WebView. The HTML parser, DOM, CSS engine,
style system, layout engine, paint pipeline, networking policy, and Web API
bindings are implemented in this repository. JavaScript execution is provided
by the embedded [Boa](https://boajs.dev/) engine; everything above the
language runtime — the browser environment — is Veyra's own code.

> **Development status: work in progress, milestone M265 (2026-12-28).**
> Veyra is not production-ready and does not claim full compatibility with
> any browser or automation framework. Known gaps are tracked honestly in
> [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md).

## Overview

Most "custom browsers" are a shell around an existing engine. Veyra takes the
opposite approach: a small, hand-written engine core that can be read,
measured, and reasoned about end to end. The long-term objectives are:

- a lightweight, cross-platform engine with a Rust-first implementation;
- browser automation as a first-class surface, through the Chrome DevTools
  Protocol (CDP) and WebDriver BiDi servers built into the engine;
- session/context isolation for automation, where each browsing context
  carries its own state inside one process;
- compatibility measured by tests, not asserted by API presence.

## Current Status

| Component | Status | Notes |
|---|---|---|
| Core engine | Partially Implemented | Tabs, navigation, history, contexts; no disk persistence |
| HTML parser | Partially Implemented | Hand-written tokenizer + tree builder; WPT tree-construction 1344/1692 (79.4%) at last measurement |
| DOM | Partially Implemented | Traversal, mutation, events, shadow DOM (partial), live collections |
| CSS parser | Partially Implemented | Hand-written tokenizer/parser/CSSOM; `@import` supports/layer, `@layer` cascade |
| CSS styling | Partially Implemented | Selector matching, cascade, inheritance, computed styles |
| JavaScript runtime | Implemented | Boa 0.22.0 embedded; ES modules, workers (partial) |
| Web APIs | Partially Implemented | Fetch/XHR, IndexedDB, structured clone, observers, blob URLs; no WebGL/WASM/service workers |
| Networking | Partially Implemented | hyper + rustls, HTTP/1.1 + HTTP/2, cookies, cache (Vary/Authorization aware), CORS, gzip/deflate; no HTTP/3, no brotli, no proxy |
| Layout | Partially Implemented | Block/inline/flex/grid/table, positioning, overflow; no GPU backend |
| Rendering | Partially Implemented | Display lists + CPU rasterization (tiny-skia); optional real text shaping |
| Browser automation | Partially Implemented | CDP + WebDriver BiDi, loopback-only, opt-in |
| DevTools | Experimental | Protocol servers for automation clients; no graphical DevTools UI |

## Architecture

Veyra is a Cargo workspace of 15 crates. The pipeline is conventional —
parse, style, layout, paint, composite — with each stage in its own crate
and the public facade (`veyra-engine-api`) as the only API embedders program
against.

![Veyra architecture](docs/assets/veyra-architecture.svg)

```mermaid
flowchart LR
    A[Parse<br/>HTML tokenizer + tree builder] --> B[Style<br/>CSS cascade + computed style]
    B --> C[Layout<br/>block / inline / flex / grid]
    C --> D[Paint<br/>display list + CPU raster]
    D --> E[Composite<br/>layers + screenshot]
    F[Boa JS] --> B
    G[CDP / WebDriver BiDi] --> F
```


| Crate | Responsibility |
|---|---|
| `veyra-dom` | DOM: Document, Node, Element, traversal, events, serialization |
| `veyra-html` | HTML parser: hand-written tokenizer + tree builder |
| `veyra-css` | CSS: hand-written tokenizer, parser, CSSOM, values, selectors |
| `veyra-style` | Selector matching, cascade, inheritance, computed styles |
| `veyra-layout` | Box model, block/inline/flex/grid/table, positioning, overflow |
| `veyra-paint` | Display lists + software rasterization (tiny-skia) |
| `veyra-compositor` | Layers, damage tracking, scheduler, software backend |
| `veyra-net` | HTTP(S) client (hyper + rustls), redirect/cookie/cache policy, WebSocket |
| `veyra-resource` | Resource loading pipeline, cache, CORS |
| `veyra-js` | Boa runtime integration + hand-written DOM/Web API bindings |
| `veyra-core` | Browser core: tabs, navigation, history, bookmarks, config |
| `veyra-engine-api` | Public facade for embedders |
| `veyra-cli` | Developer CLI: parse/style/layout/paint/fetch/navigate/js tools |
| `veyra-devtools` | CDP server (`127.0.0.1:9222`, loopback-only, opt-in) |
| `veyra-bidi` | WebDriver BiDi server (`127.0.0.1:9223`, loopback-only, opt-in) |

Custom implementations: HTML/CSS parsers, DOM, style, layout, paint,
compositor, networking policy, resource loading, Web API bindings, and both
automation protocol servers. Third-party dependencies are deliberately few
and recorded with reasons in
[`docs/ENGINE_DECISIONS.md`](docs/ENGINE_DECISIONS.md): Boa (JavaScript),
hyper/hyper-rustls/rustls/tokio (transport), tiny-skia/fontdue/png
(rasterization), flate2 (gzip/deflate), and optional fontdb/rustybuzz
(real text shaping behind the `real-text` feature).

## JavaScript Engine

JavaScript execution is provided by **Boa 0.22.0**, an embeddable JavaScript
engine written in Rust. Boa handles ECMAScript parsing and execution; Veyra
implements the browser environment around it — DOM bindings, Web APIs,
event loop integration, workers, and module loading. Veyra does not use V8,
SpiderMonkey, or JavaScriptCore, and Boa's limitations are Veyra's
limitations (notably: no WebAssembly execution).

Verified Web API surface includes, among others: DOM manipulation and
events, `fetch` and `XMLHttpRequest` (async, CORS), ES modules, Web Workers
(partial), IndexedDB, structured clone, blob URLs, `MutationObserver`,
`ResizeObserver`, `IntersectionObserver`, `postMessage` across tabs,
`window.open` with a cross-tab `WindowProxy` whitelist, offline emulation
state (`navigator.onLine`), BroadcastChannel, and `dialog.showModal()`. Absent capability
stays absent or throws honestly; APIs are never faked to pass a probe.

## Browser Automation

Veyra ships two automation protocol servers, both loopback-only and opt-in
(no daemon, no auto-start):

- **CDP** on `127.0.0.1:9222` — driven in tests by Playwright-core 1.66.1
  (`connectOverCDP`) and Puppeteer-core 26.3.0.
- **WebDriver BiDi** on `127.0.0.1:9223` — the primary automation path,
  driven by Puppeteer-core over BiDi.

The stated target is full compatibility with standard, common Playwright
scripts. That target is **not yet reached** and is not claimed: Playwright
cannot attach to an arbitrary BiDi endpoint (a recorded gap), and protocol
coverage is partial. What exists is measured by regression gates on both
paths at every milestone (see Progress).

## Compatibility

Compatibility numbers below are test results with provenance, not browser
compatibility percentages. Test coverage, pass rates, spec compliance, and
real-world site compatibility are different measurements.

- Capability matrix: **221 tracked / 136 verified** (M238).
- JS compatibility suite: **149 + 149 + 6** checks green on CDP and BiDi
  paths (M240).
- Regression suite: **432/432** scripts (M240, clean first pass).
- WPT html5lib tree-construction: **1344/1692 (79.4%)** at last measurement.
- Unit/integration battery: **2154 / 2176 / 2154** (default / real-text /
  no-default-features configurations, M240).

Known major gaps: WebGL, WebAssembly, service workers, `document.write`,
GPU rendering, disk persistence, HTTP/3, brotli. See
[`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) for the full matrix.

## Benchmarks

No performance claims are made. Benchmark categories tracked or planned:

1. ECMAScript execution.
2. DOM-heavy workloads.
3. Real-world framework workloads.
4. HTML and CSS compatibility (WPT).
5. Browser automation latency and coverage.
6. Memory and resource consumption.

Existing measurement tooling: `veyra bench` (parser/style/layout/paint
phases) and the per-milestone verification suites. Results are recorded in
milestone evaluations under `docs/`, with methodology, not marketing
numbers.

## Progress

Every milestone is independently verified before it counts as done: fresh
builds, a discriminating gate on both automation paths, a negative control
against the previous milestone's binary, the full test battery, regressions,
raw protocol checks, and the JS compatibility suite.

| Milestone | Date | What landed |
|---|---|---|
| M200 | 2026-12-15 | Full codebase audit (Critical 3 / High 39 / Medium 37), gate FIXING |
| M201–M209 | 2026-12-16/18 | Audit queue ANTRE-1/2/3 closed; gate **READY** at M208 |
| M210 | 2026-12-18 | IntersectionObserver Tier 2 + scroll events |
| M211 | 2026-12-18 | Dynamic loading: img/script/link |
| M212 | 2026-12-19 | Puppeteer-core 26.3.0 bump |
| M213 | 2026-12-19 | Resource resolution: `<base>`, srcset, `@import` |
| M214 | 2026-12-19 | Popup + file chooser (all frames), nested BigInt |
| M215 | 2026-12-19 | `<picture>`/`<source>` selection, real devicePixelRatio |
| M216 | 2026-12-20 | IO root/clipping/`takeRecords()`, `scrollend` |
| M217 | 2026-12-20 | Cross-tab WindowProxy whitelist + `window.opener` |
| M218 | 2026-12-20 | Offline emulation tier 1, Playwright-core 1.66.1 |
| M219 | 2026-12-21 | `@import` supports/layer, `@layer` cascade, dynamic `<style>` |
| M220 | 2026-12-21 | Medium cleanup: cache Vary, caps, WebSocket, gzip, Origin, CDP errorText |
| M221 | 2026-12-21 | BroadcastChannel, worker.onerror, IDBDatabase EventTarget |
| M222 | 2026-12-22 | dialog showModal: top layer, ::backdrop, Esc/cancel |
| M223 | 2026-12-22 | @container size queries + container-type/name |
| M224 | 2026-12-22 | CDP screencast (Page.startScreencast, ack flow) |
| M225 | 2026-12-22 | Low cleanup: CDP param validation, stale docs |
| M226 | 2026-12-22 | showOpenFilePicker + cancel event |
| M227 | 2026-12-22 | dialog completion: :modal, focus trap, inert |
| M228 | 2026-12-22 | container completion: style(), range, cq units |
| M229 | 2026-12-23 | showSaveFilePicker + showDirectoryPicker |
| M230 | 2026-12-23 | dataset/DOMStringMap |
| M231 | 2026-12-23 | IDBDatabase lifecycle events |
| M232 | 2026-12-23 | sync layout flush, matchMedia, IDL batch |
| M233 | 2026-12-23 | Element methods batch, document.cookie |
| M234 | 2026-12-23 | navigator + window globals, console, performance |
| M235 | 2026-12-24 | event constructors, MouseEvent modifiers |
| M236 | 2026-12-24 | Selection/Range Tier 1: live-range tracking |
| M237 | 2026-12-24 | form validation Tier 1 |
| M238 | 2026-12-24 | AbortSignal statics + {signal} option |
| M239 | 2026-12-25 | CSSOM Tier 1: constructable + adoptedStyleSheets + live model |
| M240 | 2026-12-25 | canvas2d core completion |
| M241 | 2026-12-25 | remaining IDL reflection + micro wrong-behavior + scroll flush |
| M242 | 2026-12-25 | interface registry + instanceof chains, live computed style/attributes |
| M243 | 2026-12-25 | DOMParser: inert text/html + honest XML subset, parsererror documents |
| M244 | 2026-12-26 | realm install optimization (known-fast 55→24 ms) |
| M245 | 2026-12-26 | BiDi remaining surface: user prompts, extra headers, data collectors, permissions, downloads, fragment/failed/aborted navigation, script.message (48/69 commands, 24/24 events) |
| M246 | 2026-12-26 | Document/Element batch remainder + XHR responseXML on the XML parser |
| M247 | 2026-12-26 | API gap re-audit vs M246: 893/291/19 of 1,203 checks correct/absent/wrong (74.2%) |
| M248 | 2026-12-26 | audit small-fix batch: select.remove, legacy init* events, relList, UIEvent view, charset/CDATA/PI, caretPositionFromPoint, Storage/TreeWalker ctors, on* remainder, window scroll flush |
| M249 | 2026-12-26 | BiDi emulation 1a: scoped store (global/userContext/context), timezone/locale partial, UA, touch, orientation, screenSettings, 4 explicit unsupported (58/69 commands known: 4 real, 2 partial, 4 unsupported of 10 emulation) |
| M250 | 2026-12-26 | BiDi emulation 1b: geolocation (+ navigator.geolocation API), mediaFeatures partial (2/29), network offline per tab + WebSocket disconnect, scripting per tab (62/69 commands known; emulation 14/14 known: 7 real, 3 partial, 4 unsupported) |
| M251 | 2026-12-27 | customElements autonomous Tier 1: registry define/get/getName/whenDefined/upgrade, lifecycle connected/disconnected/attributeChanged/adopted, parser upgrade, :defined; customized built-ins/form-associated explicit NotSupportedError, ElementInternals absent |
| M252 | 2026-12-27 | :valid/:invalid/:user-valid/:user-invalid + required/optional/read-only/read-write/placeholder-shown/default/indeterminate in selector matching and computed style (form/fieldset aggregation); getComputedStyle completed to all 72 modeled properties + derived border widths + margin/padding shorthand + custom properties in length/item/cssText, pseudo-element argument validated |
| M253 | 2026-12-27 | Streams Tier 1: Readable/Writable/TransformStream, Blob.stream, Response/Request body streams over buffered bytes, TextEncoder/DecoderStream; BYOB/CompressionStream honest absent |
| M254 | 2026-12-27 | EventSource Tier 1: streaming SSE client, reconnect with Last-Event-ID proven on idle page, permanent vs transient error split |
| M255 | 2026-12-28 | Intl all locales via Boa `intl_bundled` (7 constructors; currency throws, percent wrong, RelativeTimeFormat absent — Boa partials labelled) |
| M256 | 2026-12-28 | Canvas tier 2: shadow/filter applied in paint, createConicGradient, Path2D, TextMetrics, createImageBitmap, OffscreenCanvas; WebGL null honest |
| M257 | 2026-12-28 | Media batch: TimeRanges buffered/seekable/played, track lists + addTextTrack/VTTCue, reflection fixes; no decoder, play() rejects honest |
| M258 | 2026-12-28 | Web Animations API Tier 1: element.animate, KeyframeEffect timing/easing, getAnimations, animated values in computed style/layout/paint |
| M259 | 2026-12-28 | PerformanceObserver Tier 1: observe/disconnect/takeRecords, supportedEntryTypes mark/measure/navigation honest, buffered delivery, PerformanceEntry interface chain |
| M260 | 2026-12-28 | Flush hemat: split style/layout generations, same-value setAttribute no-op, layout flush reuses style cache, cache-before-fingerprint; thrash same-value 5420->25ms |
| M261 | 2026-12-28 | Cache Storage Tier 1: window in-memory per context+origin, atomic addAll, Vary, quota; no SW/disk, not PWA |
| M265 | 2026-12-28 | Popover complete: UA display-none closed, :popover-open, top layer, popovertarget, auto/light-dismiss |

## Project Structure

```text
crates/          15 workspace crates (see Architecture)
docs/            Architecture, roadmap, compatibility, security,
                 engine decisions, per-milestone evaluations
tests/
  fixtures/      HTML inputs for integration tests
  jscompat-fixtures/
  smoke/
  test262/
  wpt/           WPT html5lib-tests (git submodule)
Cargo.toml       Workspace manifest (edition 2021, MIT)
LICENSE          MIT
```

## Installation and Development

Prerequisites: a stable Rust toolchain. No system dependencies are needed
for the default build; external crates are pure Rust. The `real-text`
feature fetches fontdb/rustybuzz once from crates.io.

```sh
git clone https://github.com/eLgorythm/veyra.git
cd veyra
cargo build                    # debug build (use --release for release; --offline works with a warm cargo cache)
cargo test                     # unit + integration tests
```

Verified CLI commands (developer tools, not a browser shell):

```sh
cargo run -p veyra-cli -- --version
cargo run -p veyra-cli -- parse tests/fixtures/basic.html
cargo run -p veyra-cli -- style tests/fixtures/basic.html
cargo run -p veyra-cli -- layout tests/fixtures/basic.html
cargo run -p veyra-cli -- paint tests/fixtures/basic.html --output /tmp/out.png
cargo run -p veyra-cli -- fetch https://example.com
cargo run -p veyra-cli -- navigate https://example.com
cargo run -p veyra-cli -- js-eval "1+2"
```

Automation servers are opt-in and loopback-only; see
[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for invocation details.

## Roadmap

Completed: engine foundation (M1–M11), CDP server (M21), WebDriver BiDi
server (M22), the M200 audit and its ANTRE-1/2/3 closure (gate READY since
M208), and feature milestones M210–M220 above.

Ongoing / next: remaining audit follow-ups (feature queue and Low bundle),
parked work with recorded reasons (fault isolation per tab/process, DNS
privacy, parser spec audit, thesis measurements), and the standing target
of full compatibility with standard, common Playwright scripts. See
[`docs/ROADMAP.md`](docs/ROADMAP.md).

## Contributing

Issues and discussion are welcome. There is no formal contribution workflow
yet; changes are expected to come with tests and honest status reporting —
a feature is done when a test proves it, not when an API exists. Please
read [`docs/SECURITY.md`](docs/SECURITY.md) before reporting security
issues; automation servers are loopback-only by design and must stay that
way.

## Support

If Veyra is useful to you, you can support its development:

- [Saweria — 0xFND Labs](https://saweria.co/0xfndlabs)

## License

MIT — see [`LICENSE`](LICENSE). Copyright (c) 2026 0xFND Labs.
