// Gate 1 (M40): Playwright over CDP — touch.
// connectOverCDP -> newPage -> goto(local fixture) ->
// page.touchscreen.tap() + locator.tap() + disabled/hidden
// must throw + touch emulation via a CDP session +
// preventDefault suppresses the compatibility click +
// locator.dispatchEvent('touchstart') (the injected
// TouchEvent constructor path).
//
// The point: the whole tap path runs through Veyra —
// `checkElementStates(["visible","enabled","stable",
// "non-inert"])` (the M37 trio), `DOM.scrollIntoViewIfNeeded`,
// `_clickablePoint` (`DOM.getContentQuads`),
// `setupHitTargetInterceptor` (M37 `elementFromPoint` /
// `elementsFromPoint`), then `Input.dispatchTouchEvent`
// touchStart (touchPoints of ONLY `{x, y}`) + touchEnd
// (EMPTY touchPoints), the engine's active-touch tracking,
// and the compatibility mouse sequence (mousemove ->
// mousedown -> mouseup -> click) when neither end is
// cancelled.
//
// DEVIATION from plan §5 step 5 (recorded in
// TOUCH_EVALUATION.md §3): the plan assumed
// `browser.newContext({ hasTouch: true })` "just works" —
// it does not. The driver gates `page.touchscreen.tap` on
// the context OPTIONS (`browserContext._options.hasTouch`,
// coreBundle.js), not on the live emulation state, so a
// CDP-session `Emulation.setTouchEmulationEnabled` cannot
// substitute; and `newContext` itself calls
// `Target.createBrowserContext`, which Veyra did not arm.
// M40 therefore added a MINIMAL `Target.createBrowserContext`
// (+ `disposeBrowserContext`, context-tagged
// `Target.createTarget`): the id is real and targets are
// tagged and routed by it, but contexts share the engine —
// NO cookie/storage isolation (recorded deviation; full
// isolation stays the `browser.createUserContext`
// milestone). The gate below uses the real hasTouch
// context, exactly as the plan's step 5 intended.
//
// Usage: node playwright-touch.mjs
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
// width/height). #btnPrevent cancels its own touchstart.
// #btnDisabled is disabled. #hiddenBtn is display:none.
const fixtureHtml =
  '<!doctype html><title>Veyra Touch Fixture</title>' +
  '<body style="margin:0">' +
  '<button id="btn" style="display:block;width:200px;height:100px">Tap me</button>' +
  '<button id="btnPrevent" style="display:block;width:200px;height:100px">No click</button>' +
  '<button id="btnDisabled" disabled>Disabled</button>' +
  '<button id="hiddenBtn" style="display:none">Hidden</button>' +
  '<script>' +
  'window.__ts = 0; window.__te = 0; window.__clicks = 0; window.__last = null;' +
  "const btn = document.getElementById('btn');" +
  "btn.addEventListener('touchstart', (e) => { window.__ts += 1; window.__last = { x: e.touches[0].clientX, y: e.touches[0].clientY, id: e.touches[0].identifier }; });" +
  "btn.addEventListener('touchend', () => { window.__te += 1; });" +
  "btn.addEventListener('click', () => { window.__clicks += 1; });" +
  "const prevent = document.getElementById('btnPrevent');" +
  "prevent.addEventListener('touchstart', (e) => { e.preventDefault(); window.__ts += 1; });" +
  "prevent.addEventListener('touchend', () => { window.__te += 1; });" +
  "prevent.addEventListener('click', () => { window.__clicks += 1; });" +
  '</script>' +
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

