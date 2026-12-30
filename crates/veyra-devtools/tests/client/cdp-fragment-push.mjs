// Gate 1 (M104): Playwright over CDP — fragment-only anchor
// clicks PUSH a history entry.
//
// Fixture page with four fragment links. The page script
// registers `hashchange` BOTH ways (`addEventListener` and
// `window.onhashchange`, M101) and logs every event to
// `localStorage['hc-log']` (traversals reload the document, so
// only localStorage survives — the M57 popstate pattern);
// `popstate` is logged to `localStorage['ps-log']` the same
// way. `window.__loads` counts document loads (1 per fresh
// load) to prove fragment clicks do not refetch. Assertions:
//   (1) load, record `history.length` baseline (relative —
//       the fresh driver tab does NOT start at length 1:
//       CDP starts at 2, BiDi at 1);
//   (2) click `#a` → length +1, `page.url()` ends `#a`,
//       `location.href` ends `#a`, `history.state` unchanged,
//       hashchange logged (old no-fragment, new `#a`), load
//       counter still 1 (no refetch), NO popstate;
//   (3) click `#b`, `#c` → length +3 total;
//   (4) click `#c` again (same fragment) → length unchanged,
//       no new hashchange;
//   (5) `history.back()` → URL `#b`, popstate + hashchange
//       logged (old `#c`, new `#b`);
//   (6) `history.back()` → `#a`; `history.forward()` → `#b`;
//   (7) `history.back()` → `#a`; click `#d` → forward entries
//       dropped (length = baseline + 2: base, `#a`, `#d`);
//       `forward()` is a no-op; two more `back()`s land on
//       the base (no fragment);
//   (8) `history.state` still the replaceState value after
//       every step.
//
// Plan §3.2 step 7 note: the plan's two clauses disagree —
// "back() twice → base" then "length = baseline + 2: base,
// `#a`, `#d`". Back-twice-from-`#b` + click would give
// [base, `#d`] = baseline + 1. This script implements the
// explicit entry-list reading (one back to `#a`, then click
// `#d` → baseline + 2) and separately verifies the
// back-twice-to-base walk from `#d`.
//
// Usage: node cdp-fragment-push.mjs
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
  '<!doctype html><html><head><title>Fragment push page</title></head><body>' +
  '<a href="#a" id="l-a">a</a> ' +
  '<a href="#b" id="l-b">b</a> ' +
  '<a href="#c" id="l-c">c</a> ' +
  '<a href="#d" id="l-d">d</a>' +
  '<script>' +
  'window.__loads = (window.__loads || 0) + 1;' +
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
  console.error(`[cdp-fragment-push] ${step} OK`);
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
      console.error(`[cdp-fragment-push] ${step} OK`);
      return;
    }
    if (Date.now() > deadline) {
      fail(step, `timed out waiting for ${JSON.stringify(expected)}, last=${JSON.stringify(last)}`);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
};

