# M224 Plan — CDP screencast
Queue #61 last big item. Baseline M223 battery 2099/2121/2099 regression
397/398 jscompat 149+149+6 matrix 221/136 TND 104/47 exact M11 unmoved.
Scope: Page.startScreencast/stopScreencast/screencastFrameAck,
Page.screencastFrame events (base64 png/jpeg, metadata timestamp/
deviceWidth/Height/pageScaleFactor/offsetTop/scrollOffset), ack flow
(one frame in flight), frame on change + initial frame, quality/format/
maxWidth/maxHeight/everyNthFrame honored honestly.
Gate 8 checks Playwright CDP + Puppeteer CDP/BiDi-appropriate twin,
negctl M223 fails most. No fake frames; dashboard live; no commit.
