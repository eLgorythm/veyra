// Gate 1 (M41): Playwright over CDP — runtime JS per tab.
// connectOverCDP -> default-context page A + hasTouch-context
// page B -> goto(local fixture, one route per marker) ->
// prove the M40 cross-tab leak is gone:
//   1. `window.__marker` reads 'tab-A' on A and 'tab-B' on B
//      (pre-M41 the evaluate ran in the last-navigated tab's
//      runtime, so A read 'tab-B').
//   2. `navigator.maxTouchPoints` is 0 on the default page
//      and 1 on the hasTouch page (per-tab emulation).
//   3. `locator('#btn').click()` on A after B navigated
//      increments ONLY A's counter.
//   4. A's `setInterval` keeps firing while B is the
//      last-touched tab (background-tab timers tick).
//   5. `page.touchscreen.tap()` on B leaves A's clicks at 1.
//
// Usage: node playwright-multitab.mjs
// Exit code 0 = the whole flow passed. Note: Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down (the server
// is not owned by the client); the script kills the server
// child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// #btn is the first child of body (margin:0), 200x100.
// `display:block` is explicit (the M37 UA-sheet note:
// a bare button is `display: inline` and ignores
// width/height). The interval counter proves background-tab
// timers keep running.
const markerPage = (marker) =>
  '<!doctype html><title>Marker ' + marker + '</title>' +
  '<body style="margin:0">' +
  `<button id="btn" style="display:block;width:200px;height:100px">${marker}</button>` +
  '<script>' +
  `window.__marker = '${marker}'; window.__clicks = 0; window.__n = 0;` +
  'setInterval(() => { window.__n += 1; }, 50);' +
  "document.getElementById('btn').addEventListener('click', () => window.__clicks++);" +
  '</script>' +
  '</body>';

const fixture = http.createServer((req, res) => {
  const page = req.url === '/b' ? markerPage('tab-B') : markerPage('tab-A');
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(page);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}`;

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
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

const fail = (step, message) => {
  console.error(`FAIL ${step}: ${message}\nserver stdout: ${serverOut}\nserver stderr=${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const defaultCtx = browser.contexts()[0] ?? (await browser.newContext());
  const pageA = await defaultCtx.newPage();
  await pageA.goto(`${fixtureUrl}/a`, { timeout: 10_000 });
  const ctxB = await browser.newContext({ hasTouch: true });
  const pageB = await ctxB.newPage();
  await pageB.goto(`${fixtureUrl}/b`, { timeout: 10_000 });

  // 1. Markers are per tab.
  const markerA = await pageA.evaluate(() => window.__marker);
  const markerB = await pageB.evaluate(() => window.__marker);
  if (markerA !== 'tab-A' || markerB !== 'tab-B') {
    fail('markers', `expected A='tab-A' B='tab-B', got A=${markerA} B=${markerB}`);
  }
  console.error('[playwright-multitab] markers OK: A=tab-A B=tab-B');

  // 2. maxTouchPoints is per tab: 0 on the default page,
  // 1 on the hasTouch page.
  const mtpA = await pageA.evaluate(() => navigator.maxTouchPoints);
  const mtpB = await pageB.evaluate(() => navigator.maxTouchPoints);
  if (mtpA !== 0 || mtpB !== 1) {
    fail('maxTouchPoints', `expected A=0 B=1, got A=${mtpA} B=${mtpB}`);
  }
  console.error('[playwright-multitab] maxTouchPoints OK: A=0 B=1');

  // 3. Click on A after B navigated: only A's counter moves.
  await pageA.locator('#btn').click({ timeout: 10_000 });
  const clicksA = await pageA.evaluate(() => window.__clicks);
  const clicksB = await pageB.evaluate(() => window.__clicks);
  if (clicksA !== 1 || clicksB !== 0) {
    fail('click-isolation', `expected A=1 B=0, got A=${clicksA} B=${clicksB}`);
  }
  console.error('[playwright-multitab] click isolation OK: A=1 B=0');

  // 4. A's interval keeps firing while B is the
  // last-touched tab: read A's counter, wait with only B
  // touched in between, read again — it must have grown.
  const n1 = await pageA.evaluate(() => window.__n);
  await pageB.waitForTimeout(300);
  const n2 = await pageA.evaluate(() => window.__n);
  if (!(n2 > n1)) {
    fail('background-timer', `expected A's __n to grow while B is active, got ${n1} -> ${n2}`);
  }
  console.error(`[playwright-multitab] background timer OK: A __n ${n1} -> ${n2}`);

  // 5. Tap on B leaves A's clicks at 1 and moves only B's.
  await pageB.touchscreen.tap(100, 50);
  const clicksA2 = await pageA.evaluate(() => window.__clicks);
  const clicksB2 = await pageB.evaluate(() => window.__clicks);
  if (clicksA2 !== 1 || clicksB2 !== 1) {
    fail('tap-isolation', `expected A=1 B=1, got A=${clicksA2} B=${clicksB2}`);
  }
  console.error('[playwright-multitab] tap isolation OK: A=1 B=1');

  // 6. Markers still per tab at the end.
  const markerA2 = await pageA.evaluate(() => window.__marker);
  const markerB2 = await pageB.evaluate(() => window.__marker);
  if (markerA2 !== 'tab-A' || markerB2 !== 'tab-B') {
    fail('markers-end', `expected A='tab-A' B='tab-B', got A=${markerA2} B=${markerB2}`);
  }

  await browser.close();
  console.log(JSON.stringify({ ok: true, markerA, markerB, clicksA: clicksA2, clicksB: clicksB2, n1, n2 }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
