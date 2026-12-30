// Gate 1 (M102): Playwright over CDP — `hashchange` dispatch.
//
// Fixture page with fragment links. The page script registers
// `hashchange` BOTH ways (`addEventListener` and
// `window.onhashchange`, M101) and logs every event to
// `localStorage['hc-log']` (traversals reload the document, so
// only localStorage survives — the M57 popstate pattern);
// `popstate` is logged to `localStorage['ps-log']` the same
// way. Assertions:
//   (1) fragment-only anchor click dispatches `hashchange` at
//       the window with `oldURL` / `newURL` = the full href
//       forms, through BOTH registration paths;
//   (2) a same-fragment click fires NOTHING;
//   (3) a click to a different fragment fires (old/new swap);
//   (4) removing the fragment (`#two` -> plain URL) fires;
//   (5) `pushState` / `replaceState` to a different fragment
//       fire NO `hashchange` (spec-negative);
//   (6) full navigations (`goto`) fire NO `hashchange`;
//   (7) traversal `back()` across same-fragment entries fires
//       `popstate` but NOT `hashchange`;
//   (8) traversal `back()` across fragment-differing entries
//       fires `hashchange` (and `popstate`).
//
// Usage: node cdp-hashchange.mjs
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

const shellHtml =
  '<!doctype html><html><head><title>Hash page</title></head><body>' +
  '<a href="#one" id="l-one">one</a> ' +
  '<a href="#two" id="l-two">two</a> ' +
  '<a href="/" id="l-plain">plain</a>' +
  '<script>' +
  "window.addEventListener('hashchange', function(e) {" +
  "  var rec = 'ae:' + e.oldURL + '|' + e.newURL;" +
  "  localStorage.setItem('hc-log', (localStorage.getItem('hc-log') || '') + rec + ';');" +
  '});' +
  'window.onhashchange = function(e) {' +
  "  var rec = 'on:' + e.oldURL + '|' + e.newURL;" +
  "  localStorage.setItem('hc-log', (localStorage.getItem('hc-log') || '') + rec + ';');" +
  '};' +
  "window.addEventListener('popstate', function(e) {" +
  "  localStorage.setItem('ps-log', (localStorage.getItem('ps-log') || '') + 'ps;');" +
  '});' +
  '</script></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(shellHtml);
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
  console.error(`[cdp-hashchange] ${step} OK`);
};
// Poll `fn` until it returns `expected`, or throw after
// `timeoutMs`. A traversal reloads the document: the driver's
// execution-context tracking can lag the new document, so the
// first evaluates may die with "Execution context was
// destroyed" — retry those, like the navigation itself.
const waitFor = async (page, fn, expected, step, timeoutMs = 15_000) => {
  const deadline = Date.now() + timeoutMs;
  let last;
  for (;;) {
    try {
      last = await page.evaluate(fn);
    } catch (e) {
      if (!String(e.message).includes('Execution context was destroyed')) throw e;
      last = undefined;
    }
    if (last === expected) {
      console.error(`[cdp-hashchange] ${step} OK`);
      return;
    }
    if (Date.now() > deadline) {
      fail(step, `timed out waiting for ${JSON.stringify(expected)}, last=${JSON.stringify(last)}`);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
};

// `history.back()` reloads the document: the evaluate that
// triggers it may die with "Execution context was destroyed"
// when the old context goes away before the driver reads the
// reply. That error is the traversal landing, not a failure —
// swallow exactly it; the next step's assertions prove the
// landing.
const evalNav = async (page, fn) => {
  try {
    await page.evaluate(fn);
  } catch (e) {
    if (!String(e.message).includes('Execution context was destroyed')) throw e;
  }
};

const hcLog = () => localStorage.getItem('hc-log') || '';
const psLog = () => localStorage.getItem('ps-log') || '';
// One `hashchange` = two records (ae + on), in registration
// order: the `addEventListener` handler was registered first.
const hcRec = (oldUrl, newUrl) =>
  `ae:${oldUrl}|${newUrl};on:${oldUrl}|${newUrl};`;

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });
    await waitFor(page, () => document.title, 'Hash page', '0 page loaded');
    eq(await page.evaluate(hcLog), '', '0 hc-log empty on load');
    eq(await page.evaluate(psLog), '', '0 ps-log empty on load');

    // (1) Fragment-only click fires, both registration paths.
    await page.evaluate(() => document.getElementById('l-one').click());
    await waitFor(
      page,
      hcLog,
      hcRec(`${base}/`, `${base}/#one`),
      '1 click #one fires (ae + on)',
    );
    eq(await page.evaluate(() => window.location.hash), '#one', '1 hash is #one');

    // (2) Same-fragment click fires NOTHING.
    await page.evaluate(() => document.getElementById('l-one').click());
    await new Promise((r) => setTimeout(r, 500));
    eq(
      await page.evaluate(hcLog),
      hcRec(`${base}/`, `${base}/#one`),
      '2 same-fragment click fires nothing',
    );

    // (3) Click to a different fragment fires (old/new swap).
    await page.evaluate(() => document.getElementById('l-two').click());
    await waitFor(
      page,
      hcLog,
      hcRec(`${base}/`, `${base}/#one`) + hcRec(`${base}/#one`, `${base}/#two`),
      '3 click #two fires',
    );

    // (4) Removing the fragment fires.
    await page.evaluate(() => document.getElementById('l-plain').click());
    await waitFor(
      page,
      hcLog,
      hcRec(`${base}/`, `${base}/#one`) +
        hcRec(`${base}/#one`, `${base}/#two`) +
        hcRec(`${base}/#two`, `${base}/`),
      '4 removing the fragment fires',
    );

    // (5) pushState / replaceState fire NO hashchange.
    const logAfter4 = await page.evaluate(hcLog);
    await page.evaluate(() => history.pushState(null, '', '#pushed'));
    eq(await page.evaluate(() => window.location.hash), '#pushed', '5 hash after pushState');
    await new Promise((r) => setTimeout(r, 500));
    eq(await page.evaluate(hcLog), logAfter4, '5 pushState fires no hashchange');
    await page.evaluate(() => history.replaceState(null, '', '#replaced'));
    eq(await page.evaluate(() => window.location.hash), '#replaced', '5 hash after replaceState');
    await new Promise((r) => setTimeout(r, 500));
    eq(await page.evaluate(hcLog), logAfter4, '5 replaceState fires no hashchange');
    // Length pin (relative): the fresh driver tab does NOT
    // start at length 1 — CDP starts at 2, BiDi at 1 — and
    // pushState above PUSHED an entry, so assert the delta,
    // not an absolute number.
    const lenAfterReplace = await page.evaluate(() => history.length);

    // (6) Full navigations fire NO hashchange (and push entries).
    await page.goto(`${base}/#trav1`, { timeout: 30_000 });
    await waitFor(page, () => document.title, 'Hash page', '6 goto #trav1 loaded');
    eq(await page.evaluate(() => history.length), lenAfterReplace + 1, '6 length +1 after goto #trav1');
    eq(await page.evaluate(hcLog), logAfter4, '6 goto fires no hashchange');
    await page.goto(`${base}/other#trav1`, { timeout: 30_000 });
    await waitFor(page, () => document.title, 'Hash page', '6 goto /other#trav1 loaded');
    eq(await page.evaluate(() => history.length), lenAfterReplace + 2, '6 length +2 after goto /other#trav1');
    eq(await page.evaluate(hcLog), logAfter4, '6 second goto fires no hashchange');

    // (7) Back across same-fragment entries: popstate, NO hashchange.
    await evalNav(page, () => history.back());
    await waitFor(page, psLog, 'ps;ps;ps;ps;', '7 popstate fired on same-fragment back');
    eq(await page.evaluate(() => window.location.href), `${base}/#trav1`, '7 landed on #trav1');
    eq(await page.evaluate(hcLog), logAfter4, '7 same-fragment back fires no hashchange');

    // (8) Back across fragment-differing entries: hashchange + popstate.
    await evalNav(page, () => history.back());
    await waitFor(
      page,
      hcLog,
      logAfter4 + hcRec(`${base}/#trav1`, `${base}/#replaced`),
      '8 back across fragment change fires',
    );
    eq(await page.evaluate(psLog), 'ps;'.repeat(5), '8 popstate fired on clicks and both backs');
    eq(
      await page.evaluate(() => window.location.href),
      `${base}/#replaced`,
      '8 landed on #replaced',
    );
    console.error('[cdp-hashchange] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-hashchange] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
