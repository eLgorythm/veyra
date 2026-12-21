// Gate 1 (M110): Playwright over CDP — JS `DOMContentLoaded` /
// `load` events to the page (the M80 protocol side finally
// reaches page scripts). The same seven assertions as Gate 1
// (puppeteer-domcontentloaded-load-bidi.mjs), driven over CDP:
//   (1) DCL fires with readyState "interactive";
//   (2) DCL fires AFTER scripts ran (the ordering-trap proof);
//   (3) load fires with readyState "complete";
//   (4) `window.onload` fires;
//   (5) `<body onload>` is SHADOWED by the head script's
//       `window.onload` (M119: one shared slot — the script
//       is the later writer, so the attribute does not fire;
//       the attribute-alone case is covered by the M119 gate
//       and the engine tests).
//   (6) `readystatechange` fires on both flips, in order;
//   (7) `document.readyState` reads "complete" after load.
//
// Usage: node playwright-domcontentloaded-load.mjs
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

const fixtureHtml =
  '<!doctype html><html><head><title>DCL Load</title><script>' +
  'window.__dcl = null; window.__dclScriptRan = null;' +
  'window.__load = null; window.__onload = false; window.__rs = [];' +
  'document.addEventListener("DOMContentLoaded", () => { window.__dcl = document.readyState; window.__dclScriptRan = !!window.__scriptRan; });' +
  'window.addEventListener("load", () => { window.__load = document.readyState; });' +
  'window.onload = () => { window.__onload = true; };' +
  'document.onreadystatechange = () => { window.__rs.push(document.readyState); };' +
  '</script></head><body onload="window.__bodyOnload = true">' +
  '<script>window.__scriptRan = true;</script></body></html>';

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
  console.error(`[playwright-domcontentloaded-load] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    const state = await page.evaluate(() => ({
      dcl: window.__dcl,
      dclScriptRan: window.__dclScriptRan,
      load: window.__load,
      onload: window.__onload,
      bodyOnload: window.__bodyOnload,
      rs: JSON.stringify(window.__rs),
      readyState: document.readyState,
    }));

    eq(state.dcl, 'interactive', '1 DCL fires with readyState interactive');
    eq(state.dclScriptRan, true, '2 DCL fires after scripts ran');
    eq(state.load, 'complete', '3 load fires with readyState complete');
    eq(state.onload, true, '4 window.onload fires');
    // M119: the fixture's body attribute is shadowed — the
    // head script's `window.onload` is the later writer to the
    // one shared slot, so the attribute does not fire.
    // (`== null` covers both serializations of "never set":
    // BiDi returns null, CDP drops the key → undefined.)
    eq(state.bodyOnload == null, true, '5 body onload shadowed by window.onload');
    eq(state.rs, '["interactive","complete"]', '6 readystatechange fires on both flips in order');
    eq(state.readyState, 'complete', '7 readyState complete after load');

    console.error('[playwright-domcontentloaded-load] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-domcontentloaded-load] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
