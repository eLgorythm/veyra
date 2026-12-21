// Gate 1 (M61): Puppeteer over BiDi — response-phase interception.
//
// Puppeteer 25.16.0 NEVER sends `network.continueResponse`
// and never adds a `responseStarted` intercept (its
// `network.responseStarted` listener in `bidi/core/Request.js`
// stores the response and emits `'response'` with NO
// `isBlocked` check and NO answer path — compare the
// `authRequired` handler above it, which DOES check). So
// the response-phase decisions are driven through the
// low-level session API: `browser.connection.send(...)` +
// `page.on('response', res => ...)` with
// `res.request().id` as the network request id. (There is
// no `page.route()` in 25.16.0 — same as M60.)
//
// The blocked-ness proof at this layer: a blocked
// `responseStarted` with no answer HANGS the navigate, and
// a `continueResponse` with no pause errors `no such
// request`. The gate asserts zero handler errors after every
// step, so a successful load with N answers proves N pauses
// existed and were answered. Gate 2 does the field-for-field
// `isBlocked: true` check on the raw wire.
//
// Steps: (1) control load without interception; (2) raw
// `addIntercept {phases: ["responseStarted"]}` →
// `continueResponse` plain → page loads normally; (3)
// `continueResponse {statusCode: 404}` on the CSS → sheet
// NOT applied; (4) fixture serving 404 + valid CSS body →
// `continueResponse {statusCode: 200}` → sheet IS applied;
// (5) `provideResponse` at response phase (alt stylesheet)
// → alt style applies; (6) `failRequest` at response phase
// on the script → `requestfailed` ERR_ABORTED, page still
// loads; (7) mixed phases: `setRequestInterception(true)`
// (request phase, M60) + raw `responseStarted` intercept →
// both pauses fire in order for one navigation, both
// answered, page loads; (8) `removeIntercept` → next
// navigation has zero blocked events.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`
// — `browser.close()` sends BiDi `browser.close`, which shuts
// the server down, but the kill is belt-and-braces.
//
// Usage: node puppeteer-network-response-bidi.mjs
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
const page404Html =
  `<html><head><title>Net404</title><link rel="stylesheet" href="/style-404.css">` +
  `<script src="/app.js"></script></head><body><p id="t">hi</p>` +
  `<img src="/img.png"></body></html>`;
