// Gate 1 (M60): Puppeteer over BiDi — network interception.
//
// `page.setRequestInterception(true)` + `page.on('request')`
// with `request.continue()` / `request.respond()` /
// `request.abort()` — the real driver API in
// puppeteer-core 25.16.0. (The plan's `page.route()` /
// `page.unroute()` do NOT exist in 25.16.0 — deviation (a) in
// the eval: the wire behaviour is identical, only the
// driver-side surface differs.)
//
// Steps: (1) control load without interception; (2) fulfill
// the CSS; (3) continue the image with a url override;
// (4) continue the document with a header override (fixture
// echoes it); (5) abort the script; (6) the duplicate-event
// invariant — `page.on('request')` fires EXACTLY once per
// resource with interception armed; (7)
// `setRequestInterception(false)` restores normal loading;
// (8) `response.text()` still works on a continued request
// (M59 `getData` path).
//
// One handler dispatches on a `mode` variable — a handler
// registered by `page.on` stays registered, so per-step
// handlers would stack and double-decide requests.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-network-intercept-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

// Two DIFFERENT 1x1 PNGs (A = transparent, B = red). The gate
// asserts byte equality with B, never the colour — only that
// the bytes differ.
const PNG_A_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const PNG_B_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
const pngA = Buffer.from(PNG_A_B64, 'base64');
const pngB = Buffer.from(PNG_B_B64, 'base64');
if (pngA.equals(pngB)) {
  throw new Error('fixture PNGs A and B are identical — fix the base64');
}

const pageHtml =
  `<html><head><title>Net</title><link rel="stylesheet" href="/style.css">` +
  `<script src="/app.js"></script></head><body><p id="t">hi</p>` +
  `<img src="/img.png"></body></html>`;