// `history.back()` / `forward()` reload the document: the
// evaluate that triggers it may die with "Execution context
// was destroyed" when the old context goes away before the
// driver reads the reply. That error is the traversal landing,
// not a failure — swallow exactly it; the next step's
// assertions prove the landing.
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
    await waitFor(page, () => document.title, 'Fragment push page', '0 page loaded');
    eq(await page.evaluate(hcLog), '', '0 hc-log empty on load');
    eq(await page.evaluate(psLog), '', '0 ps-log empty on load');
    eq(await page.evaluate(() => window.__loads), 1, '0 one load');
    // `history.state` via replaceState (no push): the value
    // the fragment pushes must carry.
    await page.evaluate(() => history.replaceState({ tag: 'keep' }, ''));
    eq(
      await page.evaluate(() => JSON.stringify(history.state)),
      '{"tag":"keep"}',
      '0 state set',
    );
    const baseLen = await page.evaluate(() => history.length);

    // (2) Click `#a` pushes: length +1, URL moves, state
    // kept, hashchange fires, NO popstate, NO refetch.
    await page.evaluate(() => document.getElementById('l-a').click());
    await waitFor(
      page,
      hcLog,
      hcRec(`${base}/`, `${base}/#a`),
      '2 click #a fires hashchange',
    );
    eq(await page.evaluate(() => history.length), baseLen + 1, '2 length +1');
    eq(page.url(), `${base}/#a`, '2 page.url() ends #a');
    eq(await page.evaluate(() => window.location.href), `${base}/#a`, '2 location.href ends #a');
    eq(
      await page.evaluate(() => JSON.stringify(history.state)),
      '{"tag":"keep"}',
      '2 state kept',
    );
    eq(await page.evaluate(() => window.__loads), 1, '2 no refetch');
    eq(await page.evaluate(psLog), 'ps;', '2 popstate fires on fragment nav (M268)');

    // (3) Click `#b`, `#c` → length +3 total.
    await page.evaluate(() => document.getElementById('l-b').click());
    await waitFor(
      page,
      hcLog,
      hcRec(`${base}/`, `${base}/#a`) + hcRec(`${base}/#a`, `${base}/#b`),
      '3 click #b fires',
    );
    eq(await page.evaluate(() => history.length), baseLen + 2, '3 length +2');
    await page.evaluate(() => document.getElementById('l-c').click());
    await waitFor(
      page,
      hcLog,
      hcRec(`${base}/`, `${base}/#a`) +
        hcRec(`${base}/#a`, `${base}/#b`) +
        hcRec(`${base}/#b`, `${base}/#c`),
      '3 click #c fires',
    );
    eq(await page.evaluate(() => history.length), baseLen + 3, '3 length +3');
    eq(page.url(), `${base}/#c`, '3 page.url() ends #c');
    eq(
      await page.evaluate(() => JSON.stringify(history.state)),
      '{"tag":"keep"}',
      '3 state kept',
    );

    // (4) Same-fragment click pushes nothing, fires nothing.
    const logAfter3 = await page.evaluate(hcLog);
    await page.evaluate(() => document.getElementById('l-c').click());
    await new Promise((r) => setTimeout(r, 500));
    eq(await page.evaluate(() => history.length), baseLen + 3, '4 same-fragment length unchanged');
    eq(await page.evaluate(hcLog), logAfter3, '4 same-fragment fires nothing');

    // (5) Back → `#b`: popstate + hashchange (old `#c`, new `#b`).
    await evalNav(page, () => history.back());
    await waitFor(page, psLog, 'ps;ps;ps;ps;', '5 popstate fired on back');
    await waitFor(
      page,
      hcLog,
      logAfter3 + hcRec(`${base}/#c`, `${base}/#b`),
      '5 back fires hashchange #c -> #b',
    );
    eq(await page.evaluate(() => window.location.href), `${base}/#b`, '5 landed on #b');
    eq(page.url(), `${base}/#b`, '5 page.url() is #b');
    eq(await page.evaluate(() => history.length), baseLen + 3, '5 length unchanged by traversal');
    eq(
      await page.evaluate(() => JSON.stringify(history.state)),
      '{"tag":"keep"}',
      '5 state kept',
    );

    // (6) Back → `#a`; forward → `#b`.
    await evalNav(page, () => history.back());
    await waitFor(page, () => window.location.href, `${base}/#a`, '6 back landed on #a');
    await evalNav(page, () => history.forward());
    await waitFor(page, () => window.location.href, `${base}/#b`, '6 forward landed on #b');
    eq(await page.evaluate(psLog), 'ps;ps;ps;ps;ps;ps;', '6 six popstates so far');

    // (7) Back → `#a`; click `#d` → forward entries (`#b`,
    // `#c`) dropped: [base, `#a`, `#d`], length baseline + 2.
    const logAfter6 = await page.evaluate(hcLog);
    await evalNav(page, () => history.back());
    await waitFor(page, () => window.location.href, `${base}/#a`, '7 back landed on #a');
    await page.evaluate(() => document.getElementById('l-d').click());
    await waitFor(
      page,
      hcLog,
      logAfter6 +
        hcRec(`${base}/#b`, `${base}/#a`) +
        hcRec(`${base}/#a`, `${base}/#d`),
      '7 click #d fires hashchange',
    );
    eq(await page.evaluate(() => history.length), baseLen + 2, '7 length baseline + 2');
    eq(page.url(), `${base}/#d`, '7 page.url() ends #d');
    eq(
      await page.evaluate(() => JSON.stringify(history.state)),
      '{"tag":"keep"}',
      '7 state kept',
    );
    // `forward()` is a no-op now (forward entries dropped).
    await evalNav(page, () => history.forward());
    await new Promise((r) => setTimeout(r, 500));
    eq(await page.evaluate(() => window.location.href), `${base}/#d`, '7 forward is a no-op');
    // Two more backs walk `#d` → `#a` → base (no fragment).
    await evalNav(page, () => history.back());
    await waitFor(page, () => window.location.href, `${base}/#a`, '7 back landed on #a again');
    await evalNav(page, () => history.back());
    await waitFor(page, () => window.location.href, `${base}/`, '7 back landed on base');
    eq(page.url(), `${base}/`, '7 page.url() is base');
    eq(await page.evaluate(psLog), 'ps;'.repeat(10), '7 ten popstates total');
    eq(
      await page.evaluate(() => JSON.stringify(history.state)),
      '{"tag":"keep"}',
      '8 state kept at the end',
    );
    console.error('[cdp-fragment-push] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-fragment-push] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
