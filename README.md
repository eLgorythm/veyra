# Veyra

**Veyra by 0xFND Labs — _A lighter way to explore the web._**

![Status](https://img.shields.io/badge/status-work%20in%20progress-orange)
![Rust](https://img.shields.io/badge/Rust-2021%20edition-dea584)
![License](https://img.shields.io/badge/license-AGPL--3.0--only-blue)

Veyra is an experimental, independent browser engine written in Rust. It is
not a Chromium wrapper and does not embed Blink, WebKit, Gecko, Servo, CEF,
Electron, QtWebEngine, or Android WebView. The HTML parser, DOM, CSS engine,
style system, layout engine, paint pipeline, networking policy, and Web API
bindings are implemented in this repository. JavaScript execution is provided
by the embedded [Boa](https://boajs.dev/) engine; everything above the
language runtime — the browser environment — is Veyra's own code.

> **Development status: work in progress, milestone M274 (2027-01-02, parent verification pending).**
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

- Capability matrix: **147 milestones verified** (M273; M274 built, parent verification pending).
- JS compatibility suite: **149 + 149 + 6** checks green on CDP and BiDi
  paths (M274).
- Regression suite: **489/491** scripts (M274, non-external effective; 489/494 with external timeouts).
- WPT html5lib tree-construction: **1344/1692 (79.4%)** at last measurement.
- Unit/integration battery: **2203 / 2225 / 2203** (default / real-text /
  no-default-features configurations, M274).

Known major gaps: WebGL, WebAssembly, `document.write`,
GPU rendering, disk persistence, HTTP/3, brotli. See
[`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) for the full matrix.


## JIT (in progress, branch `veyra-jit`)

A Cranelift-based JIT for the Boa JavaScript engine is under
active development on the `veyra-jit` branch (crate `veyra-jit`,
Boa fork `eLgorythm/boa` branch `veyra-boa`, feature-gated off by
default). Phase 1 (arithmetic tier-up, guard/deopt, GC safepoints)
and Phase 2 (runtime helpers) are committed there; Phase 3 (GC integration + full deopt), module-split
refactor and security patches are committed there. `main` still runs the interpreter only — no JIT
claim is made for release builds yet.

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
| M270 | 2026-12-31 | Service worker disk tier 1: register/lifecycle/fetch/message, caches on disk, documents always revalidate |
| M271 | 2027-01-01 | Automation: SW subresource interception (img/script/link), BiDi print (PDF) + setBypassCSP (64/69) |
| M272 | 2027-01-01 | Paint damage tier 1: chunk-diff damage rects, per-rect patch raster, occlusion skip |
| M273 | 2027-01-02 | Headless rendering optimization: per-context headless-lite, deferred layout, paint/composite elimination, metrics |
| M274 | 2027-01-02 | Embed facade tier 1: 39-method opaque-handle sync API, external embedder example, isolation oracle |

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
Cargo.toml       Workspace manifest (edition 2021, AGPL-3.0-only)
LICENSE          AGPL-3.0-only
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

**GNU Affero General Public License, version 3 only (AGPL-3.0-only)** —
see [`LICENSE`](LICENSE). Copyright (C) 2026–2027 Elfan Dwi Saputra
(0xFND Labs).