const cssBody = '#t{color:red}';
const css404Body = '#t{color:green}';
const altCssBody = '#t{color:blue}';
const jsBody = 'window.__app = 1;';

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-response-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-response-bidi] ${step} OK`);
};

async function main() {
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    if (url.pathname === '/page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(pageHtml);
    } else if (url.pathname === '/page-404') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(page404Html);
    } else if (url.pathname === '/style.css') {
      res.writeHead(200, { 'content-type': 'text/css' });
      res.end(cssBody);
    } else if (url.pathname === '/style-404.css') {
      // A 404 that carries a VALID stylesheet body — the
      // rescue step turns it into a 200.
      res.writeHead(404, { 'content-type': 'text/css' });
      res.end(css404Body);
    } else if (url.pathname === '/alt.css') {
      res.writeHead(200, { 'content-type': 'text/css' });
      res.end(altCssBody);
    } else if (url.pathname === '/app.js') {
      res.writeHead(200, { 'content-type': 'text/javascript' });
      res.end(jsBody);
    } else if (url.pathname === '/img.png') {
      res.writeHead(200, { 'content-type': 'image/png' });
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
    const conn = browser.connection;
    ok(conn && typeof conn.send === 'function', 'conn-send-exists');

    // The page's browsing context id: diff getTree before /
    // after newPage (the default context "1" is about:blank).
    // `conn.send` returns the full BiDi message, so the
    // contexts live under `.result`.
    const treeBefore = await conn.send('browsingContext.getTree', {});
    const beforeIds = new Set(treeBefore.result.contexts.map((c) => c.context));
    const page = await browser.newPage();
    const treeAfter = await conn.send('browsingContext.getTree', {});
    const newIds = treeAfter.result.contexts
      .map((c) => c.context)
      .filter((id) => !beforeIds.has(id));
    eq(newIds.length, 1, 'page-context-diff');
    const pageContext = newIds[0];

    const requests = [];
    const responses = [];
    const finished = [];
    const failed = [];
    page.on('request', (req) => requests.push(req));
    page.on('response', (res) => responses.push(res));
    page.on('requestfinished', (req) => finished.push(req));
    page.on('requestfailed', (req) => failed.push(req));

    // The response-phase handler: every `page.on('response')`
    // in an armed mode is a blocked `responseStarted` waiting
    // for a decision. A decision sent with no pause behind it
    // errors `no such request` — those errors are collected
    // and asserted empty after every step, so a clean step
    // proves the pauses were real.
    let respMode = 'control';
    let respAnswered = 0;
    let handlerErrors = [];
    const order = [];
    page.on('response', async (res) => {
      if (respMode === 'control') return;
      const id = res.request().id;
      const url = res.url();
      order.push(`${url}:res`);
      try {
        if (respMode === 'css-404' && url.endsWith('/style.css')) {
          await conn.send('network.continueResponse', { request: id, statusCode: 404 });
        } else if (respMode === 'css-rescue' && url.endsWith('/style-404.css')) {
          await conn.send('network.continueResponse', { request: id, statusCode: 200 });
        } else if (respMode === 'provide-css' && url.endsWith('/style.css')) {
          await conn.send('network.provideResponse', {
            request: id,
            statusCode: 200,
            headers: [{ name: 'content-type', value: { type: 'string', value: 'text/css' } }],
            body: { type: 'string', value: altCssBody },
          });
        } else if (respMode === 'fail-js' && url.endsWith('/app.js')) {
          await conn.send('network.failRequest', { request: id });
        } else {
          await conn.send('network.continueResponse', { request: id });
        }
        respAnswered++;
      } catch (err) {
        handlerErrors.push(`${respMode} ${url}: ${err.message}`);
      }
    });

    // The request-phase handler (step 7 only): Puppeteer's
    // own interception answers the request pauses.
    let reqMode = 'control';
    let reqAnswered = 0;
    page.on('request', async (req) => {
      if (reqMode !== 'mixed') return;
      order.push(`${req.url()}:req`);
      await req.continue();
      reqAnswered++;
    });

    const assertNoHandlerErrors = (step) => {
      eq(handlerErrors, [], `${step}-no-handler-errors`);
      handlerErrors = [];
    };
    const tColor = async () =>
      page.evaluate(() => getComputedStyle(document.querySelector('#t')).getPropertyValue('color'));
    const finishedResponse = (url) => {
      // The LAST request for this URL: `finished` accumulates
      // across steps, and `find` would return an earlier
      // navigation's response (the original status).
      const req = finished.filter((r) => r.url() === url).at(-1);
      return req ? req.response() : null;
    };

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
    eq(
      responses.map((r) => r.status()).sort(),
      [200, 200, 200, 200],
      'step1-response-statuses'
    );
    eq(await tColor(), '#ff0000', 'step1-css-applied');
    eq(await page.evaluate(() => window.__app), 1, 'step1-script-ran');

    // --- Step 2: raw responseStarted intercept, plain continue.
    const addRes = await conn.send('network.addIntercept', {
      phases: ['responseStarted'],
      contexts: [pageContext],
    });
    ok(typeof addRes.result.intercept === 'string', 'step2-addintercept-id');
    const interceptId = addRes.result.intercept;
    respMode = 'plain';
    const before2 = respAnswered;
    await page.goto(`${origin}/page`);
    eq(respAnswered - before2, 4, 'step2-four-response-pauses-answered');
    assertNoHandlerErrors('step2');
    eq(await page.title(), 'Net', 'step2-page-loads');
    eq(await tColor(), '#ff0000', 'step2-css-still-applied');
    eq(await page.evaluate(() => window.__app), 1, 'step2-script-ran');

    // --- Step 3: continueResponse {statusCode: 404} on the CSS.
    respMode = 'css-404';
    const before3 = respAnswered;
    await page.goto(`${origin}/page`);
    eq(respAnswered - before3, 4, 'step3-four-response-pauses-answered');
    assertNoHandlerErrors('step3');
    // The overridden status is visible on the finished
    // request's response (rebuilt from responseCompleted).
    const cssRes3 = finishedResponse(`${origin}/style.css`);
    ok(!!cssRes3, 'step3-css-finished-response-present');
    eq(cssRes3.status(), 404, 'step3-css-status-is-404');
    // A 404 stylesheet does not apply: the colour is the
    // default, not red.
    const color3 = await tColor();
    ok(color3 !== '#ff0000', 'step3-css-not-applied', `color: ${color3}`);
    eq(await page.evaluate(() => window.__app), 1, 'step3-script-still-ran');

    // --- Step 4: 404 fixture + valid CSS → statusCode 200.
    respMode = 'css-rescue';
    const before4 = respAnswered;
    await page.goto(`${origin}/page-404`);
    eq(respAnswered - before4, 4, 'step4-four-response-pauses-answered');
    assertNoHandlerErrors('step4');
    const cssRes4 = finishedResponse(`${origin}/style-404.css`);
    ok(!!cssRes4, 'step4-css-finished-response-present');
    eq(cssRes4.status(), 200, 'step4-css-status-is-200');
    eq(await tColor(), '#008000', 'step4-rescued-css-applied');

    // --- Step 5: provideResponse at response phase.
    respMode = 'provide-css';
    const before5 = respAnswered;
    await page.goto(`${origin}/page`);
    eq(respAnswered - before5, 4, 'step5-four-response-pauses-answered');
    assertNoHandlerErrors('step5');
    const cssRes5 = finishedResponse(`${origin}/style.css`);
    ok(!!cssRes5, 'step5-css-finished-response-present');
    eq(await cssRes5.text(), altCssBody, 'step5-provided-body-via-getdata');
    eq(await tColor(), '#0000ff', 'step5-alt-css-applied');

    // --- Step 6: failRequest at response phase on the script.
    respMode = 'fail-js';
    const failedBefore6 = failed.length;
    const finishedBefore6 = finished.length;
    await page.goto(`${origin}/page`);
    // The fetchError drains after the navigate reply; poll
    // briefly (same shape as M60 Gate 1 step 5).
    for (let i = 0; i < 50 && failed.length < failedBefore6 + 1; i++) {
      await new Promise((r) => setTimeout(r, 100));
    }
    for (let i = 0; i < 50 && finished.length < finishedBefore6 + 3; i++) {
      await new Promise((r) => setTimeout(r, 100));
    }
    assertNoHandlerErrors('step6');
    eq(failed.length, failedBefore6 + 1, 'step6-one-requestfailed');
    const abortedReq = failed[failed.length - 1];
    ok(abortedReq.url().endsWith('/app.js'), 'step6-aborted-is-script', abortedReq.url());
    ok(
      abortedReq.failure() &&
        abortedReq.failure().errorText.includes('net::ERR_ABORTED'),
      'step6-err-aborted',
      `failure: ${JSON.stringify(abortedReq.failure())}`
    );
    eq(finished.length, finishedBefore6 + 3, 'step6-other-three-finished');
    eq(
      await page.evaluate(() => window.__app),
      undefined,
      'step6-script-never-ran'
    );
    eq(await page.title(), 'Net', 'step6-page-still-loads');

    // --- Step 7: mixed phases — Puppeteer request-phase
    // interception + the raw responseStarted intercept on the
    // same session. Both pauses fire, in order, per request.
    await page.setRequestInterception(true);
    reqMode = 'mixed';
    respMode = 'mixed';
    const reqBefore7 = reqAnswered;
    const respBefore7 = respAnswered;
    const orderBefore7 = order.length;
    await page.goto(`${origin}/page`);
    eq(reqAnswered - reqBefore7, 4, 'step7-four-request-pauses-answered');
    eq(respAnswered - respBefore7, 4, 'step7-four-response-pauses-answered');
    assertNoHandlerErrors('step7');
    const order7 = order.slice(orderBefore7);
    const docReq = order7.indexOf(`${origin}/page:req`);
    const docRes = order7.indexOf(`${origin}/page:res`);
    ok(docReq >= 0 && docRes > docReq, 'step7-doc-request-pause-before-response-pause');
    eq(await tColor(), '#ff0000', 'step7-css-applied');
    eq(await page.evaluate(() => window.__app), 1, 'step7-script-ran');
    await page.setRequestInterception(false);
    reqMode = 'control';

    // --- Step 8: removeIntercept → zero blocked events.
    const rmRes = await conn.send('network.removeIntercept', { intercept: interceptId });
    ok(rmRes && typeof rmRes === 'object', 'step8-removeintercept-ok');
    respMode = 'control';
    const before8 = respAnswered;
    await page.goto(`${origin}/page`);
    eq(respAnswered - before8, 0, 'step8-no-response-pauses');
    eq(await tColor(), '#ff0000', 'step8-css-applied');
    eq(await page.evaluate(() => window.__app), 1, 'step8-script-ran');

    console.error('[puppeteer-network-response-bidi] ALL STEPS OK');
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
