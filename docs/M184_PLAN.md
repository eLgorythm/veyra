# M184 Plan — frameLocator / frame input (T-01)

El pick 2026-12-10 11:43 WIB. Finding (re-run 7 T-01): Playwright
frameLocator does not resolve into child frame (isVisible/click/fill/
textContent fail); Puppeteer frame.click/type do not land; frame.evaluate
works. Pins: playwright-framelocator.mjs / puppeteer-framelocator-bidi.mjs.

Goal: frameLocator locator resolution + click/fill land in child frame
(CDP), Puppeteer frame click/type land (BiDi). Flip pins to spec
expectations in twin gates; keep deviation pins only for what remains.
Audit first: how Playwright maps frameLocator (frame tree, execution
contexts, DOM node -> frame), where resolution breaks; BiDi input
targeting child context. No fake APIs. Standard 11-phase verification,
negctl vs M183 binary (3ed5c5d). Builder never commits.
