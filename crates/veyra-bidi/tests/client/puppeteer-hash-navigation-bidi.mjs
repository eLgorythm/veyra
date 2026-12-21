// Gate 1 (M100): Puppeteer over BiDi — hash navigation in
// the real React TodoMVC bundle (the M99 stall app). The same
// assertions as Gate 1 (cdp-hash-navigation.mjs), driven over
// BiDi.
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
// Step (2) needs care — see the same long comment in the CDP
// twin (cdp-hash-navigation.mjs): the footer links are plain
// `<a>` tags and the Router subscribes ONLY to `popstate`, so
// a raw `history.pushState` alone correctly fires NO event
// and a plain-anchor click cannot update the app in any
// browser. The gate drives the Router's OWN push semantics:
// raw `pushState` (the URL change) + a synthetic `popstate`
// dispatch (the exact event the Router subscribes to).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-hash-navigation-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');
const bundleBytes = fs.readFileSync(
  path.resolve(scriptDir, 'fixtures', 'react-todomvc.bundle.js'),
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

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-hash-navigation-bidi] ${step} OK`);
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
      console.error(`[puppeteer-hash-navigation-bidi] ${step} OK`);
      return;
    }
    if (Date.now() > deadline) {
      fail(step, `timed out waiting for ${JSON.stringify(expected)}, last=${JSON.stringify(last)}`);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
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

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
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
    // The Router's push notification, simulated faithfully:
    // its `popstate` listener re-reads the live hash.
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
    console.error('[puppeteer-hash-navigation-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-hash-navigation-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
