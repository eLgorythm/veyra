// M146 gate — CDP auth stage: `Fetch.authRequired` +
// `Fetch.continueWithAuth` over Playwright CDP.
//
// Steps (8 checks): (1) control: no credentials → navigate
// /basic → 401 loads as a document; (2) CDP shape: a Playwright
// CDP session to the page (`context.newCDPSession(page)`, M148 —
// the raw-WebSocket workaround is retired) enables Fetch with
// handleAuthRequests, the `Fetch.authRequired` event is
// asserted field-for-field (requestId present, request.url,
// frameId non-empty, resourceType "Document", authChallenge
// {source "Server", origin, scheme "Basic", realm "Veyra"},
// NO `response` field — the live protocol text has none),
// `Fetch.continueWithAuth` ProvideCredentials → 200 +
// SECRET-MARKER, exactly ONE authRequired (no double-pause);
// (3) Playwright `setHTTPCredentials({user, pass})` → /basic
// → 200; (4) wrong credentials → 401 loads, no hang, exactly
// ONE authRequired (raw WS re-connected as observer only —
// Playwright answers; the observer counts); (5)
// `setHTTPCredentials(null)` → 401 loads; (6) subresources
// /basic-img + /basic-js behind Basic → both load after
// authenticate (the loader path); (7) Digest:
// setHTTPCredentials → /basic-digest → 200 — the fixture
// verifies the Digest Authorization with node:crypto (RFC
// 7616, copied from the M68 gate), so a 200 proves the engine
// computed Digest, not merely sent something; (8) a page
// created AFTER authenticate → its /basic navigation resolves
// 200 (Playwright re-enables Fetch per page — no Veyra-side
// auto-arm needed).
//
// The CDP phases use a Playwright CDP session to the page
// (`context.newCDPSession(page)`, M148) — the raw-WebSocket
// workaround (`GET /json/list` → `webSocketDebuggerUrl`, the
// `cdp-contexts.mjs` pattern) is retired in M150: M148 shipped
// `Target.attachToBrowserTarget`, so `newCDPSession` works now
// (its root session is created lazily via `createBrowserSession`).
// The page is still stamped to a `/blank` marker route first,
// as before — the goto also resets page state after check (1).
//
// The server is spawned here (debug `veyra devtools --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node playwright-network-auth.mjs
// Exit 0 = all 8 checks pass; exit 1 = failure (JSON summary
// on stdout, per-check lines on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import crypto from 'node:crypto';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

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
const digestSecretBody =
  '<!doctype html><title>DigestSecret</title><body>DIGEST-SECRET-MARKER</body>';
const blankBody = '<!doctype html><title>Blank</title><body>BLANK</body>';

// --- M68: independent Digest verification (RFC 7616) ---
const hashHex = (alg, s) => crypto.createHash(alg).update(s).digest('hex');
const nodeAlg = (challengeAlg) => (challengeAlg === 'SHA-256' ? 'sha256' : 'md5');

function parseDigestAuth(header) {
  if (!header || !header.startsWith('Digest ')) return null;
  const rest = header.slice('Digest '.length);
  const parts = [];
  let cur = '';
  let inQ = false;
  let esc = false;
  for (const ch of rest) {
    if (esc) {
      cur += ch;
      esc = false;
      continue;
    }
    if (ch === '\\' && inQ) {
      cur += ch;
      esc = true;
      continue;
    }
    if (ch === '"') inQ = !inQ;
    if (ch === ',' && !inQ) {
      parts.push(cur);
      cur = '';
      continue;
    }
    cur += ch;
  }
  parts.push(cur);
  const params = {};
  for (const part of parts) {
    const eq = part.indexOf('=');
    if (eq === -1) continue;
    const name = part.slice(0, eq).trim().toLowerCase();
    let raw = part.slice(eq + 1).trim();
    if (raw.startsWith('"')) {
      raw = raw.slice(1);
      let val = '';
      for (let i = 0; i < raw.length; i++) {
        if (raw[i] === '\\' && i + 1 < raw.length) {
          val += raw[i + 1];
          i++;
          continue;
        }
        if (raw[i] === '"') break;
        val += raw[i];
      }
      params[name] = val;
    } else {
      params[name] = raw.split(/[\s,]/)[0];
    }
  }
  return params;
}

