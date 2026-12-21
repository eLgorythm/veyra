// M147 gate — five small gaps over Puppeteer BiDi.
// Checks: @supports evaluation (applies / not-applies / and /
// or / not / selector()), `CSS.supports()` full grammar,
// `navigator.clipboard` write→read round-trip + coercion +
// cross-context isolation + navigation persistence, and the
// `HTMLMediaElement` surface (interface, honest values,
// `play()` rejects `NotSupportedError`, `canPlayType("")`).
//
// NOTE (plan wording, corrected — see eval §5): the plan's
// §1.5 says "`networkState` is `NETWORK_NO_SOURCE` with no
// `src` (and `NETWORK_EMPTY` otherwise)". The names are
// swapped: per the HTML Standard, no `src` is NETWORK_EMPTY
// (0) and a present-but-unloadable `src` is NETWORK_NO_SOURCE
// (3). This gate asserts the spec-correct mapping.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-five-gaps-bidi.mjs
// Exit 0 = all checks pass; exit 1 = failure.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const pageHtml =
  '<!doctype html><html><head><title>FiveGaps</title><style>' +
  '#t1{display:block}@supports (display:grid){#t1{display:none}}' +
  '#t2{display:block}@supports (foo:bar){#t2{display:none}}' +
  '#t3{display:block}@supports (display:grid) and (color:red){#t3{display:none}}' +
  '#t4{display:block}@supports not (foo:bar){#t4{display:none}}' +
  '#t5{display:block}@supports (display:grid) or (foo:bar){#t5{display:none}}' +
  '#t6{display:block}@supports selector(div){#t6{display:none}}' +
  '#t7{display:block}@supports selector(){#t7{display:none}}' +
  '</style></head><body>' +
  '<div id="t1">1</div><div id="t2">2</div><div id="t3">3</div>' +
  '<div id="t4">4</div><div id="t5">5</div><div id="t6">6</div>' +
  '<div id="t7">7</div></body></html>';

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond });
  console.error(`[five-gaps-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};
const eq = (name, got, expected) =>
  check(name, JSON.stringify(got) === JSON.stringify(expected), `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);

// Evaluate with the rejection turned into a sentinel string, so
// a missing feature records FAIL per check instead of aborting
// the gate (the old tree has no clipboard / media at all).
// (`pageEval` is the alias — calling `page.evaluate` here
// would recurse into `evalSafe` itself.)
const pageEval = (page, fn, ...args) => page.evaluate(fn, ...args);
const evalSafe = async (page, fn, ...args) => {
  try { return await pageEval(page, fn, ...args); }
  catch (e) { return `EVAL-ERROR:${e.message}`; }
};

