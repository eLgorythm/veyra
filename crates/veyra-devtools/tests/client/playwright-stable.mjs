// Gate 1 (M35): Playwright over CDP — actionability stability.
// connectOverCDP -> newPage -> goto(local fixture) ->
// handle.waitForElementState('stable') + getBoundingClientRect +
// requestAnimationFrame + performance.now().
//
// `waitForElementState('stable')` is the point: the driver awaits
// `_checkElementIsStable` inside ONE `Runtime.callFunctionOn`
// (`awaitPromise: true`), and the stability promise resolves only
// when a `requestAnimationFrame` callback fires — so this gate
// fails (timeout) without the M35 tick-pump in
// `await_promise_value`. It is NOT a full click: a click needs
// the Input domain + `Element.closest` (M36 candidate).
//
// Usage: node playwright-stable.mjs
// Exit code 0 = the whole flow passed. Note: Playwright's
// `browser.close()` on a connectOverCDP browser only disconnects
// — it does NOT shut the server down (the server is not owned by
// the client); the script kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// #target is the first child of body (margin:0), so its border
// box is exactly (0,0,200,100) at any viewport. #hidden is
// display:none.
const fixtureHtml =
  '<!doctype html><title>Veyra Stable Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="target" style="width:200px;height:100px">Target text</div>' +
  '<div id="hidden" style="display:none">Hidden text</div>' +
  '</body>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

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

const approx = (a, b) => Math.abs(a - b) <= 1;

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });

  const target = await page.$('#target');
  if (!target) fail('$ #target', 'page.$ returned null');

  // 1. waitForElementState('stable') must RESOLVE, not time out.
  // (Without the M35 tick-pump this hangs until the timeout:
  // the stability promise needs two rAF fires inside one
  // callFunctionOn, and no tick runs during a command.)
  await target.waitForElementState('stable', { timeout: 10_000 });
  console.error('[playwright-stable] waitForElementState(stable) OK');

  // 2. getBoundingClientRect() via evaluate: the border box.
  // NOTE: pass a REAL function, not a string: Playwright only calls
  // the value when `isFunction` is true, and a string arrow function
  // would evaluate to an uncalled function object.
  const rect = await page.evaluate(() =>
    document.getElementById('target').getBoundingClientRect(),
  );
  if (
    !rect ||
    !approx(rect.x, 0) ||
    !approx(rect.y, 0) ||
    !approx(rect.width, 200) ||
    !approx(rect.height, 100)
  ) {
    fail(
      'getBoundingClientRect',
      `expected {x:0, y:0, width:200, height:100} (±1px), got ${JSON.stringify(rect)}`,
    );
  }
  console.error(`[playwright-stable] getBoundingClientRect OK: ${JSON.stringify(rect)}`);

  // 3. requestAnimationFrame promise resolves with a numeric
  // timestamp.
  const ts = await page.evaluate(
    () => new Promise((res) => requestAnimationFrame(res)),
  );
  if (typeof ts !== 'number') {
    fail('requestAnimationFrame', `expected a numeric timestamp, got ${JSON.stringify(ts)}`);
  }
  console.error(`[playwright-stable] requestAnimationFrame OK: ts=${ts}`);

  // 4. performance.now() increases across reads.
  const now1 = await page.evaluate(() => performance.now());
  await new Promise((r) => setTimeout(r, 100));
  const now2 = await page.evaluate(() => performance.now());
  if (typeof now1 !== 'number' || typeof now2 !== 'number' || !(now2 > now1)) {
    fail('performance.now', `expected an increase, got now1=${now1} now2=${now2}`);
  }
  console.error(`[playwright-stable] performance.now OK: ${now1} -> ${now2}`);

  await browser.close();
  console.log(JSON.stringify({ ok: true, rect, ts, now1, now2 }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