// Recompute the expected `response` from the header's own
// fields + the known password `pass`.
function digestOk(req, expectedNonce, challengeAlg) {
  const params = parseDigestAuth(req.headers.authorization);
  if (!params) return false;
  if (params.username !== 'user' || params.nonce !== expectedNonce) return false;
  if (params.realm !== 'Veyra') return false;
  const url = new URL(req.url, 'http://127.0.0.1');
  const uri = url.pathname + url.search;
  const alg = nodeAlg(challengeAlg);
  const ha1 = hashHex(alg, `user:${params.realm}:pass`);
  const ha2 = hashHex(alg, `${req.method}:${uri}`);
  let expected;
  if (params.qop === 'auth') {
    expected = hashHex(
      alg,
      `${ha1}:${expectedNonce}:${params.nc}:${params.cnonce}:auth:${ha2}`
    );
  } else {
    expected = hashHex(alg, `${ha1}:${expectedNonce}:${ha2}`);
  }
  return params.response === expected;
}

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[network-auth-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

// CDP session to a page via Playwright (M148), shaped like the
// old raw-WS `connectRaw` so the checks below are untouched:
// `send` resolves with the command result or rejects with the
// protocol error; `on` registers event handlers; `close`
// detaches the session.
async function connectSession(ctx, page) {
  const session = await ctx.newCDPSession(page);
  return {
    send: (method, params = {}) => session.send(method, params),
    on: (method, fn) => session.on(method, fn),
    // `detach()` returns a promise that rejects if the browser
    // closes first — swallow it: the old raw `ws.close()` never
    // rejected either, and `close()` is fire-and-forget here.
    close: () => { session.detach().catch(() => {}); },
  };
}

async function main() {
  const hits = {
    '/blank': 0,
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
    if (p === '/blank') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(blankBody);
    } else if (p === '/page') {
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
      if (digestOk(req, 'abc123', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end(digestSecretBody);
      } else {
        res.writeHead(401, {
          'content-type': 'text/html',
          'www-authenticate': 'Digest realm="Veyra", nonce="abc123"',
        });
        res.end(deniedBody);
      }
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

  const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  let serverOut = '';
  server.stdout.on('data', (d) => { serverOut += d.toString(); });
  const port = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
    const poll = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    };
    server.stdout.on('data', poll);
    server.on('exit', (c) => { clearTimeout(t); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    poll();
  });

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const bodyText = (page) => page.evaluate(() => document.body.textContent);
  const fetchEnableAuth = {
    handleAuthRequests: true,
    patterns: [{ urlPattern: '*', requestStage: 'Request' }],
  };

  let browser;
  try {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const ctx = browser.contexts()[0] ?? (await browser.newContext());
    const page = await ctx.newPage();

    // (1) Control: no credentials → 401 loads as a document.
    try {
      const resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 10_000 });
      check('1 control 401 loads', resp?.status() === 401 && (await bodyText(page)) === 'UNAUTHORIZED-MARKER' && hits['/basic'] === 1,
        `status=${resp?.status()} hits=${hits['/basic']}`);
    } catch (e) {
      check('1 control 401 loads', false, e.message);
    }

    // (2) CDP shape: Fetch.authRequired field-for-field +
    // continueWithAuth ProvideCredentials → 200, exactly ONE event.
    let session = null;
    try {
      await page.goto(`${origin}/blank`, { waitUntil: 'load', timeout: 10_000 });
      session = await connectSession(ctx, page);
      const authEvents = [];
      session.on('Fetch.authRequired', (params) => {
        authEvents.push(params);
        session.send('Fetch.continueWithAuth', {
          requestId: params.requestId,
          authChallengeResponse: { response: 'ProvideCredentials', username: 'user', password: 'pass' },
        }).catch(() => {});
      });
      // The session is the only Fetch-enabled session here,
      // so it MUST answer every request-stage pause or the engine
      // blocks.
      session.on('Fetch.requestPaused', (params) => {
        session.send('Fetch.continueRequest', { requestId: params.requestId }).catch(() => {});
      });
      await session.send('Fetch.enable', fetchEnableAuth);
      const resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 10_000 });
      // The event must arrive before the navigation resolves (the
      // pause blocks the response); poll briefly for a late one.
      for (let i = 0; i < 50 && authEvents.length === 0; i++) await sleep(100);
      const ev = authEvents[0];
      const shapeOk = !!ev
        && typeof ev.requestId === 'string' && ev.requestId.length > 0
        && ev.request?.url === `${origin}/basic`
        && typeof ev.frameId === 'string' && ev.frameId.length > 0
        && ev.resourceType === 'Document'
        && ev.authChallenge?.source === 'Server'
        && ev.authChallenge?.origin === origin
        && ev.authChallenge?.scheme === 'Basic'
        && ev.authChallenge?.realm === 'Veyra'
        && !('response' in ev);
      check('2 authRequired shape + 200 + one event',
        shapeOk && authEvents.length === 1 && resp?.status() === 200 && (await bodyText(page)) === 'SECRET-MARKER',
        `events=${authEvents.length} status=${resp?.status()} ev=${JSON.stringify(ev ?? null).slice(0, 400)}`);
      await session.send('Fetch.disable').catch(() => {});
    } catch (e) {
      check('2 authRequired shape + 200 + one event', false, e.message);
    } finally {
      if (session) session.close();
    }

    // (3) Playwright setHTTPCredentials → 200.
    try {
      await ctx.setHTTPCredentials({ username: 'user', password: 'pass' });
      const resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 10_000 });
      check('3 setHTTPCredentials 200', resp?.status() === 200 && (await bodyText(page)) === 'SECRET-MARKER',
        `status=${resp?.status()}`);
    } catch (e) {
      check('3 setHTTPCredentials 200', false, e.message);
    }

    // (4) Wrong credentials → 401 loads, no hang, exactly ONE
    // authRequired (a second CDP session as observer only —
    // Playwright answers; the observer counts).
    let session4 = null;
    try {
      await page.goto(`${origin}/blank`, { waitUntil: 'load', timeout: 10_000 });
      session4 = await connectSession(ctx, page);
      let authCount = 0;
      session4.on('Fetch.authRequired', () => { authCount++; });
      session4.on('Fetch.requestPaused', (params) => {
        session4.send('Fetch.continueRequest', { requestId: params.requestId }).catch(() => {});
      });
      await session4.send('Fetch.enable', fetchEnableAuth);
      await ctx.setHTTPCredentials({ username: 'wrong', password: 'creds' });
      const resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 10_000 });
      await sleep(300);
      check('4 wrong credentials 401 + one authRequired',
        resp?.status() === 401 && (await bodyText(page)) === 'UNAUTHORIZED-MARKER' && authCount === 1,
        `status=${resp?.status()} authCount=${authCount}`);
      await session4.send('Fetch.disable').catch(() => {});
    } catch (e) {
      check('4 wrong credentials 401 + one authRequired', false, e.message);
    } finally {
      if (session4) session4.close();
    }

    // (5) Clear credentials → 401 loads.
    try {
      await ctx.setHTTPCredentials(null);
      const resp = await page.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 10_000 });
      check('5 clear credentials 401', resp?.status() === 401 && (await bodyText(page)) === 'UNAUTHORIZED-MARKER',
        `status=${resp?.status()}`);
    } catch (e) {
      check('5 clear credentials 401', false, e.message);
    }

    // (6) Subresources behind Basic → both load (loader path).
    try {
      await ctx.setHTTPCredentials({ username: 'user', password: 'pass' });
      const resp = await page.goto(`${origin}/page`, { waitUntil: 'load', timeout: 10_000 });
      const t = await page.evaluate(() => document.getElementById('t').textContent);
      const img = await page.evaluate(() => {
        const el = document.getElementById('img');
        return [el.complete, el.naturalWidth];
      });
      check('6 subresources load', resp?.status() === 200 && t === 'authed'
        && JSON.stringify(img) === JSON.stringify([true, 1])
        && hits['/basic-img'] === 2 && hits['/basic-js'] === 2 && hits['/app.js'] === 1,
        `status=${resp?.status()} t=${t} img=${JSON.stringify(img)} hits=${JSON.stringify(hits)}`);
    } catch (e) {
      check('6 subresources load', false, e.message);
    }

    // (7) Digest: setHTTPCredentials → /basic-digest → 200 (the
    // fixture accepts a Digest Authorization ONLY, verified with
    // node:crypto — a Basic attempt would 401).
    try {
      const before = hits['/basic-digest'];
      const resp = await page.goto(`${origin}/basic-digest`, { waitUntil: 'load', timeout: 10_000 });
      check('7 Digest 200', resp?.status() === 200 && (await bodyText(page)) === 'DIGEST-SECRET-MARKER'
        && hits['/basic-digest'] === before + 2,
        `status=${resp?.status()} hits=${hits['/basic-digest']} (before=${before})`);
    } catch (e) {
      check('7 Digest 200', false, e.message);
    }

    // (8) A page created AFTER authenticate → /basic resolves 200.
    try {
      const pageB = await ctx.newPage();
      const respB = await pageB.goto(`${origin}/basic`, { waitUntil: 'load', timeout: 10_000 });
      check('8 new page 200', respB?.status() === 200 && (await pageB.evaluate(() => document.body.textContent)) === 'SECRET-MARKER',
        `status=${respB?.status()}`);
    } catch (e) {
      check('8 new page 200', false, e.message);
    }

    const passed = results.filter((r) => r.ok).length;
    console.log(JSON.stringify({ passed, total: results.length, results }));
    if (passed !== results.length) process.exitCode = 1;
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
