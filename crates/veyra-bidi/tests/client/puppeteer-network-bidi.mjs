// Gate 1 (M59): Puppeteer over BiDi — network events.
// `page.on('request' | 'response' | 'requestfinished' |
// 'requestfailed')` from `network.beforeRequestSent` /
// `responseStarted` / `responseCompleted` / `fetchError`,
// `response.text()` / `response.buffer()` through
// `network.getData`, redirect chains, a 404 that loads, a
// refused host, `waitUntil: 'networkidle0'`, and `fromCache`
// on a second load.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-network-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

// Canonical 1x1 transparent PNG.
const PNG_1X1_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const pngBytes = Buffer.from(PNG_1X1_B64, 'base64');

const pageHtml =
  `<html><head><title>Net</title><link rel="stylesheet" href="/style.css">` +
  `<script src="/app.js"></script></head><body><p id="t">hi</p>` +
  `<img src="/img.png"></body></html>`;
const finalHtml = `<html><head><title>Final</title></head><body>final</body></html>`;
const cssBody = '#t{color:red}';
const jsBody = 'window.__app = 1;';

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-bidi] ${step} OK`);
};

async function main() {
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(pageHtml);
    } else if (url.pathname === '/style.css') {
      res.writeHead(200, {
        'content-type': 'text/css',
        'cache-control': 'max-age=60',
      });
      res.end(cssBody);
    } else if (url.pathname === '/app.js') {
      res.writeHead(200, {
        'content-type': 'text/javascript',
        'cache-control': 'max-age=60',
      });
      res.end(jsBody);
    } else if (url.pathname === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(pngBytes);
    } else if (url.pathname === '/redir') {
      res.writeHead(302, { location: '/final' });
      res.end();
    } else if (url.pathname === '/final') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(finalHtml);
    } else if (url.pathname === '/not-found') {
      res.writeHead(404, { 'content-type': 'text/html' });
      res.end('nope');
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

    // --- Step 1: requests for the document + 3 subresources.
    const requests = [];
    const responses = [];
    const finished = [];
    const failed = [];
    page.on('request', (req) => requests.push(req));
    page.on('response', (res) => responses.push(res));
    page.on('requestfinished', (req) => finished.push(req));
    page.on('requestfailed', (req) => failed.push(req));

    await page.goto(`${origin}/page`);
    eq(
      requests.map((r) => r.url()).sort(),
      [`${origin}/app.js`, `${origin}/img.png`, `${origin}/page`, `${origin}/style.css`].sort(),
      'step1-request-urls'
    );
    ok(
      requests.every((r) => r.method() === 'GET'),
      'step1-all-get',
      `methods: ${requests.map((r) => r.method())}`
    );
    ok(
      requests.every((r) => r.hasPostData() === false),
      'step1-no-post-data'
    );
    ok(
      requests.every((r) => r.canBeIntercepted() === false),
      'step1-not-blocked'
    );
    ok(
      requests.every((r) => {
        const t = r.timing();
        return t && typeof t.timeOrigin === 'number' && t.timeOrigin > 0;
      }),
      'step1-timing-timeorigin'
    );
    eq(finished.length, 4, 'step1-requestfinished-count');
    eq(failed.length, 0, 'step1-no-requestfailed');

    // --- Step 2: responses + getData (text + binary).
    eq(
      responses.map((r) => r.status()).sort(),
      [200, 200, 200, 200],
      'step2-all-200'
    );
    const docRes = responses.find((r) => r.url() === `${origin}/page`);
    ok(!!docRes, 'step2-doc-response-present');
    eq(await docRes.text(), pageHtml, 'step2-doc-text-via-getdata');
    const cssRes = responses.find((r) => r.url() === `${origin}/style.css`);
    eq(await cssRes.text(), cssBody, 'step2-css-text-via-getdata');
    const imgRes = responses.find((r) => r.url() === `${origin}/img.png`);
    const imgBuf = await imgRes.buffer();
    ok(
      imgBuf.length === pngBytes.length &&
        imgBuf[0] === 0x89 &&
        imgBuf[1] === 0x50 &&
        imgBuf[2] === 0x4e &&
        imgBuf[3] === 0x47,
      'step2-img-buffer-via-getdata',
      `length ${imgBuf.length}, head ${[...imgBuf.subarray(0, 4)]}`
    );
    eq(await docRes.request().response(), docRes, 'step2-request-response-roundtrip');

    // --- Step 3: redirect chain /redir -> /final.
    const redirReqs = [];
    page.on('request', (req) => {
      if (req.url().endsWith('/redir') || req.url().endsWith('/final')) redirReqs.push(req);
    });
    const redirRes = await page.goto(`${origin}/redir`);
    eq(redirRes.status(), 200, 'step3-final-status-200');
    ok(page.url().endsWith('/final'), 'step3-url-is-final', `url: ${page.url()}`);
    const finalReq = redirReqs.find((r) => r.url().endsWith('/final'));
    ok(!!finalReq, 'step3-final-request-present');
    const chain = finalReq.redirectChain();
    eq(chain.length, 1, 'step3-redirect-chain-length');
    const firstReq = chain[0];
    ok(firstReq.url().endsWith('/redir'), 'step3-redirect-source', `url: ${firstReq.url()}`);
    eq(firstReq.response().status(), 302, 'step3-hop-status-302');

    // --- Step 4: refused host -> requestfailed with the
    // engine's net::ERR_* text; goto rejects.
    const page2 = await browser.newPage();
    const failed2 = [];
    page2.on('requestfailed', (req) => failed2.push(req));
    let gotoErr = null;
    try {
      await page2.goto('http://127.0.0.1:1/', { timeout: 15000 });
    } catch (err) {
      gotoErr = err;
    }
    ok(!!gotoErr, 'step4-goto-rejects', 'goto unexpectedly succeeded');
    // The fetchError drains after the navigate reply; poll briefly.
    for (let i = 0; i < 50 && failed2.length === 0; i++) {
      await new Promise((r) => setTimeout(r, 100));
    }
    eq(failed2.length, 1, 'step4-one-requestfailed');
    ok(
      failed2[0].failure() &&
        failed2[0].failure().errorText.includes('net::ERR_CONNECTION_REFUSED'),
      'step4-err-text',
      `failure: ${JSON.stringify(failed2[0].failure())}`
    );
    await page2.close();

    // --- Step 5: 404 loads as a document, no requestfailed.
    const failedBefore = failed.length;
    const finishedBefore = finished.length;
    const res404 = await page.goto(`${origin}/not-found`);
    eq(res404.status(), 404, 'step5-404-status');
    eq(failed.length, failedBefore, 'step5-no-new-requestfailed');
    ok(finished.length > finishedBefore, 'step5-404-requestfinished');

    // --- Step 6: networkidle0 resolves (and really waits for
    // the 500ms idle window, not instantly).
    const t0 = Date.now();
    await page.goto(`${origin}/page`, { waitUntil: 'networkidle0' });
    const elapsed = Date.now() - t0;
    ok(elapsed >= 400, 'step6-networkidle-resolves', `elapsed ${elapsed}ms`);

    // --- Step 7: second load serves the cacheable subresources
    // from cache; the document is not cached.
    const secondResponses = [];
    page.on('response', (res) => secondResponses.push(res));
    await page.goto(`${origin}/page`);
    const css2 = secondResponses.find((r) => r.url() === `${origin}/style.css`);
    ok(!!css2, 'step7-css-response-present');
    eq(css2.fromCache(), true, 'step7-css-from-cache');
    const doc2 = secondResponses.find((r) => r.url() === `${origin}/page`);
    eq(doc2.fromCache(), false, 'step7-doc-not-from-cache');

    console.error('[puppeteer-network-bidi] ALL STEPS OK');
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
