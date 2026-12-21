# M180 Plan — Shadow DOM Tier 1 (chain item 23b)

Picked by El 2026-12-09 15:54 WIB ("Nanti lanjut 23b ya"),
launched after M179 DONE. document.write Tier 2 stays parked.

## §1 Audit (parent, 2026-12-09, repo @ 3ec8ca2)

- No `attachShadow` anywhere; `Element.shadowRoot` always `null`
  (M54 stub, `veyra-js/src/bindings.rs:5631`) so driver shadow
  collection reads an honest null.
- No `composedPath`, no `slot` handling, no `ShadowRoot` type in
  `veyra-dom`; matrix row Shadow DOM = NOT_IMPLEMENTED.
- `Node.getRootNode()` exists (M38) without the `composed`
  option; event dispatch has no retargeting concept.
- Playwright/Puppeteer pierce open shadow roots in selectors —
  that is the automation payoff, same as iframe was.

## §2 Scope

IN — Shadow DOM Tier 1 (open + closed basics):
- `element.attachShadow({mode:'open'|'closed'})` → ShadowRoot
  (DocumentFragment subclass shape: nodeType 11, `host`, `mode`);
  second attach on same host throws `NotSupportedError`
  DOMException; invalid mode / non-object init → TypeError.
- `element.shadowRoot`: open → the root (identity-stable);
  closed → `null` (root still returned by attachShadow).
- Shadow tree is a real subtree: appendChild/innerHTML/
  querySelector(All)/getElementById on the root work; light-DOM
  queries do NOT see shadow content and vice versa
  (encapsulation); `host.querySelector` does not pierce.
- `getRootNode()` returns the shadow root inside the tree;
  `getRootNode({composed:true})` returns the document.
- Event retargeting Tier 1: an event dispatched inside the
  shadow tree reaches host/document listeners with `target`
  retargeted to the host (composed events); `composedPath()`
  returns the real path incl. shadow nodes for listeners inside,
  and the retargeted path outside — adjudicate exact shape in
  eval §6, never fake.
- Slots Tier 1: `<slot>` in shadow tree, light children assigned
  (`assignedNodes()`/`assignedElements()` basic, named slots via
  `slot` attribute, fallback content when unassigned). No layout
  flattening claim — paint/composition of assigned nodes
  adjudicated in eval §6.
- Declarative shadow DOM (`<template shadowrootmode>`) if free,
  else follow-up.
- Automation: Playwright/Puppeteer selector piercing open roots
  (gate: `page.locator('div >> text=...')` or CSS through shadow
  per driver semantics — pin what actually works, both drivers);
  CDP DOM.getDocument pierced/depth behavior adjudicated, never
  faked.
- Matrix Shadow DOM row updated in BOTH md + JSON.
- Twin gate scripts (loopback fixture): attach open/closed,
  shadowRoot identity/null, encapsulation both ways, innerHTML
  in root, getRootNode composed true/false, retargeting +
  composedPath, slot assignment + fallback, double-attach throw,
  selector piercing per driver.
- Negctl vs M179 binary `~/workspace/m179-logs-v/veyra-debug-m179`
  (debug `39c6762a…`): discriminating fail, nondiscriminating
  pass. Gate should continue on failure if cheap (M179 §7 A1).

OUT: closed-root piercing by drivers (spec: no), CSS scoping /
`:host` / `::slotted` styling, constructable stylesheets /
adoptedStyleSheets, `delegatesFocus`, `slotchange` event if not
free (adjudicate), form-associated custom elements, custom
elements registry itself (separate item), shadow paint
composition beyond adjudicated Tier 1.

## §3 Verification

Standard 11-phase driver in `~/workspace/m180-logs/`, resumable
phase markers, tally `builder-verification-tally.txt`; parent
verifies independently in `~/workspace/m180-logs-v/`. Update
driver sha constants in the same step as any fix-round rebuild
(M179 §7 A2). Dashboard live updates; builder never commits;
parent creates `builder-tally-verified`.
