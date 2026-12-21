# M224 Evaluation — CDP screencast

Gate 8/8 Playwright CDP + 8/8 Puppeteer CDP (page._client();
createCDPSession unsupported by engine target model), negctl M223 1/8 both.
Battery 2099/2121/2099, stub 89/0, TND 104/47 exact canonical, fuzz
2000/0, M11 unmoved. Sha debug 0bc21556, release 96f1107d.

Implementation: Page.startScreencast/stopScreencast/screencastFrameAck,
Page.screencastFrame with real composite raster PNG base64 + metadata
(offsetTop/pageScaleFactor/deviceWidth/Height/scrollOffset/timestamp),
one frame in flight until ack, initial + on-change frames (100ms tick,
FNV hash change detection), maxWidth/maxHeight nearest-neighbour
downscale in engine-api screencast_png, everyNthFrame candidate gating.

Honest remainders: jpeg format errors (no JPEG encoder in tree, same as
captureScreenshot; quality validated but ignored for png); frame rate is
tick-bound (~10fps max), not vsync; no BiDi screencast (no such BiDi
command); Puppeteer createCDPSession still unsupported (pre-existing).

## §7 Parent verdict
(waiting)

## §7 Parent verdict (2026-12-22)
DONE parent-verified. Sha 0bc21556 matches; parent gate 8/8+8/8;
battery 2099/0. Builder: 2099/2121/2099 negctl 1/8 TND exact
regressions 399/400 raw 17/17 Gate3 23/23 jscompat 149+149+6.
Remainders: jpeg format errors (no encoder), ~10fps tick-bound.
