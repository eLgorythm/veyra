# M182 Plan — frameset Tier 1 (chain item 25, last item)

Picked by El 2026-12-10 04:05 WIB. document.write Tier 2 stays
parked. Audit basis 2026-12-09: no InFrameset parser mode
(`veyra-html/src/tree_builder.rs` states no framesets; frameset
routed to InBody, element inserted as-is, head/frameset in body
ignored); no `<frame src>` loading, no cols/rows layout; body/
frameset handler reflection exists (events.rs). Two M157 parser
findings ride along: `<col>` placement, whitespace table
children — fix or adjudicate explicitly, never silently drop.

## §2 Scope

IN — frameset Tier 1:
- Parser: InFrameset insertion mode per WHATWG subset needed
  for real frameset documents (frameset/frame/noframes,
  whitespace, comments); frameset document replaces body.
- `<frame src>` loads via the M179 FrameRegistry (nested
  browsing context per frame, same-origin/relative; cross-origin
  contentDocument null, WindowProxy whitelist — same honesty as
  iframe Tier 1). `name` targeting for frame lookup.
- Layout: cols/rows parsing (px, %, *) and box allocation for
  frameset children; nested framesets. Paint of child content
  only if it comes free from the frame path — otherwise
  recorded deviation like M179 frame paint.
- IDL: HTMLFrameSetElement cols/rows reflection,
  HTMLFrameElement src/name/contentWindow/contentDocument.
- Automation: frames appear in BiDi getTree children + CDP
  frame tree like iframes; evaluate routing to frame context.
- Matrix row(s) updated MD+JSON, claim sized to gate evidence.
- Twin gate continue-on-failure; negctl vs M181 binary
  `~/workspace/m181-logs-v/veyra-debug-m181` (debug dde74394…).
- M157 findings: `<col>` placement + whitespace table children
  fixed with tests or adjudicated in eval §6 with evidence.

OUT: frame border/scrolling/margin attributes behavior beyond
reflection, `target` navigation semantics beyond name lookup,
document.write Tier 2, postMessage (23c).

## §3 Verification

Standard 11-phase driver `~/workspace/m182-logs/`, resumable
markers, tally; parent verifies in `~/workspace/m182-logs-v/`.
Dashboard live; builder never commits; parent creates
builder-tally-verified. Baseline M181: battery
1958/1978/1958/83, regressions 256, matrix 201/92, CDP 92/16,
lib 371/1018. WPT html5lib tree-construction must not regress
(M156 baseline 1319/1692) — report the number.
