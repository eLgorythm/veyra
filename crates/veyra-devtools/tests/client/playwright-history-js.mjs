// Gate 1 (M57): Playwright over CDP — the JS history API.
// `history.state` / `back()` / `forward()` / `go()` /
// `pushState` / `replaceState` / `scrollRestoration` /
// `popstate` (`addEventListener` + `window.onpopstate`),
// with the deferred drain (each `evaluate` that calls a
// history method returns only after the traversal it queued
// has landed — the popstate already fired).
//
// The fixture serves pages A/B/C; each page logs every
// `popstate` twice: into `window.__pop` (this document only
// — the fresh-`TabJs` rebuild resets it) and appended to
// `localStorage['pop-log']` (survives traversals, so a
// two-step traversal's two events are visible in order).
//
// Usage: node playwright-history-js.mjs
// Exit 0 = all assertions passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/release/veyra',
  import.meta.url,
).pathname;

const pageHtml = (marker) =>
  `<html><head><title>Page ${marker}</title></head><body>` +
  `<div id="m">${marker}</div><div id="c">0</div>` +
  `<script>window.__n = (window.__n || 0) + 1;` +
  `document.getElementById('m').textContent = '${marker}-js';` +
  `document.getElementById('c').textContent = String(window.__n);` +
  `window.__pop = [];` +
  `window.addEventListener('popstate', function(e) {` +
  `  window.__pop.push(JSON.stringify(e.state));` +
  `  var log = localStorage.getItem('pop-log') || '';` +
  `  localStorage.setItem('pop-log', log + JSON.stringify(e.state) + ';');` +
  `});</script>` +
  `</body></html>`;

