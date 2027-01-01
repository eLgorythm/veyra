# M271 Evaluation — Automation: SW subresource + BiDi print/setBypassCSP

## 1. Scope
El gassed 2027-01-01 from the automation audit (Medium #3 +
two of #4). SW fetch interception for subresources
(img/script/link/css), BiDi `browsingContext.print` +
`browsingContext.setBypassCSP` (62→64/69 known).

## 2. What landed
- Subresources: engine resource loader (`fetch_many_logged`,
  covering static batches, dynamic loads, CSS imports/bg
  images) first offers each allowed non-data GET to a
  controlling SW with destination image/script/style; only
  non-responded requests reach the network. Preload is
  skipped when a SW controls the URL (it would bypass the
  handler). Automation interception armed = SW skipped
  (M270 navigation rule). CSP gate still applies before SW.
  SW-synthesized image responses without content-type are
  sniffed by magic bytes for the decoder.
- `browsingContext.print`: one-page PDF embedding the
  composited viewport raster as an RGB image XObject
  (stored-deflate zlib, hand-rolled). Page/margin cm,
  scale 0.1–2 validated, orientation swaps dims.
- `browsingContext.setBypassCSP`: per-tab flag, dies with
  tab; CSP dropped at document load + subresource check
  bypassed immediately; other policy (permissions,
  referrer, frame options) untouched. Bool|null only.

## 3. Gate
Twins 9/9 both lanes (script/css/img/dynamic via SW with
zero server hits, fallthrough, destinations, SW 404 /
print PDF / CSP off-on). Negctl M270 (`0e5b9cb7`): CDP
3/9, BiDi 2/9 (print/setBypassCSP `unknown method`).

## 4. Chain (~/workspace/m271-logs/, sequential)
Battery default 2194/0, realtext 2215/1 (m12 probe-layout
timing flake; single rerun pass), nodefault 2194/0, stub
91/0, TND 104/47 exit 101 (set = canonical except the
pre-existing renamed tab test), fuzz exit 0, M11 unmoved.
Binary shas stable pre/post battery (debug 2dc0d761,
release 80843e28). Gates M242-M271 all exit 0, negctls
exit 1, react-bench exit 0. Regressions 484 pass / 4 fail:
3 external-probe timeouts (modern-probe, probe, wikipedia)
+ m260 timing (same failure on M270 negctl same window,
ratio unchanged) = 484/484 non-external effective + m260
load flake. Raw 17/17, Gate3 23/23, jscompat 149+149+6.
Note: disk-quota linker bus errors killed early battery
variant phases; resumed after deps cleanup, phases rerun
in full (CARGO_BUILD_JOBS=1).

## 5. Honest remainders
Print is a raster page (no text layer, no multi-page flow,
background/shrinkToFit accepted-not-honored beyond raster
fit); margins collapse to max. SW intercept: GET
subresources only (font via CSS url() rides the image/
stylesheet batches only where collected), non-GET and
WebSocket untouched. Remaining BiDi unknown 5:
getClientWindows, setClientWindowState, start/stopScreencast,
setClientHintsOverride. JS interrupt + head-of-line remain
parked architecture.

## 6. Files
service_worker.rs (destination), veyra-js lib
(sw_intercept_subresource), engine-api (loader intercept,
preload skip, bypass set, print_pdf), devtools actor
(SetBypassCsp/PrintPdf), bidi dispatch (2 arms + unit
test), gate twins, README last-5, ROADMAP bullet.

## 7. Parent verdict
Parent rerun CDP gate 9/9, sha 2dc0d761 matches builder. DONE.
