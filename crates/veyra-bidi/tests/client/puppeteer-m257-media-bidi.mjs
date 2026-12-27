// Gate M257 (Puppeteer BiDi): media batch.
// Twin: playwright-m257-media.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body>x</body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m257] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 TimeRanges honest empty + seeking', async () => ev(() => {
    const v = document.createElement('video');
    let startThrew = '';
    try { v.buffered.start(0); } catch (e) { startThrew = e.name; }
    return { ok: v.buffered instanceof TimeRanges && v.buffered.length === 0
      && v.seekable instanceof TimeRanges && v.seekable.length === 0
      && v.played instanceof TimeRanges && v.played.length === 0
      && v.seeking === false && startThrew === 'IndexSizeError'
      && v.duration !== v.duration && v.readyState === 0 && v.paused === true,
      startThrew };
  }));

  await runCheck('2 crossOrigin/defaultMuted/muted state', async () => ev(async () => {
    const v = document.createElement('video');
    const events = [];
    v.addEventListener('volumechange', () => events.push('volumechange'));
    const before = [v.crossOrigin, v.defaultMuted, v.muted];
    v.crossOrigin = 'use-credentials';
    v.defaultMuted = true;
    const mid = [v.crossOrigin, v.getAttribute('crossorigin'), v.defaultMuted, v.muted];
    v.muted = false;
    v.crossOrigin = null;
    await new Promise(r => setTimeout(r, 30));
    return { ok: before[0] === null && before[1] === false && before[2] === false
      && mid[0] === 'use-credentials' && mid[1] === 'use-credentials'
      && mid[2] === true && mid[3] === true
      && v.muted === false && v.defaultMuted === true && v.crossOrigin === null
      && events.length === 1, before, mid, events };
  }));

  await runCheck('3 volume/rate events on change only', async () => ev(async () => {
    const a = document.createElement('audio');
    const events = [];
    a.addEventListener('volumechange', () => events.push('volumechange'));
    a.addEventListener('ratechange', () => events.push('ratechange'));
    a.volume = 0.5; a.volume = 0.5; a.playbackRate = 2; a.defaultPlaybackRate = 1.5;
    await new Promise(r => setTimeout(r, 30));
    return { ok: a.volume === 0.5 && a.playbackRate === 2 && a.defaultPlaybackRate === 1.5
      && events.join(',') === 'volumechange,ratechange', events };
  }));

  await runCheck('4 textTracks addTextTrack + addtrack event', async () => ev(() => {
    const v = document.createElement('video');
    const seen = [];
    v.textTracks.addEventListener('addtrack', e => seen.push(e.track.kind));
    v.textTracks.onaddtrack = e => seen.push('on:' + e.track.label);
    const t = v.addTextTrack('subtitles', 'Indonesia', 'id');
    let badKind = '';
    try { v.addTextTrack('bogus'); } catch (e) { badKind = e.name; }
    return { ok: v.textTracks instanceof TextTrackList && v.textTracks.length === 1
      && v.textTracks[0].kind === 'subtitles' && t instanceof TextTrack
      && t.label === 'Indonesia' && t.language === 'id' && t.mode === 'hidden'
      && t.id === '' && v.textTracks.getTrackById('') !== null
      && v.textTracks === v.textTracks && badKind === 'TypeError'
      && seen.join(',') === 'subtitles,on:Indonesia', seen, badKind };
  }));

  await runCheck('5 VTTCue addCue/cues/activeCues/removeCue', async () => ev(() => {
    const v = document.createElement('video');
    const t = v.addTextTrack('captions', 'CC', 'en');
    const cue = new VTTCue(0, 2, 'halo');
    cue.id = 'c1';
    t.addCue(cue);
    const inHidden = [t.cues.length, t.cues[0].text, t.activeCues.length,
      t.cues.getCueById('c1')?.text];
    t.mode = 'showing';
    const active = t.activeCues.length;
    t.removeCue(cue);
    let removeThrew = '';
    try { t.removeCue(cue); } catch (e) { removeThrew = e.name; }
    t.mode = 'disabled';
    return { ok: inHidden[0] === 1 && inHidden[1] === 'halo' && inHidden[2] === 0
      && inHidden[3] === 'halo' && active === 1 && t.cues === null
      && removeThrew === 'NotFoundError'
      && cue.startTime === 0 && cue.endTime === 2 && cue.align === 'center',
      inHidden, active, removeThrew };
  }));

  await runCheck('6 audio/video tracks empty + sinkId/remote honest', async () => ev(async () => {
    const v = document.createElement('video');
    let sinkErr = '', promptErr = '';
    try { await v.setSinkId('x'); } catch (e) { sinkErr = e.name; }
    try { await v.remote.prompt(); } catch (e) { promptErr = e.name; }
    const watchId = await v.remote.watchAvailability(() => {});
    return { ok: v.audioTracks instanceof AudioTrackList && v.audioTracks.length === 0
      && v.videoTracks instanceof VideoTrackList && v.videoTracks.length === 0
      && v.audioTracks.getTrackById('x') === null
      && v.sinkId === '' && sinkErr === 'NotSupportedError'
      && v.remote instanceof RemotePlayback && v.remote.state === 'disconnected'
      && v.remote === v.remote && promptErr === 'NotSupportedError'
      && typeof watchId === 'number', sinkErr, promptErr, watchId };
  }));

  await runCheck('7 PiP/playsInline/srcObject honesty', async () => ev(async () => {
    const v = document.createElement('video');
    let pipErr = '', srcObjErr = '';
    try { await v.requestPictureInPicture(); } catch (e) { pipErr = e.name; }
    try { v.srcObject = {}; } catch (e) { srcObjErr = e.name; }
    v.playsInline = true; v.disablePictureInPicture = true; v.srcObject = null;
    return { ok: pipErr === 'NotSupportedError' && srcObjErr === 'TypeError'
      && v.playsInline === true && v.getAttribute('playsinline') !== null
      && v.disablePictureInPicture === true && v.srcObject === null
      && document.pictureInPictureElement === null, pipErr, srcObjErr };
  }));

  await runCheck('8 MediaError/illegal ctors + old surface', async () => ev(async () => {
    const v = document.createElement('video');
    let illegal = 0;
    for (const C of [TimeRanges, TextTrack, TextTrackList, MediaError, RemotePlayback]) {
      try { new C(); } catch (e) { if (e.name === 'TypeError') illegal++; }
    }
    let playErr = '';
    try { await v.play(); } catch (e) { playErr = e.name; }
    v.fastSeek(5);
    return { ok: illegal === 5 && MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED === 4
      && MediaError.prototype.MEDIA_ERR_NETWORK === 2 && v.error === null
      && playErr === 'NotSupportedError' && v.currentTime === 0
      && v.canPlayType('video/mp4') === '' && typeof MediaStream === 'undefined'
      && !(navigator.mediaDevices && navigator.mediaDevices.getUserMedia),
      illegal, playErr };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m257] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
