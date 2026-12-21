// Gate 1 (M110): Puppeteer over BiDi — JS `DOMContentLoaded` /
// `load` events to the page (the M80 protocol side finally
// reaches page scripts).
//
// Assertions (all on ONE page load, one fixture — no reloads,
// no `waitForSelector`: the M105 BiDi isolated-realm gap means
// `waitForSelector` fails after a second navigation):
//   (1) DCL fires with readyState "interactive";
//   (2) DCL fires AFTER scripts ran (the ordering-trap proof —
//       a step-3 dispatch would see `__scriptRan` unset);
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
// The fixture is a local HTTP server (the M106/M109 pattern —
// NOT a data: URL: a newline inside a data: URL makes
// `parse_url` reject it and the input gets misclassified as a
// search query, a pre-existing bug out of scope for M110).
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-domcontentloaded-load-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-domcontentloaded-load-bidi] ${step} OK`);
};

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk
        .toString()
        .match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(`${base}/`, { timeout: 30_000 });

    // The load is synchronous in the engine, so every flag is
    // already set by the time `goto` resolves; a settle read
    // keeps the assertions honest about post-load state.
    const state = await page.evaluate(() => ({
      dcl: window.__dcl,
      dclScriptRan: window.__dclScriptRan,
      load: window.__load,
      onload: window.__onload,
      bodyOnload: window.__bodyOnload,
      rs: JSON.stringify(window.__rs),
      readyState: document.readyState,
    }));

    // (1) DCL fires with readyState "interactive".
    eq(state.dcl, 'interactive', '1 DCL fires with readyState interactive');
    // (2) DCL fires AFTER scripts ran (ordering-trap proof).
    eq(state.dclScriptRan, true, '2 DCL fires after scripts ran');
    // (3) load fires with readyState "complete".
    eq(state.load, 'complete', '3 load fires with readyState complete');
    // (4) `window.onload` fires.
    eq(state.onload, true, '4 window.onload fires');
    // (5) M119: the fixture's body attribute is shadowed —
    // the head script's `window.onload` is the later writer
    // to the one shared slot, so the attribute does not fire.
    // (`== null` covers both serializations of "never set":
    // BiDi returns null, CDP drops the key → undefined.)
    eq(state.bodyOnload == null, true, '5 body onload shadowed by window.onload');
    // (6) `readystatechange` fires on both flips, in order.
    eq(state.rs, '["interactive","complete"]', '6 readystatechange fires on both flips in order');
    // (7) readyState reads "complete" after load.
    eq(state.readyState, 'complete', '7 readyState complete after load');

    console.error('[puppeteer-domcontentloaded-load-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-domcontentloaded-load-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