const cssBody = '#t{color:red}';
const altCssBody = '#t{color:blue}';
const fulfilledCssBody = 'body{background:#123456}';
const jsBody = 'window.__app = 1;';

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-intercept-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-intercept-bidi] ${step} OK`);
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
    } else if (url.pathname === '/alt.css') {
      res.writeHead(200, { 'content-type': 'text/css' });
      res.end(altCssBody);
    } else if (url.pathname === '/app.js') {
      res.writeHead(200, {
        'content-type': 'text/javascript',
        'cache-control': 'max-age=60',
      });
      res.end(jsBody);
    } else if (url.pathname === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(pngA);
    } else if (url.pathname === '/img-b.png') {
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(pngB);
    } else if (url.pathname === '/echo-header') {
      // Echoes the overridden header back as the document
      // body (served as HTML so the navigation loads).
      const value = req.headers['x-test'] || 'none';
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(value);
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

    const requests = [];
    const responses = [];
    const finished = [];
    const failed = [];
    page.on('request', (req) => requests.push(req));
    page.on('response', (res) => responses.push(res));
    page.on('requestfinished', (req) => finished.push(req));
    page.on('requestfailed', (req) => failed.push(req));

    // The single interception handler: every BLOCKED request
    // gets exactly one decision (a blocked request with no
    // decision HANGS — the default resolution is None). In
    // control mode interception is OFF, so the handler must
    // NOT call `continue()`/`respond()`/`abort()` at all —
    // `verifyInterception()` throws when interception is
    // disabled, and an unblocked request needs no decision
    // (`finalizeInterceptions` is a no-op for it).
    let mode = 'control';
    page.on('request', async (req) => {
      if (mode === 'control') return;
      const url = req.url();
      if (mode === 'fulfill-css' && url.endsWith('/style.css')) {
        await req.respond({ status: 200, contentType: 'text/css', body: fulfilledCssBody });
      } else if (mode === 'url-override' && url.endsWith('/img.png')) {
        await req.continue({ url: `${origin}/img-b.png` });
      } else if (mode === 'header-override' && url.endsWith('/echo-header')) {
        await req.continue({ headers: { 'x-test': 'intercepted' } });
      } else if (mode === 'abort-js' && url.endsWith('/app.js')) {
        await req.abort();
      } else if (mode === 'alt-css' && url.endsWith('/style.css')) {
        await req.continue({ url: `${origin}/alt.css` });
      } else {
        await req.continue();
      }
    });

    // --- Step 1: control — no interception, 4 requests.
    await page.goto(`${origin}/page`);
    eq(
      requests.map((r) => r.url()).sort(),
      [`${origin}/app.js`, `${origin}/img.png`, `${origin}/page`, `${origin}/style.css`].sort(),
      'step1-request-urls'
    );
    eq(finished.length, 4, 'step1-requestfinished-count');
    eq(failed.length, 0, 'step1-no-requestfailed');
    ok(
      requests.every((r) => r.canBeIntercepted() === false),
      'step1-not-blocked'
    );
    const controlCount = requests.length;

    // --- Step 2: fulfill the CSS.
    await page.setRequestInterception(true);
    mode = 'fulfill-css';
    const before2 = responses.length;
    await page.goto(`${origin}/page`);
    const cssRes2 = responses
      .slice(before2)
      .find((r) => r.url() === `${origin}/style.css`);
    ok(!!cssRes2, 'step2-css-response-present');
    eq(await cssRes2.text(), fulfilledCssBody, 'step2-css-text-is-fulfilled-body');
    // The fulfilled stylesheet really applied: the body
    // background is the fulfilled colour (Veyra's
    // `getComputedStyle` exposes colours through
    // `getPropertyValue`, as the specified hex).
    const bg = await page.evaluate(() =>
      getComputedStyle(document.body).getPropertyValue('background-color')
    );
    eq(bg, '#123456', 'step2-fulfilled-css-applied');

    // --- Step 3: continue the image with a url override.
    mode = 'url-override';
    const before3 = responses.length;
    await page.goto(`${origin}/page`);
    const imgRes3 = responses
      .slice(before3)
      .find((r) => r.url().endsWith('/img-b.png'));
    ok(!!imgRes3, 'step3-overridden-img-response-present');
    const imgBuf3 = await imgRes3.buffer();
    ok(imgBuf3.equals(pngB), 'step3-img-is-B-bytes', `length ${imgBuf3.length}`);
    ok(!imgBuf3.equals(pngA), 'step3-img-is-not-A-bytes');
    // (`currentSrc` does not exist in Veyra — the response
    // assertions above already prove the override; the
    // naturalWidth proves the image actually loaded.)
    const imgW = await page.evaluate(() => document.querySelector('img').naturalWidth);
    eq(imgW, 1, 'step3-img-loaded');

    // --- Step 4: continue the document with a header override.
    mode = 'header-override';
    await page.goto(`${origin}/echo-header`);
    const echoed = await page.evaluate(() => document.body.textContent);
    eq(echoed, 'intercepted', 'step4-header-override-echoed');

    // --- Step 5: abort the script.
    mode = 'abort-js';
    const failedBefore5 = failed.length;
    const finishedBefore5 = finished.length;
    await page.goto(`${origin}/page`);
    // The fetchError drains after the navigate reply; poll
    // briefly (same shape as M59 Gate 1 step 4).
    for (let i = 0; i < 50 && failed.length < failedBefore5 + 1; i++) {
      await new Promise((r) => setTimeout(r, 100));
    }
    for (let i = 0; i < 50 && finished.length < finishedBefore5 + 3; i++) {
      await new Promise((r) => setTimeout(r, 100));
    }
    eq(failed.length, failedBefore5 + 1, 'step5-one-requestfailed');
    const abortedReq = failed[failed.length - 1];
    ok(abortedReq.url().endsWith('/app.js'), 'step5-aborted-is-script', abortedReq.url());
    ok(
      abortedReq.failure() &&
        abortedReq.failure().errorText.includes('net::ERR_ABORTED'),
      'step5-err-aborted',
      `failure: ${JSON.stringify(abortedReq.failure())}`
    );
    eq(finished.length, finishedBefore5 + 3, 'step5-other-three-finished');
    eq(
      await page.evaluate(() => window.__app),
      undefined,
      'step5-script-never-ran'
    );
    const title5 = await page.title();
    ok(title5 === 'Net', 'step5-page-still-loads', `title: ${title5}`);

    // --- Step 6: the duplicate-event invariant — with
    // interception armed, `page.on('request')` fires EXACTLY
    // once per resource (the control count). A double
    // `beforeRequestSent` fails the gate even if everything
    // else passes.
    mode = 'continue-all';
    const before6 = requests.length;
    await page.goto(`${origin}/page`);
    eq(
      requests.length - before6,
      controlCount,
      'step6-request-count-equals-control'
    );

    // --- Step 7: interception off — normal loading resumes.
    mode = 'control';
    await page.setRequestInterception(false);
    const before7 = requests.length;
    const before7r = responses.length;
    await page.goto(`${origin}/page`);
    eq(requests.length - before7, 4, 'step7-four-requests');
    ok(
      requests.slice(before7).every((r) => r.canBeIntercepted() === false),
      'step7-none-blocked'
    );
    const cssRes7 = responses
      .slice(before7r)
      .find((r) => r.url() === `${origin}/style.css`);
    ok(!!cssRes7, 'step7-css-response-present');
    eq(await cssRes7.text(), cssBody, 'step7-css-is-original');
    const tColor = await page.evaluate(() =>
      getComputedStyle(document.querySelector('#t')).getPropertyValue('color')
    );
    eq(tColor, '#ff0000', 'step7-original-css-applied');

    // --- Step 8: response.text() on a continued request
    // (M59 getData path, unchanged).
    await page.setRequestInterception(true);
    mode = 'alt-css';
    const before8 = responses.length;
    await page.goto(`${origin}/page`);
    const cssRes8 = responses
      .slice(before8)
      .find((r) => r.url() === `${origin}/alt.css`);
    ok(!!cssRes8, 'step8-alt-css-response-present');
    eq(await cssRes8.text(), altCssBody, 'step8-continued-css-text-via-getdata');
    const tColor8 = await page.evaluate(() =>
      getComputedStyle(document.querySelector('#t')).getPropertyValue('color')
    );
    eq(tColor8, '#0000ff', 'step8-alt-css-applied');

    console.error('[puppeteer-network-intercept-bidi] ALL STEPS OK');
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