async function main() {
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/page' || url.pathname === '/blank') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(url.pathname === '/page' ? pageHtml : '<!doctype html><title>Blank</title><body>BLANK</body>');
    } else {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('unknown route');
    }
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverErr}`));
    });
  });

  let browser;
  try {
    browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, protocol: 'webDriverBiDi' });
    const page = await browser.newPage();
    await page.goto(`${origin}/page`, { waitUntil: 'load', timeout: 15000 });

    // --- @supports: which rules applied (via computed display) ---
    const disp = (id) => evalSafe(page, (id) => getComputedStyle(document.getElementById(id)).display, id);
    eq('supports-true-applies', await disp('t1'), 'none');
    eq('supports-false-not-applies', await disp('t2'), 'block');
    eq('supports-and-applies', await disp('t3'), 'none');
    eq('supports-not-applies', await disp('t4'), 'none');
    eq('supports-or-applies', await disp('t5'), 'none');
    eq('supports-selector-true-applies', await disp('t6'), 'none');
    eq('supports-selector-empty-not-applies', await disp('t7'), 'block');

    // --- CSS.supports() full grammar ---
    eq('css-supports-single-true', await evalSafe(page, () => CSS.supports('(display: grid)')), true);
    eq('css-supports-single-false', await evalSafe(page, () => CSS.supports('(foo: bar)')), false);
    eq('css-supports-and', await evalSafe(page, () => CSS.supports('(display: grid) and (color: red)')), true);
    eq('css-supports-and-false', await evalSafe(page, () => CSS.supports('(display: grid) and (foo: bar)')), false);
    eq('css-supports-or', await evalSafe(page, () => CSS.supports('(display: grid) or (foo: bar)')), true);
    eq('css-supports-or-false', await evalSafe(page, () => CSS.supports('(foo: bar) or (baz: qux)')), false);
    eq('css-supports-not', await evalSafe(page, () => CSS.supports('not (foo: bar)')), true);
    eq('css-supports-not-true', await evalSafe(page, () => CSS.supports('not (display: grid)')), false);
    eq('css-supports-nested-parens', await evalSafe(page, () => CSS.supports('((display: grid))')), true);
    eq('css-supports-selector', await evalSafe(page, () => CSS.supports('selector(div)')), true);
    eq('css-supports-selector-empty', await evalSafe(page, () => CSS.supports('selector()')), false);
    eq('css-supports-bare-decl', await evalSafe(page, () => CSS.supports('width: 10px')), false);
    eq('css-supports-unknown-fn', await evalSafe(page, () => CSS.supports('frobnicator(x)')), false);
    eq('css-supports-unbalanced', await evalSafe(page, () => CSS.supports('(display: grid')), false);
    eq('css-supports-mixed-and-or', await evalSafe(page, () => CSS.supports('(display: grid) and (color: red) or (foo: bar)')), false);

    // --- navigator.clipboard: round-trip + coercion ---
    eq('clipboard-type', await evalSafe(page, () => typeof navigator.clipboard), 'object');
    eq('clipboard-fresh-empty', await evalSafe(page, async () => navigator.clipboard.readText()), '');
    eq('clipboard-write-read', await evalSafe(page, async () => {
      await navigator.clipboard.writeText('hello-clip');
      return navigator.clipboard.readText();
    }), 'hello-clip');
    eq('clipboard-coerce-number', await evalSafe(page, async () => {
      await navigator.clipboard.writeText(123);
      return navigator.clipboard.readText();
    }), '123');

    // --- navigator.clipboard: survives a same-tab navigation ---
    await page.goto(`${origin}/blank`, { waitUntil: 'load', timeout: 15000 });
    eq('clipboard-survives-nav', await evalSafe(page, async () => navigator.clipboard.readText()), '123');

    // --- navigator.clipboard: cross-context isolation ---
    const ctxB = await browser.createBrowserContext();
    const pageB = await ctxB.newPage();
    await pageB.goto(`${origin}/blank`, { waitUntil: 'load', timeout: 15000 });
    eq('clipboard-cross-context-isolated', await evalSafe(pageB, async () => navigator.clipboard.readText()), '');
    await evalSafe(pageB, async () => navigator.clipboard.writeText('ctx-b-secret'));
    eq('clipboard-cross-context-other-way', await evalSafe(page, async () => navigator.clipboard.readText()), '123');

    // --- HTMLMediaElement surface (guarded per access: on the
    // old tree the constructors are undefined, and one
    // unguarded `instanceof undefined` would reject the whole
    // probe instead of failing each check).
    const media = await evalSafe(page, () => {
      const out = {};
      out.typeofMedia = typeof HTMLMediaElement;
      out.typeofVideo = typeof HTMLVideoElement;
      out.typeofAudio = typeof HTMLAudioElement;
      const hasMedia = typeof HTMLMediaElement === 'function';
      const hasVideo = typeof HTMLVideoElement === 'function';
      const hasAudio = typeof HTMLAudioElement === 'function';
      const v = document.createElement('video');
      const a = document.createElement('audio');
      out.videoInstanceofVideo = hasVideo ? v instanceof HTMLVideoElement : false;
      out.videoInstanceofMedia = hasMedia ? v instanceof HTMLMediaElement : false;
      out.audioInstanceofAudio = hasAudio ? a instanceof HTMLAudioElement : false;
      out.audioInstanceofMedia = hasMedia ? a instanceof HTMLMediaElement : false;
      out.durationNaN = typeof v.duration === 'number' ? Number.isNaN(v.duration) : null;
      out.paused = v.paused;
      out.ended = v.ended;
      out.currentTime = v.currentTime;
      out.networkStateNoSrc = v.networkState;
      out.readyState = v.readyState;
      out.error = v.error;
      out.canPlayMp4 = typeof v.canPlayType === 'function' ? v.canPlayType('video/mp4') : null;
      out.canPlayEmpty = typeof v.canPlayType === 'function' ? v.canPlayType('') : null;
      out.videoWidth = v.videoWidth;
      out.videoHeight = v.videoHeight;
      out.width = v.width;
      out.height = v.height;
      out.poster = v.poster;
      out.constNetworkEmpty = hasMedia ? HTMLMediaElement.NETWORK_EMPTY : null;
      out.constNetworkIdle = hasMedia ? HTMLMediaElement.NETWORK_IDLE : null;
      out.constNetworkLoading = hasMedia ? HTMLMediaElement.NETWORK_LOADING : null;
      out.constNetworkNoSource = hasMedia ? HTMLMediaElement.NETWORK_NO_SOURCE : null;
      out.constHaveNothing = hasMedia ? HTMLMediaElement.HAVE_NOTHING : null;
      out.constHaveMetadata = hasMedia ? HTMLMediaElement.HAVE_METADATA : null;
      out.constHaveCurrentData = hasMedia ? HTMLMediaElement.HAVE_CURRENT_DATA : null;
      out.constHaveFutureData = hasMedia ? HTMLMediaElement.HAVE_FUTURE_DATA : null;
      out.constHaveEnoughData = hasMedia ? HTMLMediaElement.HAVE_ENOUGH_DATA : null;
      if (typeof v.src === 'string') v.src = 'http://127.0.0.1:9/x.mp4';
      out.networkStateWithSrc = v.networkState;
      out.currentSrc = v.currentSrc;
      if (typeof v.pause === 'function') v.pause();
      out.pausedAfterPause = v.paused;
      return out;
    });
    eq('media-typeof', [media.typeofMedia, media.typeofVideo, media.typeofAudio], ['function', 'function', 'function']);
    eq('media-instanceof', [media.videoInstanceofVideo, media.videoInstanceofMedia, media.audioInstanceofAudio, media.audioInstanceofMedia], [true, true, true, true]);
    eq('media-duration-nan', media.durationNaN, true);
    eq('media-paused', media.paused, true);
    eq('media-ended', media.ended, false);
    eq('media-current-time', media.currentTime, 0);
    eq('media-network-no-src', media.networkStateNoSrc, 0);
    eq('media-ready-state', media.readyState, 0);
    eq('media-error-null', media.error, null);
    eq('media-canplaytype', [media.canPlayMp4, media.canPlayEmpty], ['', '']);
    eq('media-video-dims', [media.videoWidth, media.videoHeight, media.width, media.height], [0, 0, 0, 0]);
    eq('media-poster', media.poster, '');
    eq('media-consts-network', [media.constNetworkEmpty, media.constNetworkIdle, media.constNetworkLoading, media.constNetworkNoSource], [0, 1, 2, 3]);
    eq('media-consts-ready', [media.constHaveNothing, media.constHaveMetadata, media.constHaveCurrentData, media.constHaveFutureData, media.constHaveEnoughData], [0, 1, 2, 3, 4]);
    eq('media-network-with-src', media.networkStateWithSrc, 3);
    check('media-current-src', media.currentSrc === 'http://127.0.0.1:9/x.mp4', `got ${media.currentSrc}`);
    eq('media-pause-noop', media.pausedAfterPause, true);

    // play() rejects NotSupportedError (video + audio).
    eq('media-play-rejects', await evalSafe(page, async () => {
      const v = document.createElement('video');
      try { await v.play(); return null; } catch (e) { return e.name; }
    }), 'NotSupportedError');
    eq('media-audio-play-rejects', await evalSafe(page, async () => {
      const a = document.createElement('audio');
      try { await a.play(); return null; } catch (e) { return e.name; }
    }), 'NotSupportedError');
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixture.close();
  }

  const failed = results.filter((r) => !r.ok);
  console.log(JSON.stringify({ ok: failed.length === 0, passed: results.length - failed.length, failed: failed.map((f) => f.name), total: results.length }));
  if (failed.length > 0) process.exit(1);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
