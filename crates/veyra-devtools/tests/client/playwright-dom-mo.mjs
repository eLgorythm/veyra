// Gate 1 (M27): Playwright over CDP — DOM domain.
// connectOverCDP -> newPage -> goto(local fixture) ->
// page.$ / $$ / waitForSelector / locator.textContent /
// elementHandle.boundingBox().
//
// The selector parts ($, $$, waitForSelector, textContent) run
// through InjectedScript + Runtime (M21/M23/M24) and are
// expected to be green already at baseline. boundingBox() needs
// DOM.getBoxModel (M27) and is expected RED at baseline.
// GREEN here means the DOM domain unblocks element geometry.
// RED is acceptable ONLY if the error names a clearly-missing
// API: in that case the error is recorded as the next gap and
// M27 is still DONE (the DOM domain itself is proven by the
// Rust tests + Gate 2). NEVER present a red gate as passing,
// and NEVER expand M27 to chase the next API.
//
// Usage: node playwright-dom-mo.mjs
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

// #target is the first child of body (margin:0), so its border
// box is exactly (0,0,200,100) at any viewport. #late is added
// by script after 300ms. #hidden is display:none.
const fixtureHtml =
  '<!doctype html><title>Veyra DOM Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="target" style="width:200px;height:100px">Target text</div>' +
  '<ul><li>one</li><li>two</li><li>three</li></ul>' +
  '<div id="hidden" style="display:none">Hidden text</div>' +
  "<script>setTimeout(() => { const d = document.createElement('div'); d.id = 'late'; d.textContent = 'Late text'; document.body.appendChild(d); }, 300);</script>" +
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
  const title = await page.evaluate('document.title');
  if (title !== 'Veyra DOM Fixture') {
    fail('evaluate title', `expected "Veyra DOM Fixture", got ${JSON.stringify(title)}`);
  }

  // 1. page.$ + textContent (Runtime path).
  const target = await page.$('#target');
  if (!target) fail('$ #target', 'page.$ returned null');
  const text = await target.textContent();
  if (text !== 'Target text') {
    fail('textContent', `expected "Target text", got ${JSON.stringify(text)}`);
  }
  console.error('[playwright-dom-mo] $ + textContent OK');

  // 2. page.$$ count.
  const items = await page.$$('li');
  if (items.length !== 3) {
    fail('$$ li', `expected 3, got ${items.length}`);
  }
  console.error('[playwright-dom-mo] $$ count OK');

  // 3. waitForSelector for a late-appearing element.
  const late = await page.waitForSelector('#late', { timeout: 5000 });
  if (!late) fail('waitForSelector #late', 'not found within 5s');
  const lateText = await late.textContent();
  if (lateText !== 'Late text') {
    fail('waitForSelector text', `expected "Late text", got ${JSON.stringify(lateText)}`);
  }
  console.error('[playwright-dom-mo] waitForSelector OK');

  // 4. locator.textContent.
  const locText = await page.locator('#target').textContent();
  if (locText !== 'Target text') {
    fail('locator textContent', `expected "Target text", got ${JSON.stringify(locText)}`);
  }
  console.error('[playwright-dom-mo] locator textContent OK');

  // 5. boundingBox (needs DOM.getBoxModel — the M27 part).
  const box = await target.boundingBox();
  if (!box) fail('boundingBox', 'expected a box, got null');
  if (!approx(box.x, 0) || !approx(box.y, 0) || !approx(box.width, 200) || !approx(box.height, 100)) {
    fail('boundingBox', `expected {x:0, y:0, width:200, height:100} (±1px), got ${JSON.stringify(box)}`);
  }
  console.error(`[playwright-dom-mo] boundingBox OK: ${JSON.stringify(box)}`);

  // 6. display:none element -> boundingBox null.
  const hidden = await page.$('#hidden');
  if (!hidden) fail('$ #hidden', 'page.$ returned null for #hidden');
  const hiddenBox = await hidden.boundingBox();
  if (hiddenBox !== null) {
    fail('hidden boundingBox', `expected null, got ${JSON.stringify(hiddenBox)}`);
  }
  console.error('[playwright-dom-mo] hidden boundingBox null OK');

  await browser.close();
  console.log(JSON.stringify({ ok: true, text, liCount: items.length, lateText, box, hiddenBox }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
