// Gate 1 (M100): Puppeteer over BiDi — `window.location`
// surface + fragment plumbing. The same assertions as Gate 1
// (cdp-location.mjs), driven over BiDi.
//
// Assertions:
//   (1) on a fragment URL, all 9 Location getters read the
//       parsed document URL; (2) `document.location ===
//       window.location`; (3) `URL.prototype.hash` reads the
//       fragment; (4) no-fragment / empty-fragment navigations;
//   (5) pushState/replaceState update the getters; pushState
//       #a/#b + back/forward land on the right hash.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-location-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Location Fixture</title>' +
  '</head><body style="margin:0"><div id="m">loc</div></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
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
  console.error(`[puppeteer-location-bidi] ${step} OK`);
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

// After a traversal the driver's execution-context tracking
// can lag the new document: the first evaluates may die with
// "Execution context was destroyed" until the new context
// registers. Poll until the hash reads the expected value.
const waitHash = async (page, expected, step, timeoutMs = 15_000) => {
  const deadline = Date.now() + timeoutMs;
  let last;
  for (;;) {
    try {
      last = await page.evaluate(() => window.location.hash);
    } catch (e) {
      if (!String(e.message).includes('Execution context was destroyed')) throw e;
      last = undefined;
    }
    if (last === expected) {
      console.error(`[puppeteer-location-bidi] ${step} OK`);
      return;
    }
    if (Date.now() > deadline) {
      fail(step, `timed out waiting for hash ${JSON.stringify(expected)}, last=${JSON.stringify(last)}`);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
};

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    // (1) Fragment URL: all 9 getters.
    await page.goto(`${base}/some/path?x=1#frag`, { timeout: 30_000 });
    eq(await page.evaluate(() => window.location.href), `${base}/some/path?x=1#frag`, '1 href');
    eq(await page.evaluate(() => window.location.hash), '#frag', '1 hash');
    eq(await page.evaluate(() => window.location.pathname), '/some/path', '1 pathname');
    eq(await page.evaluate(() => window.location.search), '?x=1', '1 search');
    eq(await page.evaluate(() => window.location.protocol), 'http:', '1 protocol');
    eq(await page.evaluate(() => window.location.host), `127.0.0.1:${port}`, '1 host');
    eq(await page.evaluate(() => window.location.hostname), '127.0.0.1', '1 hostname');
    eq(await page.evaluate(() => window.location.port), String(port), '1 port');
    eq(await page.evaluate(() => window.location.origin), base, '1 origin');
    // (2) Spec identity.
    eq(
      await page.evaluate(() => document.location === window.location),
      true,
      '2 document.location === window.location',
    );
    eq(await page.evaluate(() => typeof document.location), 'object', '2 typeof document.location');
    // (3) URL.prototype.hash.
    eq(
      await page.evaluate(() => new URL('http://example.com/a/b?q=2#h').hash),
      '#h',
      '3 URL hash with fragment',
    );
    eq(
      await page.evaluate(() => new URL('http://example.com/a').hash),
      '',
      '3 URL hash without fragment',
    );
    eq(
      await page.evaluate(() => new URL('http://example.com/a#').hash),
      '',
      '3 URL hash bare trailing #',
    );
    // (4) No-fragment / empty-fragment navigations.
    await page.goto(`${base}/plain`, { timeout: 30_000 });
    eq(await page.evaluate(() => window.location.hash), '', '4 hash on plain URL');
    eq(await page.evaluate(() => window.location.href.includes('#')), false, '4 href has no #');
    await page.goto(`${base}/empty#`, { timeout: 30_000 });
    eq(await page.evaluate(() => window.location.hash), '', '4 hash on empty fragment');
    eq(await page.evaluate(() => window.location.href.endsWith('#')), true, '4 href keeps trailing #');
    // (5) pushState / replaceState / traversal.
    await page.evaluate(() => history.pushState(null, '', '/other?y=2#new'));
    eq(await page.evaluate(() => window.location.hash), '#new', '5 hash after pushState');
    eq(await page.evaluate(() => window.location.pathname), '/other', '5 pathname after pushState');
    eq(await page.evaluate(() => window.location.search), '?y=2', '5 search after pushState');
    await page.evaluate(() => history.replaceState(null, '', '#repl'));
    eq(await page.evaluate(() => window.location.hash), '#repl', '5 hash after replaceState');
    eq(await page.evaluate(() => window.location.pathname), '/other', '5 pathname after replaceState');
    await page.evaluate(() => history.pushState(null, '', '#a'));
    await page.evaluate(() => history.pushState(null, '', '#b'));
    eq(await page.evaluate(() => window.location.hash), '#b', '5 hash after pushState #b');
    await evalNav(page, () => history.back());
    await waitHash(page, '#a', '5 hash after back');
    await evalNav(page, () => history.forward());
    await waitHash(page, '#b', '5 hash after forward');
    console.error('[puppeteer-location-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-location-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
