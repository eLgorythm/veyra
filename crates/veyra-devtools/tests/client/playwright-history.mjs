// Gate 1 (M52): Playwright over CDP — navigation history.
// `page.goBack()` / `page.goForward()` through the real
// Playwright driver (`_go` → `Page.getNavigationHistory` →
// `Page.navigateToHistoryEntry`), with the navigation
// lifecycle the driver's `waitForNavigation` waits for.
// The fixture serves four pages (A/B/C/D) from one server;
// each page carries a body marker, a title, and an inline
// script that sets a JS marker + a per-realm counter — the
// counter staying 1 after a traversal is the
// M181 bfcache proof (realm restored, script ran once).
//
// Usage: node playwright-history.mjs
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
  `document.getElementById('c').textContent = String(window.__n);</script>` +
  `</body></html>`;

const fixture = http.createServer((req, res) => {
  const marker = (req.url || '/').slice(1, 2).toUpperCase();
  if (!['A', 'B', 'C', 'D'].includes(marker)) {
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
  console.error(`[playwright-history] ${step} OK`);
};

let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);

  const ctx = await browser.newContext();
  const page = await ctx.newPage();

  const marker = () => page.evaluate(() => document.getElementById('m').textContent);
  const counter = () => page.evaluate(() => document.getElementById('c').textContent);
  const histLen = () => page.evaluate(() => history.length);

  // 1. goto A, B, C. NOTE on the counts: a fresh page's
  // history starts with TWO about:blank entries — the tab
  // creation loads blank (push #1) and Playwright's
  // `newPage()` calls `Target.createTarget` with url
  // `about:blank`, which the actor navigates to (push #2).
  // That is pre-existing createTarget behaviour (M21/M40
  // era), NOT an M52 artefact: navigating to the same URL
  // twice honestly records two entries. So the lengths are
  // 3/4/5, and the bottom of the stack is two blanks.
  await page.goto(`${origin}/a`);
  eq(await page.title(), 'Page A', '1 title A');
  eq(await marker(), 'A-js', '1 marker A');
  eq(await histLen(), 3, '1 history.length after A');
  await page.goto(`${origin}/b`);
  eq(await page.title(), 'Page B', '1 title B');
  eq(await histLen(), 4, '1 history.length after B');
  await page.goto(`${origin}/c`);
  eq(await page.title(), 'Page C', '1 title C');
  eq(await marker(), 'C-js', '1 marker C');
  eq(await histLen(), 5, '1 history.length after C');

  // 2. goBack() -> B: M181 bfcache restore — no document
  // request, so goBack returns null (Chrome bfcache parity);
  // the realm survives, counter stays 1 (script ran once).
  eq(await page.goBack(), null, '2 goBack to B is null (bfcache restore)');
  eq(await page.title(), 'Page B', '2 title B');
  eq(await marker(), 'B-js', '2 marker B');
  eq(await counter(), '1', '2 realm counter (ran once)');
  eq(await histLen(), 5, '2 history.length unchanged');

  // 3. goBack() -> A: parking C on the way back evicted A
  // (cap 2), so this is a stored traversal WITH a response.
  const backToA = await page.goBack();
  if (backToA === null) fail('3 goBack to A', 'goBack() returned null, expected a response (A evicted)');
  eq(await page.title(), 'Page A', '3 title A');
  eq(await marker(), 'A-js', '3 marker A');
  eq(await counter(), '1', '3 realm counter (ran once)');

  // 4. goBack() walks the two blanks, then at the first entry
  // -> null (not a throw). NOTE: a traversal TO a blank
  // returns null too — Chrome fires no document request for
  // about:blank, so there is no response to return — but the
  // navigation still lands (title '' proves it); only the
  // final null means "no entry in that direction".
  eq(await page.goBack(), null, '4 goBack to blank is null (no document request)');
  eq(await page.title(), '', '4 first blank title');
  eq(await page.goBack(), null, '4 goBack to blank 0 is null');
  eq(await page.title(), '', '4 second blank title');
  eq(await page.goBack(), null, '4 goBack at first entry is null');
  eq(await page.title(), '', '4 still on blank');

  // 5. goForward() -> blank, -> A, -> B, -> C, then null.
  eq(await page.goForward(), null, '5 goForward to blank is null (no document request)');
  eq(await page.title(), '', '5 forward blank title');
  eq(await page.goForward(), null, '5 goForward to A is null (bfcache restore)');
  eq(await page.title(), 'Page A', '5 title A');
  eq(await marker(), 'A-js', '5 marker A');
  eq(await page.goForward(), null, '5 goForward to B is null (bfcache restore)');
  eq(await page.title(), 'Page B', '5 title B');
  eq(await marker(), 'B-js', '5 marker B');
  const fwdToC = await page.goForward();
  if (fwdToC === null) fail('5 goForward to C', 'goForward() returned null, expected a response');
  eq(await page.title(), 'Page C', '5 title C');
  eq(await marker(), 'C-js', '5 marker C');
  eq(await counter(), '1', '5 fresh realm counter');
  eq(await page.goForward(), null, '5 goForward at last entry is null');

  // 6. goBack to B, then goto D -> forward history is GONE.
  await page.goBack();
  eq(await page.title(), 'Page B', '6 back to B');
  await page.goto(`${origin}/d`);
  eq(await page.title(), 'Page D', '6 title D');
  eq(await marker(), 'D-js', '6 marker D');
  eq(await histLen(), 5, '6 history.length unchanged after truncating goto');
  eq(await page.goForward(), null, '6 goForward after truncating goto is null');

  // 7. Back/forward preserves the JS marker per page (no
  // cross-page leakage — the fresh-TabJs proof, again from D).
  await page.goBack();
  eq(await page.title(), 'Page B', '7 back to B');
  eq(await marker(), 'B-js', '7 marker B, not D-js');
  eq(await counter(), '1', '7 realm counter (ran once)');
  await page.goForward();
  eq(await page.title(), 'Page D', '7 forward to D');
  eq(await marker(), 'D-js', '7 marker D, not B-js');

  // 8. reload() after a back still shows the back page
  // (reload replaces, does not push): back to B, reload,
  // forward to D still exists, second forward is null
  // (history length unchanged — no duplicate D pushed).
  await page.goBack();
  eq(await page.title(), 'Page B', '8 back to B');
  await page.reload();
  eq(await page.title(), 'Page B', '8 reload still shows B');
  eq(await marker(), 'B-js', '8 marker B after reload');
  eq(await histLen(), 5, '8 history.length unchanged by reload');
  eq(await page.goForward(), null, '8 goForward to D is null (bfcache restore)');
  eq(await page.title(), 'Page D', '8 forward to D after reload');
  eq(await page.goForward(), null, '8 second goForward is null');

  await ctx.close();
} finally {
  await browser?.close().catch(() => {});
  server.kill('SIGTERM');
  fixture.close();
}

console.log(JSON.stringify({ ok: true, steps: 8 }));
