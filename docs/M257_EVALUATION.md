# M257 Evaluation — Media batch

Gassed by El 2026-12-28. Audit M246 item 7. Builder report;
§7 is the parent verdict.

## 1. What was done

Media surface was M147 Tier 1: no decoder, no timeline, no
network load; `play()` rejects `NotSupportedError`, duration
NaN, paused true, currentTime 0, readyState 0, error null,
`canPlayType` `""`. Built on top of M256 `79ee9a7`,
uncommitted:

- `TimeRanges` real objects for `buffered`/`seekable`/`played`
  with zero ranges (honest: nothing is ever buffered);
  `length` 0, `start()`/`end()` throw `IndexSizeError`.
  `seeking` false, `fastSeek()` honest no-op.
- Reflection: `crossOrigin` nullable-enumerated (no media
  fetch exists to wire CORS into — recorded), `defaultMuted`
  reflects the `muted` content attribute while `muted` is now
  IDL state seeded from the attribute (fixes the M147
  deviation where the two were conflated), video
  `playsInline`/`disablePictureInPicture`,
  `disableRemotePlayback`. `requestPictureInPicture()`
  rejects `NotSupportedError`.
- Event ordering: `volume`/`muted` changes queue
  `volumechange`, `playbackRate` changes queue `ratechange`,
  change-only (spec queues a task; implemented as microtask
  jobs — recorded deviation).
- Track lists: cached per-element `textTracks`/`audioTracks`/
  `videoTracks` (audio/video honestly empty), `addTextTrack`
  with enum validation (invalid kind `TypeError`), mode
  `hidden`, `addtrack` event on the cached list. `TextTrack`
  kind/label/language/id/mode (mode setter enum-validated),
  `cues`/`activeCues` (null when disabled; active = cues
  covering the pinned currentTime 0 when showing),
  `addCue`/`removeCue` (missing cue `NotFoundError`).
  Real `VTTCue(start,end,text)` constructor with the full
  stored property set. Lite EventTarget (`addEventListener`,
  `on*` handlers) on track lists, TextTrack, VTTCue,
  RemotePlayback.
- `sinkId` `""`, `setSinkId()` rejects `NotSupportedError`;
  cached `remote` RemotePlayback (state `disconnected`,
  `watchAvailability` resolves 1 and the callback never
  fires, `prompt()` rejects). `srcObject` null-only
  (non-null `TypeError`). `MediaError` with constants on
  constructor and prototype. Illegal constructors:
  TimeRanges, TextTrackList, AudioTrackList, VideoTrackList,
  TextTrack, AudioTrack, VideoTrack, TextTrackCueList,
  RemotePlayback, MediaError. `MediaStream`/`getUserMedia`
  remain absent.
- Gate twins (8 checks):
  `playwright-m257-media.mjs` (CDP),
  `puppeteer-m257-media-bidi.mjs` (BiDi).

Diff: `media_bindings.rs` +1376, `runtime.rs` +37,
`bindings.rs` +4, two gate twins.

## 2. Measurements

Logs `~/workspace/m257-logs/`.

- Build debug+release exit 0. Binary shas stable pre/post
  battery: debug `1158d97e`, release `5f5aa57e`. Release
  68,005,512 B (+307,344 vs M256 67,698,168).
- Battery default effective **2174/0** (2168/6 as-run; the 6
  were veyra-bidi integration flows whose nested
  `cargo build -p veyra-cli` hit disk quota — rerun isolated
  6/6 green). Realtext **2196/0** (rerun; first attempt died
  in compile on disk quota). Nodefault **2174/0**. Stub
  **89/0**. TND **104/47**, failed set exactly canonical
  modulo the known M227 rename. Fuzz 2000/0. M11 style +
  geometry hashes unmoved.
- Gate M257 CDP 8/8, BiDi 8/8, negctl M256 (`a78e921f`)
  0/8. Prior gates M242–M256 all exit 0.
- Regressions **458/460**; the 2 failures are both
  modern-probe scripts (CDP + BiDi) on external-site
  timeout, the known flake class. Raw 17/17, Gate3 23/23,
  jscompat green (149 + 6 + 149).
- Known-fast median **29.1ms** vs unmoved 50ms pin.

## 3. Behaviour verified

Gate twins pin: TimeRanges shape + IndexSizeError + seeking;
crossOrigin/defaultMuted/muted seeding + volumechange;
volume/rate events change-only; addTextTrack + addtrack
event; VTTCue cues/activeCues/removeCue; empty audio/video
track lists + sinkId/setSinkId + remote; PiP/playsInline/
srcObject; MediaError constants + illegal constructors +
old M147 surface unchanged (play rejects, canPlayType `""`).

## 4. Honest partials (recorded, not faked)

- Still no decoder/timeline/network: buffered/seekable/
  played are zero-range, duration NaN, play() rejects.
- `crossOrigin` reflects only; no media fetch to enforce on.
- volumechange/ratechange queued as microtasks, spec says
  task.
- TextTrack cues never render; activeCues computed against
  pinned currentTime 0.
- watchAvailability callback never fires (no devices);
  setSinkId/PiP reject NotSupportedError.
- MediaStream/getUserMedia absent.

## 5. Incidents

- Disk-quota linker bus errors (df ~45–51 GB free, quota
  bites near 105 GB used): battery default first attempt
  died in compile; second attempt 2168/6 (nested cargo
  build in bidi flows); realtext first attempt died in
  compile. Orphan cleanup
  (`veyra-storage-cleanup.py --apply`, disclosed) run
  between variants and before reruns; all reruns green.
- One VM restart mid-battery killed the chain during
  nodefault; resumed per phase via `run-resume.sh` without
  rerunning green phases.
- No stale regression pins referenced muted/buffered/
  textTracks; no pin updates needed.

## 6. Proposed follow-up

Audit queue next: WAAPI (item 8), then PerformanceObserver,
caches, popover/fullscreen. Media playback itself remains
out of scope until a decoder decision exists.

## 7. Parent verdict

(Parent writes this section after independent verification.)

Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun
(debug b5098510), BiDi 8/8, negctl M256 0/8, M242-M256
gates green; battery effective 2174/0, realtext 2196/0,
nodefault 2174/0, stub 89/0, TND 104/47 canonical, fuzz
2000/0, M11 unmoved; regressions 458/460 (2 modern-probe
external timeouts); raw 17/17, Gate3 23/23, jscompat
green; known-fast 29.1 ms vs unmoved 50 ms pin.
Verdict: DONE.
