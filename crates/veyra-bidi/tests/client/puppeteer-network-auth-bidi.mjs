// Gate 1 (M64): Puppeteer over BiDi — `page.authenticate()`
// resolves a Basic-auth navigation to 200.
//
// Steps: (1) control: no authenticate → navigate /basic →
// 401 loads as a document; (2) `page.authenticate({username:
// 'user', password: 'pass'})` → navigate /basic → 200 +
// SECRET-MARKER, exactly ONE 'request' event for /basic (no
// second `beforeRequestSent` for the retried fetch — the
// original Request adopts the retried response, per the
// Puppeteer source read in the plan §5(d)); (3) wrong
// credentials → 401 loads (one-retry, no hang); (4)
// `page.authenticate(null)` → 401 loads (intercept removed,
// single fetch, no retry); (5) subresource `/basic-img` +
// `/basic-js` behind the same Basic gate → both load after
// authenticate (the loader path); (6) a tab created AFTER
// authenticate → its /basic navigation resolves 200 (M63
// auto-arm — the new page authenticates itself: Puppeteer
// credentials are per-page, so without the auto-armed
// intercept there would be no pause and the load would 401).
//
// Deviations from the plan's §4 step list (recorded in the
// eval): (a) step 6 authenticates the NEW page itself — the
// plan's "new tab after authenticate → /basic resolves 200"
// assumes the credentials follow the tab, but Puppeteer
// stores them per-Page (`bidi/HTTPRequest.js` reads
// `page._credentials`); the 200 still proves the auto-arm,
// because without it the new tab's request is never paused
// and loads the 401.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-network-auth-bidi.mjs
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

const BASIC_AUTH = 'Basic dXNlcjpwYXNz'; // user:pass
const pageHtml =
  `<html><head><title>Auth</title><script src="/basic-js"></script>` +
  `<script src="/app.js"></script></head><body><p id="t">none</p>` +
  `<img id="img" src="/basic-img"></body></html>`;
const jsBody = 'window.__plain = 1;';
const authJsBody = "document.getElementById('t').textContent='authed';";
const secretBody =
  '<!doctype html><title>Secret</title><body>SECRET-MARKER</body>';
