// Gate 1 (M65): Puppeteer over BiDi — `request.fetchPostData()`
// returns the posted string.
//
// Steps: (1) control GET fetch → `method() === "GET"`,
// `hasPostData() === false`, `fetchPostData() === undefined`
// (guarded client-side, no `getData` sent); (2) POST fetch
// with a string body → `method() === "POST"`,
// `hasPostData() === true`, `fetchPostData() === "hello=world"`
// (the REAL gate), `response.text()` is the echo JSON, and the
// default content-type `text/plain;charset=UTF-8` reached the
// server; (3) POST with an explicit content-type keeps it;
// (4) a non-string body rejects in JS with a `TypeError` (never
// reaches the network — exactly 4 `/echo` requests total
// (M138: the PUT now reaches the wire too);
// (5) PUT rejects the same way. The synchronous
// `request.postData()` throws `UnsupportedOperation` over pure
// BiDi by Puppeteer's own design — pinned here, never claimed
// green (plan §1).
//
// `fetchPostData()` is called AFTER the page settles: the
// engine records the request body when the fetch completes, so
// calling it from the `request` event handler would race the
// record (`getRequestContent` does NOT swallow the
// no-such-request error — unlike `getResponseContent`).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-network-post-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const pageHtml =
  `<html><head><title>Post</title></head><body><p id="t">none</p><script>` +
  `async function run() {
    const out = {};
    try {
      const r1 = await fetch('/echo');
      out.get = await r1.text();
    } catch (e) { out.getErr = e.name + ':' + e.message; }
    try {
      const r2 = await fetch('/echo', { method: 'POST', body: 'hello=world' });
      out.post = await r2.text();
    } catch (e) { out.postErr = e.name + ':' + e.message; }
    try {
      const r3 = await fetch('/echo', { method: 'POST', body: 'x', headers: { 'Content-Type': 'application/json' } });
      out.postJson = await r3.text();
    } catch (e) { out.postJsonErr = e.name + ':' + e.message; }
    try {
      await fetch('/echo', { method: 'POST', body: { a: 1 } });
      out.nonString = 'no-throw';
    } catch (e) { out.nonString = e.name + ':' + e.message; }
    try {
      await fetch('/echo', { method: 'PUT' });
      out.put = 'no-throw';
    } catch (e) { out.put = e.name + ':' + e.message; }
    document.getElementById('t').textContent = JSON.stringify(out);
    window.__done = true;
  }
  run();` +
  `</script></body></html>`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-post-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-post-bidi] ${step} OK`);
};

async function main() {
  const hits = { '/page': 0, '/echo': 0 };
  const seen = [];
  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const p = url.pathname;
    if (p in hits) hits[p]++;
    if (p === '/page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(pageHtml);
      return;
    }
    if (p === '/echo') {
      const chunks = [];
      req.on('data', (c) => chunks.push(c));
      req.on('end', () => {
        const body = Buffer.concat(chunks).toString('utf8');
        seen.push({
          method: req.method,
          body,
          contentType: req.headers['content-type'] || '',
        });
        const echo = JSON.stringify({
          method: req.method,
          body,
          contentType: req.headers['content-type'] || '',
        });
        res.writeHead(200, {
          'content-type': 'application/json',
          'cache-control': 'no-store',
        });
        res.end(echo);
      });
      return;
    }
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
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
    const echoRequests = () => requests.filter((r) => r.url() === `${origin}/echo`);
    const echoResponses = () => responses.filter((r) => r.url() === `${origin}/echo`);

    await page.goto(`${origin}/page`, { waitUntil: 'load', timeout: 15000 });
    await page.waitForFunction(() => window.__done === true, { timeout: 15000 });
    const out = JSON.parse(
      await page.evaluate(() => document.getElementById('t').textContent)
    );

    // (1) Control GET: the echo round-trips, no post data.
    eq(JSON.parse(out.get), {
      method: 'GET',
      body: '',
      contentType: '',
    }, 'step1-get-echo');
    // M138: 4, not 3 — the PUT now reaches the wire (the
    // GET/POST-only restriction is lifted); the bad-body POST
    // still rejects pre-hook and never reaches it.
    eq(echoRequests().length, 4, 'step1-four-echo-requests');
    const getReq = echoRequests()[0];
    eq(getReq.method(), 'GET', 'step1-get-method');
    eq(getReq.hasPostData(), false, 'step1-get-no-post-data');
    eq(await getReq.fetchPostData(), undefined, 'step1-get-fetch-post-data-undefined');
    // The sync postData() is a Puppeteer-side dead end over
    // pure BiDi — it throws, by design (plan §1).
    let postDataThrew = false;
    try {
      getReq.postData();
    } catch {
      postDataThrew = true;
    }
    ok(postDataThrew, 'step1-post-data-throws');

    // (2) POST: the REAL gate — fetchPostData() returns the
    // exact posted string.
    eq(JSON.parse(out.post), {
      method: 'POST',
      body: 'hello=world',
      contentType: 'text/plain;charset=UTF-8',
    }, 'step2-post-echo');
    const postReq = echoRequests()[1];
    eq(postReq.method(), 'POST', 'step2-post-method');
    eq(postReq.hasPostData(), true, 'step2-post-has-post-data');
    eq(await postReq.fetchPostData(), 'hello=world', 'step2-fetch-post-data');
    eq(await echoResponses()[1].text(), out.post, 'step2-response-text');
    eq(seen[1], {
      method: 'POST',
      body: 'hello=world',
      contentType: 'text/plain;charset=UTF-8',
    }, 'step2-server-saw-post');

    // (3) Explicit content-type is kept, not doubled.
    eq(JSON.parse(out.postJson), {
      method: 'POST',
      body: 'x',
      contentType: 'application/json',
    }, 'step3-post-json-echo');
    eq(await echoRequests()[2].fetchPostData(), 'x', 'step3-fetch-post-data');
    eq(seen[2], {
      method: 'POST',
      body: 'x',
      contentType: 'application/json',
    }, 'step3-server-saw-post-json');

    // (4) Non-string body rejects in JS, never reaches the wire.
    // (M83: a plain object still rejects; the message changed
    // when `FormData` / `Blob` / `ArrayBuffer` bodies landed.)
    eq(out.nonString, 'TypeError:fetch() body has an unsupported type', 'step4-non-string-type-error');
    // (5) M138: PUT no longer rejects — it resolves through the
    // hook (the GET/POST-only restriction is lifted) and the
    // server saw it as the 4th /echo request.
    eq(out.put, 'no-throw', 'step5-put-resolves');
    eq(echoRequests()[3].method(), 'PUT', 'step5-put-method');
    eq(seen[3], {
      method: 'PUT',
      body: '',
      contentType: '',
    }, 'step5-server-saw-put');
    eq(hits['/echo'], 4, 'step5-echo-four-hits');

    console.error('[puppeteer-network-post-bidi] ALL STEPS OK');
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
