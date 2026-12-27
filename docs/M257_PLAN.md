# M257 Plan — Media batch

Gassed by El 2026-12-28. Audit M246 item 7. Audit current
media element implementation first; baseline from code.

## Scope (honest, no fake playback claims)
1. TimeRanges real type + buffered/seekable/played ranges
   derived from actual load/playback state; seeking flag.
2. crossOrigin reflection + CORS mode wiring where fetch seam
   honestly supports; playsInline, defaultMuted, disablePictureInPicture
   reflection; requestPictureInPicture only if real surface,
   else rejected/absent honestly.
3. textTracks/audioTracks/videoTracks lists (empty honest lists
   with real list types + addTextTrack creating TextTrack with
   cues subset if feasible; label limits).
4. fastSeek, sinkId/setSinkId (reject honestly if no device
   routing), remote (RemotePlayback object honest state).
5. Events/state consistency: ratechange/volumechange/seeking/
   seeked/waiting/playing/canplay ordering vs current impl,
   fix wrong behaviour found.
6. MediaError/MediaStream absence honesty check; do not claim
   getUserMedia etc.

## Verification
Gate CDP+BiDi twins + negctl M256 (a78e921f), prior gates
M242-M256, battery variants, regressions, raw, Gate3,
jscompat, known-fast vs unmoved 50ms. Evaluation §1-6, §7
parent. No commit/push/dashboard. Disk-quota: orphan cleanup
between variants if linker bus-errors, disclose.