const fixture = http.createServer((req, res) => {
  const marker = (req.url || '/').slice(1, 2).toUpperCase();
  if (!['A', 'B', 'C'].includes(marker)) {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('<html><body>not found</body></html>');
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml(marker));
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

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

const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-history-js] ${step} OK`);
};

let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);

  const ctx = await browser.newContext();
  const page = await ctx.newPage();

  const marker = () => page.evaluate(() => document.getElementById('m').textContent);
  const histLen = () => page.evaluate(() => history.length);
  const stateP = () => page.evaluate(() => (history.state === null ? null : history.state.p));
  const popLog = () => page.evaluate(() => localStorage.getItem('pop-log'));
  const popJson = () => page.evaluate(() => JSON.stringify(window.__pop));

  // 1. length/state/types: a fresh page's history starts with
  // TWO about:blank entries (M52 note), so goto A is length 3.
  await page.goto(`${origin}/a`);
  eq(await page.title(), 'Page A', '1 title A');
  eq(await marker(), 'A-js', '1 marker A');
  eq(await histLen(), 3, '1 history.length after A');
  eq(await page.evaluate(() => history.state), null, '1 state is null');
  eq(await page.evaluate(() => typeof history.back), 'function', '1 typeof back');
  eq(await page.evaluate(() => typeof history.forward), 'function', '1 typeof forward');
  eq(await page.evaluate(() => typeof history.go), 'function', '1 typeof go');
  eq(await page.evaluate(() => typeof history.pushState), 'function', '1 typeof pushState');
  eq(await page.evaluate(() => typeof history.replaceState), 'function', '1 typeof replaceState');
  eq(await page.evaluate(() => history.scrollRestoration), 'auto', '1 scrollRestoration auto');

  // 2. pushState: new entry, state round-trips, URL changes.
  await page.evaluate(() => history.pushState({ p: 'A1', n: 1 }, '', '/a1'));
  eq(await histLen(), 4, '2 length after pushState');
  eq(await stateP(), 'A1', '2 state.p after pushState');
  eq(await page.evaluate(() => history.state.n), 1, '2 state.n after pushState');
  eq(await page.evaluate(() => location.href.endsWith('/a1')), true, '2 href ends /a1');

  // 3. replaceState: same position, replaced state + URL.
  await page.evaluate(() => history.replaceState({ p: 'A2' }, '', '/a2'));
  eq(await histLen(), 4, '3 length after replaceState');
  eq(await stateP(), 'A2', '3 state.p after replaceState');
  eq(await page.evaluate(() => location.href.endsWith('/a2')), true, '3 href ends /a2');

  // 4. back() via JS: lands on A, state null, popstate fired
  // with the null state. A JS-triggered traversal is a real
  // navigation: Playwright only learns about it from the
  // lifecycle burst AFTER the evaluate reply, and a title()
  // sent immediately races it (requestWillBeSent invalidates
  // any in-flight evaluate, so _title() falls back to
  // "Loading <url>"). Real scripts wait for the navigation —
  // the same pattern real Chrome needs — so wait for the URL
  // the traversal lands on before reading page state.
  await page.evaluate(() => history.back());
  await page.waitForURL('**/a');
  eq(await page.title(), 'Page A', '4 title A after back');
  eq(await marker(), 'A-js', '4 marker A after back');
  eq(await stateP(), null, '4 state null after back');
  eq(await popJson(), '["null"]', '4 popstate logged null');

  // 5. go(-2) walks to the first blank, go(2) returns to A.
  // The blank landing emits no navigation events (M52: local
  // schemes get no document triplet), so nothing can
  // invalidate the immediate title read there. go(2) lands on
  // a real document, so wait for its URL.
  await page.evaluate(() => history.go(-2));
  eq(await page.title(), '', '5 title blank after go(-2)');
  await page.evaluate(() => history.go(2));
  await page.waitForURL('**/a');
  eq(await page.title(), 'Page A', '5 title A after go(2)');
  eq(await stateP(), null, '5 state null after go(2)');
  // M181: A restored from bfcache — the same realm logged
  // BOTH popstates (back, then go(2) return).
  eq(await popJson(), '["null","null"]', '5 popstate logged null x2 (bfcache realm)');

  // 6. go(0) reloads the current entry (no push, no popstate),
  // and the forward entry survives: forward() lands on A2
  // with its state and its popstate. A reload does not change
  // the URL, so waitForURL cannot wait for it — start the
  // navigation waiter BEFORE the evaluate instead.
  await Promise.all([
    page.waitForNavigation(),
    page.evaluate(() => history.go(0)),
  ]);
  eq(await page.title(), 'Page A', '6 title A after go(0)');
  eq(await histLen(), 4, '6 length unchanged by go(0)');
  eq(await popJson(), '[]', '6 no popstate on reload');
  await page.evaluate(() => history.forward());
  await page.waitForURL('**/a2');
  eq(await page.title(), 'Page A', '6 title A after forward');
  eq(await stateP(), 'A2', '6 state.p A2 after forward');
  eq(await popJson(), '["{\\"p\\":\\"A2\\"}"]', '6 popstate logged A2');

  // 7. No-ops at the end: forward() and go(99) change nothing
  // and fire no popstate.
  await page.evaluate(() => history.forward());
  eq(await page.title(), 'Page A', '7 title unchanged by no-op forward');
  eq(await popJson(), '["{\\"p\\":\\"A2\\"}"]', '7 no popstate on no-op forward');
  await page.evaluate(() => history.go(99));
  eq(await page.title(), 'Page A', '7 title unchanged by go(99)');
  eq(await popJson(), '["{\\"p\\":\\"A2\\"}"]', '7 no popstate on go(99)');

  // 8. Two back() calls in ONE evaluate traverse twice, in
  // order: B -> A2 (state A2) then A2 -> A (state null).
  await page.goto(`${origin}/b`);
  eq(await histLen(), 5, '8 length after goto B');
  await page.evaluate(() => localStorage.removeItem('pop-log'));
  await page.evaluate(() => {
    history.back();
    history.back();
  });
  // Two traversals: B -> A2 (/a2) then A2 -> A (/a). Wait for
  // the FINAL url — waitForNavigation would resolve after the
  // first load and race the second traversal's burst.
  await page.waitForURL('**/a');
  eq(await page.title(), 'Page A', '8 title A after two back()');
  eq(await stateP(), null, '8 state null after two back()');
  eq(await popLog(), '{"p":"A2"};null;', '8 pop-log order A2 then null');
  eq(await popJson(), '["null"]', '8 final document saw only its own popstate');

  // 9. Cross-origin pushState throws a SecurityError TypeError.
  const thrown = await page.evaluate(() => {
    try {
      history.pushState({}, '', 'http://example.com/x');
      return 'no-throw';
    } catch (e) {
      return `${e.name}:${e.message}`;
    }
  });
  if (!thrown.includes('SecurityError')) {
    fail('9 cross-origin pushState', `expected a SecurityError, got ${JSON.stringify(thrown)}`);
  }
  console.error('[playwright-history-js] 9 cross-origin pushState throws OK');

  // 10. State survives a real navigation + a CDP goBack:
  // pushState on B, goto C, page.goBack() lands on the pushed
  // entry with its state (the CDP path injects it from the
  // engine-owned state vector).
  await page.goto(`${origin}/b`);
  await page.evaluate(() => history.pushState({ p: 'B1' }, '', '/b1'));
  await page.goto(`${origin}/c`);
  eq(await page.title(), 'Page C', '10 title C');
  eq(await page.goBack(), null, '10 goBack to B1 is null (bfcache restore)');
  eq(await page.title(), 'Page B', '10 title B after CDP goBack');
  eq(await stateP(), 'B1', '10 state.p B1 after CDP goBack');
  eq(await page.evaluate(() => location.href.endsWith('/b1')), true, '10 href ends /b1');

  // 11. window.onpopstate: assignment fires (after the
  // addEventListener handler), assigning null clears it.
  await page.evaluate(() => {
    window.onpopstate = (e) => {
      window.__pop.push(`on:${JSON.stringify(e.state)}`);
    };
  });
  eq(await page.evaluate(() => window.onpopstate !== null), true, '11 onpopstate assigned');
  await page.evaluate(() => window.dispatchEvent(new Event('popstate')));
  eq(await page.evaluate(() => window.__pop.length), 3, '11 both handlers fired');
  eq(await page.evaluate(() => window.__pop[2]), 'on:undefined', '11 onpopstate fired second');
  await page.evaluate(() => {
    window.onpopstate = null;
  });
  eq(await page.evaluate(() => window.onpopstate), null, '11 onpopstate cleared');
  await page.evaluate(() => window.dispatchEvent(new Event('popstate')));
  eq(await page.evaluate(() => window.__pop.length), 4, '11 only addEventListener fired');

  await ctx.close();
} finally {
  await browser?.close().catch(() => {});
  server.kill('SIGTERM');
  fixture.close();
}

console.log(JSON.stringify({ ok: true, steps: 11 }));
