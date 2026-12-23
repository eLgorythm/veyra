// Gate 1 (M101): Playwright over CDP — GlobalEventHandlers /
// WindowEventHandlers (`on*` IDL attributes).
//
// Assertions:
//   (1) for EVERY table name (118): `"onX" in window` /
//       `in document` / `in element` is true; the getter is
//       `null` initially (except `onpopstate`, which the
//       fixture script assigns on every load);
//   (2) setter stores and the getter returns the SAME function
//       (window, document, element);
//   (3) setter `null` / non-function clears, no throw;
//   (4) re-assignment replaces (the OLD handler no longer fires);
//   (5) firing live: element `onclick` fires on a driver click;
//       `oninput` fires on a JS-dispatched `input` event;
//       window `onpopstate` fires on traversal.
//
// Usage: node cdp-event-handlers.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// The 118 table names (M101), no `on` prefix — the same list
// as `EVENT_HANDLER_NAMES` in bindings.rs.
const NAMES = [
  'abort', 'auxclick', 'beforeinput', 'beforematch', 'beforetoggle', 'blur', 'cancel',
  'canplay', 'canplaythrough', 'change', 'click', 'close', 'command', 'contextlost',
  'contextmenu', 'contextrestored', 'copy', 'cuechange', 'cut', 'dblclick', 'drag',
  'dragend', 'dragenter', 'dragleave', 'dragover', 'dragstart', 'drop', 'durationchange',
  'emptied', 'ended', 'error', 'focus', 'formdata', 'input', 'invalid', 'keydown',
  'keypress', 'keyup', 'load', 'loadeddata', 'loadedmetadata', 'loadstart', 'mousedown',
  'mouseenter', 'mouseleave', 'mousemove', 'mouseout', 'mouseover', 'mouseup', 'paste',
  'pause', 'play', 'playing', 'progress', 'ratechange', 'reset', 'resize', 'scroll',
  'scrollend', 'securitypolicyviolation', 'seeked', 'seeking', 'select', 'slotchange',
  'stalled', 'submit', 'suspend', 'timeupdate', 'toggle', 'volumechange', 'waiting',
  'webkitanimationend', 'webkitanimationiteration', 'webkitanimationstart',
  'webkittransitionend', 'wheel',
  'pointerdown', 'pointerup', 'pointermove', 'pointerover', 'pointerout',
  'pointerenter', 'pointerleave', 'pointercancel', 'gotpointercapture',
  'lostpointercapture', 'touchstart', 'touchmove', 'touchend',
  'touchcancel', 'animationstart', 'animationend', 'animationiteration',
  'transitionstart', 'transitionend', 'transitionrun', 'transitioncancel',
  'fullscreenchange', 'fullscreenerror', 'visibilitychange',
  'afterprint', 'beforeprint', 'beforeunload', 'hashchange', 'languagechange', 'message',
  'messageerror', 'offline', 'online', 'pagehide', 'pagereveal', 'pageshow', 'pageswap',
  'popstate', 'rejectionhandled', 'storage', 'unhandledrejection', 'unload',
];

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Event Handlers Fixture</title>' +
  '</head><body style="margin:0">' +
  '<button id="btn" style="width:120px;height:40px">click me</button>' +
  '<input id="inp" type="text" style="width:120px;height:30px">' +
  '<script>window.__log = []; window.__pop = [];' +
  "window.onpopstate = function(e) { window.__pop.push('on:' + JSON.stringify(e.state)); };" +
  '</script></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => {
  serverOut += d;
});
server.stderr.on('data', (d) => {
  serverErr += d;
});
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () =>
      reject(
        new Error(
          `server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`,
        ),
      ),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[cdp-event-handlers] ${step} OK`);
};

// `history.back()` reloads the document: the evaluate that
// triggers it may die with "Execution context was destroyed"
// when the old context goes away before the driver reads the
// reply. That error is the traversal landing, not a failure.
const evalNav = async (page, fn) => {
  try {
    await page.evaluate(fn);
  } catch (e) {
    if (!String(e.message).includes('Execution context was destroyed')) throw e;
  }
};

// After a traversal the driver's execution-context tracking
// can lag the new document: poll until the `onpopstate`
// handler (assigned by the fixture script on every load)
// records the event.
const waitPop = async (page, step, timeoutMs = 15_000) => {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    let n = -1;
    try {
      n = await page.evaluate(() => window.__pop.length);
    } catch (e) {
      if (!String(e.message).includes('Execution context was destroyed')) throw e;
    }
    if (n > 0) {
      console.error(`[cdp-event-handlers] ${step} OK`);
      return;
    }
    if (Date.now() > deadline) {
      fail(step, `timed out waiting for onpopstate, __pop length=${n}`);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });
    // (1) `in` true for every name on all three targets;
    // getter `null` initially (except `onpopstate`, assigned
    // by the fixture script).
    const sweep = await page.evaluate((names) => {
      const missingIn = [];
      const nonNull = [];
      const el = document.getElementById('btn');
      for (const n of names) {
        const p = 'on' + n;
        if (!(p in window) || !(p in document) || !(p in el)) missingIn.push(p);
        if (n === 'popstate') continue;
        if (window[p] !== null || document[p] !== null || el[p] !== null) nonNull.push(p);
      }
      return { missingIn, nonNull, count: names.length };
    }, NAMES);
    eq(sweep.count, 118, '1 table has 118 names');
    eq(sweep.missingIn.length, 0, `1 in-operator sweep (missing: ${JSON.stringify(sweep.missingIn)})`);
    eq(sweep.nonNull.length, 0, `1 initial-null sweep (non-null: ${JSON.stringify(sweep.nonNull)})`);
    eq(
      await page.evaluate(() => typeof window.onpopstate),
      'function',
      '1 onpopstate assigned by fixture script',
    );
    // (2) Setter stores, getter returns the SAME function.
    eq(
      await page.evaluate(() => {
        window.__f = function () {};
        window.onclick = window.__f;
        document.onclick = window.__f;
        document.getElementById('btn').oninput = window.__f;
        return window.onclick === window.__f
          && document.onclick === window.__f
          && document.getElementById('btn').oninput === window.__f;
      }),
      true,
      '2 setter stores same function (window/document/element)',
    );
    // (3) Setter `null` / non-function clears, no throw (the
    // evaluates succeeding IS the no-throw proof).
    eq(
      await page.evaluate(() => {
        window.onclick = null;
        document.onclick = 42;
        document.getElementById('btn').oninput = 'x';
        return window.onclick === null
          && document.onclick === null
          && document.getElementById('btn').oninput === null;
      }),
      true,
      '3 null / non-function clears',
    );
    // (4) Re-assignment replaces (OLD handler no longer fires).
    eq(
      await page.evaluate(() => {
        window.__log = [];
        const f1 = () => window.__log.push('a');
        const f2 = () => window.__log.push('b');
        const btn = document.getElementById('btn');
        btn.onclick = f1;
        btn.onclick = f2;
        btn.dispatchEvent(new Event('click'));
        window.onclick = f1;
        window.onclick = f2;
        window.dispatchEvent(new Event('click'));
        return window.__log.join(',');
      }),
      'b,b',
      '4 re-assignment replaces (old no longer fires)',
    );
    // (5a) Element `onclick` fires on a driver click. Clear
    // `window.onclick` first (step 4 left it set): a button
    // click bubbles all the way to the window, so a live
    // window handler would append to the same log.
    await page.evaluate(() => {
      window.__log = [];
      window.onclick = null;
      document.getElementById('btn').onclick = () => window.__log.push('click');
    });
    await page.click('#btn');
    eq(
      await page.evaluate(() => window.__log.join(',')),
      'click',
      '5a onclick fires on driver click',
    );
    // (5b) `oninput` fires on a JS-dispatched `input` event.
    eq(
      await page.evaluate(() => {
        window.__log = [];
        document.getElementById('inp').oninput = (e) => window.__log.push('input:' + e.type);
        document.getElementById('inp').dispatchEvent(new Event('input'));
        return window.__log.join(',');
      }),
      'input:input',
      '5b oninput fires on dispatched input event',
    );
    // (5c) Window `onpopstate` fires on traversal (the fixture
    // script assigns it on every load).
    await page.goto(`${base}/a`, { timeout: 30_000 });
    await page.goto(`${base}/b`, { timeout: 30_000 });
    await evalNav(page, () => history.back());
    await waitPop(page, '5c onpopstate fires on traversal');
    eq(
      await page.evaluate(() => window.__pop[0].startsWith('on:')),
      true,
      '5c popstate recorded with state',
    );
    console.error('[cdp-event-handlers] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-event-handlers] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
