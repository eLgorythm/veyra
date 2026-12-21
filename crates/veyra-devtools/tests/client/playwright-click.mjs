// Gate 1 (M37): Playwright over CDP — full click.
// connectOverCDP -> newPage -> goto(local fixture) ->
// locator.click() + page.mouse.click() + dblclick() +
// inner-span click (bubbling) + hover() + disabled/hidden
// must throw.
//
// The point: the whole actionability path runs through
// Veyra — `checkElementStates(["visible","enabled","stable",
// "non-inert"])` (which needs the M37 trio
// `getComputedStyle` + `document.defaultView` +
// `checkVisibility`), `DOM.scrollIntoViewIfNeeded`,
// `_clickablePoint` (`DOM.getContentQuads`),
// `setupHitTargetInterceptor` (which needs the M37
// `elementFromPoint` / `elementsFromPoint` hit-test), then
// `Input.dispatchMouseEvent` move/press/release.
//
// Usage: node playwright-click.mjs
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
// `display:block` is explicit: Veyra's UA sheet has no rule
// for `button`, so a bare button is `display: inline` and
// ignores width/height (a pre-existing UA gap, recorded in
// CLICK_EVALUATION.md §6 — the click path itself does not
// depend on it, the driver clicks the real rect either way).
// #inner is a span inside it. #btnDisabled is disabled.
// #hiddenBtn is display:none.
const fixtureHtml =
  '<!doctype html><title>Veyra Click Fixture</title>' +
  '<body style="margin:0">' +
  '<button id="btn" style="display:block;width:200px;height:100px"><span id="inner">Click me</span></button>' +
  '<button id="btnDisabled" disabled>Disabled</button>' +
  '<button id="hiddenBtn" style="display:none">Hidden</button>' +
  '<div id="out"></div><div id="count">0</div><div id="dbl"></div><div id="hover"></div>' +
  '<script>' +
  'let n = 0;' +
  "const btn = document.getElementById('btn');" +
  "btn.addEventListener('click', () => { n += 1; document.getElementById('count').textContent = String(n); document.getElementById('out').textContent = 'clicked'; });" +
  "btn.addEventListener('dblclick', () => { document.getElementById('dbl').textContent = 'double-clicked'; });" +
  "btn.addEventListener('mousemove', () => { document.getElementById('hover').textContent = 'hovered'; });" +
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

const text = async (page, id) =>
  page.evaluate((sel) => document.querySelector(sel).textContent, `#${id}`);

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });

  // 1. locator.click(): the full actionability path.
  await page.locator('#btn').click({ timeout: 10_000 });
  if ((await text(page, 'out')) !== 'clicked' || (await text(page, 'count')) !== '1') {
    fail('locator.click', `expected out=clicked count=1, got out=${await text(page, 'out')} count=${await text(page, 'count')}`);
  }
  console.error('[playwright-click] locator.click OK: count=1');

  // 2. page.mouse.click() at the centre of #btn (direct Input
  // path — no locator, no interceptor).
  const centre = await page.evaluate(() => {
    const r = document.getElementById('btn').getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
  });
  await page.mouse.click(centre.x, centre.y, { timeout: 10_000 });
  if ((await text(page, 'count')) !== '2') {
    fail('mouse.click', `expected count=2, got ${await text(page, 'count')}`);
  }
  console.error(`[playwright-click] mouse.click OK: centre=${JSON.stringify(centre)} count=2`);

  // 3. dblclick(): two clicks (count 2 -> 4) + a dblclick event.
  await page.locator('#btn').dblclick({ timeout: 10_000 });
  if ((await text(page, 'count')) !== '4' || (await text(page, 'dbl')) !== 'double-clicked') {
    fail('dblclick', `expected count=4 dbl=double-clicked, got count=${await text(page, 'count')} dbl=${await text(page, 'dbl')}`);
  }
  console.error('[playwright-click] dblclick OK: count=4');

  // 4. Click the inner span: the event dispatches on the
  // deepest target and bubbles to #btn.
  await page.locator('#inner').click({ timeout: 10_000 });
  if ((await text(page, 'count')) !== '5') {
    fail('inner.click', `expected count=5, got ${await text(page, 'count')}`);
  }
  console.error('[playwright-click] inner.click OK: count=5');

  // 5. hover(): a mousemove reaches #btn.
  await page.locator('#btn').hover({ timeout: 10_000 });
  if ((await text(page, 'hover')) !== 'hovered') {
    fail('hover', `expected hover=hovered, got ${await text(page, 'hover')}`);
  }
  console.error('[playwright-click] hover OK');

  // 6. A disabled button must throw "not enabled".
  let threw = null;
  try {
    await page.locator('#btnDisabled').click({ timeout: 2000 });
  } catch (e) {
    threw = e;
  }
  if (!threw || !String(threw.message).includes('not enabled')) {
    fail('disabled.click', `expected a "not enabled" throw, got ${threw ? String(threw.message) : 'no throw'}`);
  }
  console.error('[playwright-click] disabled.click throws "not enabled" OK');

  // 7. A display:none button must throw "not visible" — this
  // is the proof the §2 trio works: display:none is detected
  // ONLY because defaultView + checkVisibility exist.
  threw = null;
  try {
    await page.locator('#hiddenBtn').click({ timeout: 2000 });
  } catch (e) {
    threw = e;
  }
  if (!threw || !String(threw.message).includes('not visible')) {
    fail('hidden.click', `expected a "not visible" throw, got ${threw ? String(threw.message) : 'no throw'}`);
  }
  console.error('[playwright-click] hidden.click throws "not visible" OK');

  const finalCount = await text(page, 'count');
  await browser.close();
  console.log(JSON.stringify({ ok: true, count: finalCount }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
