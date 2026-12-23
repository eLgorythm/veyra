# M234 Plan — navigator + window globals/console/performance
Source audit M231 tier-1 #7+#8. Baseline M233 battery 2108 regression 418/418.
Scope honest values only (no fake support): navigator language/languages,
cookieEnabled, hardwareConcurrency (real), appName/appVersion/appCodeName/
product/vendor, doNotTrack, pdfViewerEnabled, webdriver=false, javaEnabled,
plugins/mimeTypes empty lists, sendBeacon (real POST), vibrate (no-op false/
true honestly), userActivation, connection (effectiveType etc from offline
state), storage.estimate/persist/persisted, permissions.query, locks.request
basic; window self, screen+orientation, origin, outerWidth/Height,
alert/confirm/prompt/print (dialog interception honest), requestIdleCallback,
visualViewport, crossOriginIsolated=false, EventTarget ctor, Image/Audio/
Option ctors, DOMMatrix/DOMPoint, console batch, performance mark/measure/
getEntries*/clear*, navigation/timing entries basic.
Absent-stay-absent: share/canShare/getBattery/geolocation/mediaDevices/
serviceWorker/bluetooth etc (no fake).
Gate 8 CDP+BiDi negctl M233. Full suites dashboard live no commit.
