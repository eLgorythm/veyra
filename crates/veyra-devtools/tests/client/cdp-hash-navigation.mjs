// Gate 1 (M100): Playwright over CDP — hash navigation in
// the real React TodoMVC bundle (the M99 stall app).
//
// The bundle's Router is a hash history: the route is
// `window.location.hash`, and the footer filter links
// (`#/`, `#/active`, `#/completed`) carry class `selected`
// for the active route. The footer renders even with zero
// todos (just `hidden`), so the filter links are readable
// without seeding any todo.
//
// Assertions:
//   (1) load with `#/active` → the app MOUNTS (h1 "todos")
//       and the Active filter is selected;
//   (2) in-app Router push to `#/completed` → the Completed
//       filter is selected, `location.hash` is `#/completed`;
//   (3) `history.back()` → Active selected, hash `#/active`
//       (popstate + traversal path);
//   (4) `history.forward()` → Completed selected, hash
//       `#/completed`.
//
// Step (2) needs care. The footer links are PLAIN `<a>` tags
// (not Router `<Link>`s) and the app's Router (`history` v5
// hash history, v5Compat) subscribes ONLY to `popstate` —
// there is no `hashchange` listener anywhere in the bundle
// (exactly one `hashchange` string: React DOM's event-priority
// table). So a plain-anchor click changes the URL but cannot
// update the app in ANY browser (hashchange fires, popstate
// does not), and a RAW `history.pushState` alone correctly
// fires NO event either (spec) — the first draft of this
// script asserted the filter would flip on raw pushState and
// failed at step 2 on both drivers, which is the spec-correct
// outcome, not an engine bug. The Router's OWN `push` notifies
// its listener directly (v5Compat); the driver cannot reach
// the Router's history object, so the gate simulates that
// notification faithfully: raw `pushState` (the URL change,
// M100 plumbing) + a synthetic `popstate` dispatch (the exact
// event the Router subscribes to — its listener re-reads the
// live `window.location.hash`). The rendered result is
// identical to a real Router push (the app only reads
// `location.pathname`). The script also asserts the negative:
// after pushState alone the filter does NOT flip.

//
// Usage: node cdp-hash-navigation.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import fs from 'node:fs';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const bundleBytes = fs.readFileSync(
  new URL('./fixtures/react-todomvc.bundle.js', import.meta.url),
);

const shellHtml =
  '<!doctype html><html><head><title>TodoMVC</title></head>' +
  '<body><section class="todoapp" id="root"></section>' +
  '<script src="/app.bundle.js"></script></body></html>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/app.bundle.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(bundleBytes);
    return;
  }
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
  console.error(`[cdp-hash-navigation] ${step} OK`);
};
// Poll `fn` (a page function) until it returns `expected`,
// or throw after `timeoutMs`. React renders on a scheduler
// slice after pushState/click/traversal, so the selected
// filter flips asynchronously.
const waitFor = async (page, fn, expected, step, timeoutMs = 15_000) => {
  const deadline = Date.now() + timeoutMs;
  let last;
  for (;;) {
    // A traversal reloads the document: the driver's
    // execution-context tracking can lag the new document, so
    // the first evaluates may die with "Execution context was
    // destroyed" — retry those, like the navigation itself.
    try {
      last = await page.evaluate(fn);
    } catch (e) {
      if (!String(e.message).includes('Execution context was destroyed')) throw e;
      last = undefined;
    }
    if (last === expected) {
      console.error(`[cdp-hash-navigation] ${step} OK`);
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
// driver reads the reply. That error is the traversal
// landing, not a failure — swallow exactly it; the next
// step's assertions prove the landing.
const evalNav = async (page, fn) => {
  try {
    await page.evaluate(fn);
  } catch (e) {
    if (!String(e.message).includes('Execution context was destroyed')) throw e;
  }
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    // (1) Load with #/active: mount + Active selected.
    await page.goto(`${base}/#/active`, { timeout: 30_000 });
    await waitFor(
      page,
      () => document.querySelector('h1')?.textContent ?? null,
      'todos',
      '1 mount (h1 todos)',
    );
    await waitFor(
      page,
      () =>
        document.querySelector('.filters a[href="#/active"]')?.className ?? null,
      'selected',
      '1 Active filter selected',
    );
    // (2) In-app Router push to #/completed: raw pushState
    // (the URL change) + the Router's notification channel.
    await page.evaluate(() => history.pushState(null, '', '#/completed'));
    eq(await page.evaluate(() => window.location.hash), '#/completed', '2 hash after pushState');
    // Spec negative: pushState fires no event, so the filter
    // must NOT flip yet (prove no over-firing).
    await new Promise((r) => setTimeout(r, 500));
    eq(
      await page.evaluate(
        () => document.querySelector('.filters a[href="#/completed"]')?.className ?? null,
      ),
      '',
      '2 filter stays Active after pushState alone',
    );
    // The Router's push notification, simulated faithfully
    // (see the header comment): its `popstate` listener
    // re-reads the live hash.
    // NOTE: `PopStateEvent` has no JS constructor in Veyra
    // yet (follow-up) — a plain `Event('popstate')` is enough
    // here: the Router's listener ignores the event object and
    // re-reads the live hash.
    await page.evaluate(() => window.dispatchEvent(new Event('popstate')));
    await waitFor(
      page,
      () =>
        document.querySelector('.filters a[href="#/completed"]')?.className ?? null,
      'selected',
      '2 Completed filter selected after Router push',
    );
    // (3) Back → Active (popstate + traversal path).
    await evalNav(page, () => history.back());
    await waitFor(
      page,
      () =>
        document.querySelector('.filters a[href="#/active"]')?.className ?? null,
      'selected',
      '3 Active filter selected after back',
    );
    eq(await page.evaluate(() => window.location.hash), '#/active', '3 hash after back');
    // (4) Forward → Completed.
    await evalNav(page, () => history.forward());
    await waitFor(
      page,
      () =>
        document.querySelector('.filters a[href="#/completed"]')?.className ?? null,
      'selected',
      '4 Completed filter selected after forward',
    );
    eq(await page.evaluate(() => window.location.hash), '#/completed', '4 hash after forward');
    console.error('[cdp-hash-navigation] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-hash-navigation] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