const deniedBody =
  '<!doctype html><title>Denied</title><body>UNAUTHORIZED-MARKER</body>';

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-auth-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-auth-bidi] ${step} OK`);
};

async function main() {
  const hits = {
    '/page': 0,
    '/basic': 0,
    '/basic-digest': 0,
    '/basic-img': 0,
    '/basic-js': 0,
    '/app.js': 0,
  };
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const p = url.pathname;
    if (p in hits) hits[p]++;
    const authed = req.headers.authorization === BASIC_AUTH;
    if (p === '/page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(pageHtml);
    } else if (p === '/basic') {
      if (authed) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end(secretBody);
      } else {
        res.writeHead(401, {
          'content-type': 'text/html',
          'www-authenticate': 'Basic realm="Veyra"',
        });
        res.end(deniedBody);
      }
    } else if (p === '/basic-digest') {
      res.writeHead(401, {
        'content-type': 'text/html',
        'www-authenticate': 'Digest realm="Veyra", nonce="abc123"',
      });
      res.end(deniedBody);
    } else if (p === '/basic-img') {
      if (authed) {
        res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'max-age=60' });
        res.end(pngA);
      } else {
        res.writeHead(401, {
          'content-type': 'image/png',
          'www-authenticate': 'Basic realm="Veyra"',
        });
        res.end(pngA);
      }
    } else if (p === '/basic-js') {
      if (authed) {
        res.writeHead(200, {
          'content-type': 'text/javascript',
          'cache-control': 'max-age=60',
        });
        res.end(authJsBody);
      } else {
        res.writeHead(401, {
          'content-type': 'text/javascript',
          'www-authenticate': 'Basic realm="Veyra"',
        });
        res.end('nope');
      }
    } else if (p === '/app.js') {
      res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'max-age=60' });
      res.end(jsBody);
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
    page.on('request', (req) => requests.push(req));
    page.on('response', (res) => responses.push(res));
    const resetEvents = () => {
      requests.length = 0;
      responses.length = 0;
    };
    const basicRequests = () =>
      requests.filter((r) => r.url() === `${origin}/basic`);
    const basicResponses = () =>
      responses.filter((r) => r.url() === `${origin}/basic`);

    // (1) Control: no authenticate → 401 loads as a document.
    let resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 401, 'step1-status-401');
    eq(
      await page.evaluate(() => document.body.textContent),
      'UNAUTHORIZED-MARKER',
      'step1-body-denied'
    );
    eq(hits['/basic'], 1, 'step1-one-hit');
    eq(basicRequests().length, 1, 'step1-one-request-event');
    eq(basicResponses().length, 1, 'step1-one-response-event');
    resetEvents();

    // (2) Authenticate → 200 + marker; exactly ONE request
    // event (the retry emits no second beforeRequestSent).
    await page.authenticate({ username: 'user', password: 'pass' });
    resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 200, 'step2-status-200');
    eq(
      await page.evaluate(() => document.body.textContent),
      'SECRET-MARKER',
      'step2-body-secret'
    );
    eq(hits['/basic'], 3, 'step2-three-hits');
    eq(basicRequests().length, 1, 'step2-one-request-event');
    eq(basicResponses().length, 1, 'step2-one-response-event');
    eq(basicResponses()[0].status(), 200, 'step2-response-200');
    resetEvents();

    // (3) Wrong credentials → 401 loads (one retry, no hang).
    await page.authenticate({ username: 'wrong', password: 'creds' });
    resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 401, 'step3-status-401');
    eq(
      await page.evaluate(() => document.body.textContent),
      'UNAUTHORIZED-MARKER',
      'step3-body-denied'
    );
    eq(hits['/basic'], 5, 'step3-five-hits');
    eq(basicRequests().length, 1, 'step3-one-request-event');
    resetEvents();

    // (4) authenticate(null) → 401 loads, single fetch.
    await page.authenticate(null);
    resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 401, 'step4-status-401');
    eq(hits['/basic'], 6, 'step4-six-hits');
    eq(basicRequests().length, 1, 'step4-one-request-event');
    resetEvents();

    // (5) Subresources behind auth → both load (loader path).
    await page.authenticate({ username: 'user', password: 'pass' });
    resp = await page.goto(`${origin}/page`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 200, 'step5-page-200');
    eq(
      await page.evaluate(() => document.getElementById('t').textContent),
      'authed',
      'step5-script-ran'
    );
    eq(
      await page.evaluate(() => {
        const img = document.getElementById('img');
        return [img.complete, img.naturalWidth];
      }),
      [true, 1],
      'step5-img-loaded'
    );
    eq(hits['/basic-img'], 2, 'step5-img-two-hits');
    eq(hits['/basic-js'], 2, 'step5-js-two-hits');
    eq(hits['/app.js'], 1, 'step5-plain-js-one-hit');
    resetEvents();

    // (6) A tab created AFTER authenticate → its /basic
    // navigation resolves 200 (M63 auto-arm). The new page
    // authenticates itself (deviation (a)).
    const pageB = await browser.newPage();
    await pageB.authenticate({ username: 'user', password: 'pass' });
    const respB = await pageB.goto(`${origin}/basic`, {
      waitUntil: 'load',
      timeout: 15000,
    });
    eq(respB.status(), 200, 'step6-new-tab-200');
    eq(
      await pageB.evaluate(() => document.body.textContent),
      'SECRET-MARKER',
      'step6-new-tab-secret'
    );
    ok(hits['/basic'] >= 8, 'step6-hits-grew', `hits: ${JSON.stringify(hits)}`);

    console.error('[puppeteer-network-auth-bidi] ALL STEPS OK');
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixture.close();
  }
}

main().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