const counters = async (page) =>
  page.evaluate(() => ({ ts: window.__ts, te: window.__te, clicks: window.__clicks, last: window.__last }));

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  // A real hasTouch context: the driver calls
  // `Target.createBrowserContext`, then runs its init
  // (including `Emulation.setTouchEmulationEnabled`) on the
  // new page. Without `hasTouch: true` here,
  // `page.touchscreen.tap` throws before sending anything
  // (the driver checks the context options).
  const context = await browser.newContext({ hasTouch: true });
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });

  // 1. page.touchscreen.tap() at the centre of #btn: one
  // touchstart + one touchend + one compatibility click,
  // with the tapped coords and id 0.
  await page.touchscreen.tap(100, 50);
  let c = await counters(page);
  if (c.ts !== 1 || c.te !== 1 || c.clicks !== 1) {
    fail('touchscreen.tap', `expected ts=1 te=1 clicks=1, got ${JSON.stringify(c)}`);
  }
  if (!c.last || c.last.x !== 100 || c.last.y !== 50 || c.last.id !== 0) {
    fail('touchscreen.tap', `expected last=(100,50)#0, got ${JSON.stringify(c.last)}`);
  }
  console.error('[playwright-touch] touchscreen.tap OK: ts=1 te=1 clicks=1 last=(100,50)#0');

  // 2. locator.tap(): the full actionability path, same
  // counters rising again.
  await page.locator('#btn').tap({ timeout: 10_000 });
  c = await counters(page);
  if (c.ts !== 2 || c.te !== 2 || c.clicks !== 2) {
    fail('locator.tap', `expected ts=2 te=2 clicks=2, got ${JSON.stringify(c)}`);
  }
  console.error('[playwright-touch] locator.tap OK: ts=2 te=2 clicks=2');

  // 3. A disabled button must throw "not enabled".
  let threw = null;
  try {
    await page.locator('#btnDisabled').tap({ timeout: 2000 });
  } catch (e) {
    threw = e;
  }
  if (!threw || !String(threw.message).includes('not enabled')) {
    fail('disabled.tap', `expected a "not enabled" throw, got ${threw ? String(threw.message) : 'no throw'}`);
  }
  console.error('[playwright-touch] disabled.tap throws "not enabled" OK');

  // 4. A display:none button must throw "not visible".
  threw = null;
  try {
    await page.locator('#hiddenBtn').tap({ timeout: 2000 });
  } catch (e) {
    threw = e;
  }
  if (!threw || !String(threw.message).includes('not visible')) {
    fail('hidden.tap', `expected a "not visible" throw, got ${threw ? String(threw.message) : 'no throw'}`);
  }
  console.error('[playwright-touch] hidden.tap throws "not visible" OK');

  // 5. The hasTouch context init ran
  // `Emulation.setTouchEmulationEnabled`, so the page reads
  // `navigator.maxTouchPoints === 1` — and a tap still works
  // on it.
  const maxTouchPoints = await page.evaluate(() => navigator.maxTouchPoints);
  if (maxTouchPoints !== 1) {
    fail('emulation', `expected maxTouchPoints=1 on the hasTouch page, got ${maxTouchPoints}`);
  }
  await page.touchscreen.tap(100, 50);
  c = await counters(page);
  if (c.ts !== 3 || c.te !== 3 || c.clicks !== 3) {
    fail('emulation.tap', `expected ts=3 te=3 clicks=3 after enable, got ${JSON.stringify(c)}`);
  }
  console.error('[playwright-touch] emulation OK: maxTouchPoints=1, tap works');

  // 6. A button whose touchstart calls preventDefault gets
  // touchstart + touchend but NO compatibility click.
  const before = await counters(page);
  await page.locator('#btnPrevent').tap({ timeout: 10_000 });
  c = await counters(page);
  if (c.ts !== before.ts + 1 || c.te !== before.te + 1) {
    fail('prevent.tap', `expected ts/te to rise by 1, got before=${JSON.stringify(before)} after=${JSON.stringify(c)}`);
  }
  if (c.clicks !== before.clicks) {
    fail('prevent.tap', `expected clicks to stay at ${before.clicks}, got ${c.clicks}`);
  }
  console.error('[playwright-touch] preventDefault suppresses the click OK');

  // 7. locator.dispatchEvent('touchstart') — the injected
  // script builds `new TouchEvent('touchstart', eventInit)`
  // (the `document.createTouch` branch does not exist in
  // Veyra, so it goes through the `Touch` constructor).
  const tsBefore = (await counters(page)).ts;
  await page.locator('#btn').dispatchEvent('touchstart');
  c = await counters(page);
  if (c.ts !== tsBefore + 1) {
    fail('dispatchEvent', `expected ts=${tsBefore + 1}, got ${JSON.stringify(c)}`);
  }
  console.error('[playwright-touch] dispatchEvent touchstart OK');

  await browser.close();
  console.log(JSON.stringify({ ok: true, ...c }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
