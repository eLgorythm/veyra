// Gate 1 (M62): Puppeteer over BiDi — cache control.
//
// `page.setCacheEnabled(false)` drives BiDi
// `network.setCacheBehavior {contexts: [page], cacheBehavior:
// "bypass"}` (bidi/Page.js:560 — the CDP
// `Network.setCacheDisabled` send below it only runs when a
// CDP connection exists, which a pure-BiDi connect has not).
// The fixture server COUNTS hits per URL, so the ground truth
// is the hit count, not the event flag; `fromCache` on the
// `responseCompleted`-derived Puppeteer response is asserted
// alongside it.
//
// Steps: (1) control — navigate doc+css+js+img twice, cache
// enabled: second load serves subresources from cache (hit
// counts flat for css/js/img, `fromCache: true`; the document
// has no freshness lifetime and is re-fetched every time);
// (2) `page.setCacheEnabled(false)` → navigate again: every
// subresource re-fetched (hit count +1 each, `fromCache:
// false`); (3) `page.setCacheEnabled(true)` → navigate again:
// cached again (hit counts flat, `fromCache: true`);
// (4) per-target independence — page 1 bypassed, a second
// page in the same (default) context still cache-enabled:
// page 2 loads from the shared context cache while page 1
// re-fetches every time.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-network-cache-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const pngA = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64'
);

const pageHtml =
  `<html><head><title>Net</title><link rel="stylesheet" href="/style.css">` +
  `<script src="/app.js"></script></head><body><p id="t">hi</p>` +
  `<img src="/img.png"></body></html>`;
const cssBody = '#t{color:red}';
const jsBody = 'window.__app = 1;';

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-cache-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-cache-bidi] ${step} OK`);
};

async function main() {
  const hits = { '/page': 0, '/style.css': 0, '/app.js': 0, '/img.png': 0 };
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const p = url.pathname;
    if (p in hits) hits[p]++;
    if (p === '/page') {
      // No freshness lifetime: the document is re-fetched
      // on every navigation (M59 step 7: doc fromCache false).
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(pageHtml);
    } else if (p === '/style.css') {
      res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'max-age=60' });
      res.end(cssBody);
    } else if (p === '/app.js') {
      res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'max-age=60' });
      res.end(jsBody);
    } else if (p === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'max-age=60' });
      res.end(pngA);
    } else {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('unknown route');
    }
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${fixture.address().port}`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = '';
  server.stderr.on('data', (chunk) => {
    serverOut += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const text = chunk.toString();
      const match = text.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverOut}`));
    });
  });

  let browser;
  try {
    browser = await puppeteer.connect({
      browserWSEndpoint: wsUrl,
      protocol: 'webDriverBiDi',
    });
    const page = await browser.newPage();

    const responses = [];
    page.on('response', (res) => responses.push(res));
    const tColor = async () =>
      page.evaluate(() => getComputedStyle(document.querySelector('#t')).getPropertyValue('color'));
    // Responses of ONE navigation: slice since the mark.
    // `goto` resolves at 'load', so the subresource
    // responses have arrived by then (M59 Gate 1 pattern).
    const navResponses = async (pg, url, sink) => {
      const mark = sink.length;
      await pg.goto(url);
      return sink.slice(mark);
    };
    const respFor = (list, url) => list.find((r) => r.url() === url);
    const subFromCache = (list) => {
      const out = {};
      for (const p of ['/style.css', '/app.js', '/img.png']) {
        const r = respFor(list, `${origin}${p}`);
        ok(!!r, `resp-present-${p}`, `responses: ${list.map((x) => x.url())}`);
        out[p] = r.fromCache();
      }
      return out;
    };

    // --- Step 1: control — two loads, cache enabled.
    await navResponses(page, `${origin}/page`, responses);
    eq(hits, { '/page': 1, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'step1-first-load-hits');
    const load2 = await navResponses(page, `${origin}/page`, responses);
    eq(hits, { '/page': 2, '/style.css': 1, '/app.js': 1, '/img.png': 1 }, 'step1-second-load-hits-flat');
    eq(
      subFromCache(load2),
      { '/style.css': true, '/app.js': true, '/img.png': true },
      'step1-second-load-from-cache'
    );
    eq(respFor(load2, `${origin}/page`).fromCache(), false, 'step1-doc-not-from-cache');
    eq(await tColor(), '#ff0000', 'step1-css-applied');
    eq(await page.evaluate(() => window.__app), 1, 'step1-script-ran');

    // --- Step 2: setCacheEnabled(false) → every subresource
    // re-fetched.
    await page.setCacheEnabled(false);
    const load3 = await navResponses(page, `${origin}/page`, responses);
    eq(hits, { '/page': 3, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'step2-bypass-load-hits-rise');
    eq(
      subFromCache(load3),
      { '/style.css': false, '/app.js': false, '/img.png': false },
      'step2-bypass-load-not-from-cache'
    );
    eq(await tColor(), '#ff0000', 'step2-css-applied');
    eq(await page.evaluate(() => window.__app), 1, 'step2-script-ran');

    // --- Step 3: setCacheEnabled(true) → cached again.
    await page.setCacheEnabled(true);
    const load4 = await navResponses(page, `${origin}/page`, responses);
    eq(hits, { '/page': 4, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'step3-enabled-load-hits-flat');
    eq(
      subFromCache(load4),
      { '/style.css': true, '/app.js': true, '/img.png': true },
      'step3-enabled-load-from-cache'
    );

    // --- Step 4: per-target independence. Page 1 bypassed,
    // page 2 (same default context, cache enabled) loads from
    // the shared context cache while page 1 re-fetches.
    await page.setCacheEnabled(false);
    const page2 = await browser.newPage();
    const responses2 = [];
    page2.on('response', (res) => responses2.push(res));
    const load2a = await navResponses(page2, `${origin}/page`, responses2);
    eq(hits, { '/page': 5, '/style.css': 2, '/app.js': 2, '/img.png': 2 }, 'step4-page2-first-load-hits-flat');
    eq(
      subFromCache(load2a),
      { '/style.css': true, '/app.js': true, '/img.png': true },
      'step4-page2-from-cache'
    );
    const load1b = await navResponses(page, `${origin}/page`, responses);
    eq(hits, { '/page': 6, '/style.css': 3, '/app.js': 3, '/img.png': 3 }, 'step4-page1-bypass-hits-rise');
    eq(
      subFromCache(load1b),
      { '/style.css': false, '/app.js': false, '/img.png': false },
      'step4-page1-bypass-not-from-cache'
    );
    const load2b = await navResponses(page2, `${origin}/page`, responses2);
    eq(hits, { '/page': 7, '/style.css': 3, '/app.js': 3, '/img.png': 3 }, 'step4-page2-second-load-hits-flat');
    eq(
      subFromCache(load2b),
      { '/style.css': true, '/app.js': true, '/img.png': true },
      'step4-page2-still-from-cache'
    );
    // Restore: page 1 back to enabled, one last cached load.
    await page.setCacheEnabled(true);
    const load1c = await navResponses(page, `${origin}/page`, responses);
    eq(hits, { '/page': 8, '/style.css': 3, '/app.js': 3, '/img.png': 3 }, 'step4-page1-restored-hits-flat');
    eq(
      subFromCache(load1c),
      { '/style.css': true, '/app.js': true, '/img.png': true },
      'step4-page1-restored-from-cache'
    );

    console.error('[puppeteer-network-cache-bidi] ALL STEPS OK');
  } finally {
    if (browser) {
      try {
        await browser.close();
      } catch {
        // Already gone.
      }
    }
    server.kill();
    fixture.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
