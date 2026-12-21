// Gate 1 (M68): Puppeteer over BiDi — `page.authenticate()`
// resolves a Digest-auth navigation to 200 (MD5 + SHA-256,
// qop=auth and no-qop, document and subresource, bounded
// stale re-retry, POST form submission).
//
// The fixture server verifies every Digest `Authorization`
// with `node:crypto` (md5/sha256), INDEPENDENT of the Rust
// crates — the response formula is written here from RFC
// 7616, so a 200 proves the engine's Digest header was
// correct, not merely present.
//
// Steps: (1) control: no authenticate → /digest → 401
// loads; (2) authenticate → /digest → 200 + marker, exactly
// ONE 'request' event (the retry emits no second
// beforeRequestSent); (3) wrong credentials → 401 loads;
// (4) authenticate(null) → 401 loads, single fetch;
// (5) SHA-256 + qop=auth → 200; (6) stale=true → 200 after
// the engine-internal second fetch (exactly 3 hits: N1 401,
// stale N2 401, N2 200); (7) mixed Basic+Digest → 200 (the
// server accepts Digest ONLY, so the 200 proves the engine
// preferred Digest); (8) subresources /digest-js + /digest-img
// behind Digest → both load; (9) POST form submissions behind
// Digest (/digest-form) and Basic (/basic-form) → 200 echo
// pages proving method + body survived the retry.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-network-digest-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import crypto from 'node:crypto';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const pngA = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64'
);

const BASIC_AUTH = 'Basic dXNlcjpwYXNz'; // user:pass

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
// fields + the known password `pass`. `uri` is the
// request-target (path + query) as the client sent it.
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

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (JSON.stringify(got) !== JSON.stringify(expected)) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-network-digest-bidi] ${step} OK`);
};
const ok = (cond, step, detail = '') => {
  if (!cond) fail(step, detail || 'condition false');
  console.error(`[puppeteer-network-digest-bidi] ${step} OK`);
};

async function main() {
  const hits = {
    '/digest': 0,
    '/digest-sha256': 0,
    '/digest-stale': 0,
    '/digest-mixed': 0,
    '/digest-page': 0,
    '/digest-js': 0,
    '/digest-img': 0,
    '/form-page': 0,
    '/digest-form': 0,
    '/basic-form': 0,
  };
  const digestPageHtml =
    `<html><head><title>Digest page</title><script src="/digest-js"></script></head>` +
    `<body><p id="t">none</p><img id="img" src="/digest-img"></body></html>`;
  const formPageHtml =
    `<html><head><title>Form page</title></head><body>` +
    `<form id="fd" action="/digest-form" method="post">` +
    `<input type="text" name="name" value="Elfan">` +
    `<input type="submit" value="Go"></form>` +
    `<form id="fb" action="/basic-form" method="post">` +
    `<input type="text" name="name" value="Elfan">` +
    `<input type="submit" value="Go"></form></body></html>`;
  const digestJsBody = "document.getElementById('t').textContent='authed';";
  const secretBody =
    '<!doctype html><title>DigestSecret</title><body>DIGEST-SECRET-MARKER</body>';
  const deniedBody =
    '<!doctype html><title>Denied</title><body>DIGEST-MARKER</body>';

  const fixture = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const p = url.pathname;
    if (p in hits) hits[p]++;
    const digest401 = (challenge, contentType = 'text/html') => {
      res.writeHead(401, {
        'content-type': contentType,
        'www-authenticate': challenge,
      });
      res.end(deniedBody);
    };
    if (p === '/digest') {
      if (digestOk(req, 'd1nonce', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end(secretBody);
      } else {
        digest401(
          'Digest realm="Veyra", nonce="d1nonce", algorithm=MD5, qop="auth", opaque="d1opaque"'
        );
      }
    } else if (p === '/digest-sha256') {
      if (digestOk(req, 'd2nonce', 'SHA-256')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end(
          '<!doctype html><title>DigestSha256</title><body>DIGEST-SHA256-MARKER</body>'
        );
      } else {
        digest401(
          'Digest realm="Veyra", nonce="d2nonce", algorithm=SHA-256, qop="auth", opaque="d2opaque"'
        );
      }
    } else if (p === '/digest-stale') {
      if (digestOk(req, 'stale-nonce-2', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end(
          '<!doctype html><title>DigestStale</title><body>DIGEST-STALE-MARKER</body>'
        );
      } else if (digestOk(req, 'stale-nonce-1', 'MD5')) {
        digest401('Digest realm="Veyra", nonce="stale-nonce-2", stale=true');
      } else {
        digest401('Digest realm="Veyra", nonce="stale-nonce-1"');
      }
    } else if (p === '/digest-mixed') {
      if (digestOk(req, 'mixednonce', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end(
          '<!doctype html><title>DigestMixed</title><body>DIGEST-MIXED-MARKER</body>'
        );
      } else {
        res.writeHead(401, {
          'content-type': 'text/html',
          'www-authenticate': [
            'Basic realm="Veyra"',
            'Digest realm="Veyra", nonce="mixednonce"',
          ],
        });
        res.end(deniedBody);
      }
    } else if (p === '/digest-page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(digestPageHtml);
    } else if (p === '/digest-js') {
      if (digestOk(req, 'subnonce', 'MD5')) {
        res.writeHead(200, { 'content-type': 'text/javascript' });
        res.end(digestJsBody);
      } else {
        digest401('Digest realm="Veyra", nonce="subnonce"', 'text/javascript');
      }
    } else if (p === '/digest-img') {
      if (digestOk(req, 'subnonce', 'MD5')) {
        res.writeHead(200, { 'content-type': 'image/png' });
        res.end(pngA);
      } else {
        digest401('Digest realm="Veyra", nonce="subnonce"', 'image/png');
      }
    } else if (p === '/form-page') {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(formPageHtml);
    } else if (p === '/digest-form' || p === '/basic-form') {
      let body = '';
      req.on('data', (chunk) => {
        body += chunk;
      });
      req.on('end', () => {
        const authed =
          p === '/basic-form'
            ? req.headers.authorization === BASIC_AUTH
            : digestOk(req, 'formnonce', 'MD5');
        if (authed) {
          res.writeHead(200, { 'content-type': 'text/html' });
          res.end(
            `<!doctype html><title>FormEcho</title><body>method=${req.method}\n${body}</body>`
          );
        } else if (p === '/basic-form') {
          res.writeHead(401, {
            'content-type': 'text/html',
            'www-authenticate': 'Basic realm="Veyra"',
          });
          res.end(deniedBody);
        } else {
          digest401('Digest realm="Veyra", nonce="formnonce", qop="auth"');
        }
      });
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
    const digestRequests = () =>
      requests.filter((r) => r.url() === `${origin}/digest`);
    const digestResponses = () =>
      responses.filter((r) => r.url() === `${origin}/digest`);

    // (1) Control: no authenticate → 401 loads as a document.
    let resp = await page.goto(`${origin}/digest`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 401, 'step1-status-401');
    eq(
      await page.evaluate(() => document.body.textContent),
      'DIGEST-MARKER',
      'step1-body-denied'
    );
    eq(hits['/digest'], 1, 'step1-one-hit');
    eq(digestRequests().length, 1, 'step1-one-request-event');
    eq(digestResponses().length, 1, 'step1-one-response-event');
    resetEvents();

    // (2) Authenticate → 200 + marker; exactly ONE request
    // event (the retry emits no second beforeRequestSent).
    await page.authenticate({ username: 'user', password: 'pass' });
    resp = await page.goto(`${origin}/digest`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 200, 'step2-status-200');
    eq(
      await page.evaluate(() => document.body.textContent),
      'DIGEST-SECRET-MARKER',
      'step2-body-secret'
    );
    eq(hits['/digest'], 3, 'step2-three-hits');
    eq(digestRequests().length, 1, 'step2-one-request-event');
    eq(digestResponses().length, 1, 'step2-one-response-event');
    eq(digestResponses()[0].status(), 200, 'step2-response-200');
    resetEvents();

    // (3) Wrong credentials → 401 loads (one retry, no hang).
    await page.authenticate({ username: 'wrong', password: 'creds' });
    resp = await page.goto(`${origin}/digest`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 401, 'step3-status-401');
    eq(
      await page.evaluate(() => document.body.textContent),
      'DIGEST-MARKER',
      'step3-body-denied'
    );
    eq(hits['/digest'], 5, 'step3-five-hits');
    eq(digestRequests().length, 1, 'step3-one-request-event');
    resetEvents();

    // (4) authenticate(null) → 401 loads, single fetch.
    await page.authenticate(null);
    resp = await page.goto(`${origin}/digest`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 401, 'step4-status-401');
    eq(hits['/digest'], 6, 'step4-six-hits');
    eq(digestRequests().length, 1, 'step4-one-request-event');
    resetEvents();

    // (5) SHA-256 + qop=auth → 200.
    await page.authenticate({ username: 'user', password: 'pass' });
    resp = await page.goto(`${origin}/digest-sha256`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 200, 'step5-status-200');
    eq(
      await page.evaluate(() => document.body.textContent),
      'DIGEST-SHA256-MARKER',
      'step5-body-sha256'
    );
    eq(hits['/digest-sha256'], 2, 'step5-two-hits');
    resetEvents();

    // (6) stale=true → 200 after the engine-internal second
    // fetch: exactly 3 hits (N1 401, stale N2 401, N2 200).
    resp = await page.goto(`${origin}/digest-stale`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 200, 'step6-status-200');
    eq(
      await page.evaluate(() => document.body.textContent),
      'DIGEST-STALE-MARKER',
      'step6-body-stale'
    );
    eq(hits['/digest-stale'], 3, 'step6-three-hits');
    resetEvents();

    // (7) Mixed Basic+Digest → 200 (Digest preferred; Basic
    // would earn a 401 from this server).
    resp = await page.goto(`${origin}/digest-mixed`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 200, 'step7-status-200');
    eq(
      await page.evaluate(() => document.body.textContent),
      'DIGEST-MIXED-MARKER',
      'step7-body-mixed'
    );
    eq(hits['/digest-mixed'], 2, 'step7-two-hits');
    resetEvents();

    // (8) Subresources behind Digest → both load (loader path).
    resp = await page.goto(`${origin}/digest-page`, { waitUntil: 'load', timeout: 15000 });
    eq(resp.status(), 200, 'step8-page-200');
    eq(
      await page.evaluate(() => document.getElementById('t').textContent),
      'authed',
      'step8-script-ran'
    );
    eq(
      await page.evaluate(() => {
        const img = document.getElementById('img');
        return [img.complete, img.naturalWidth];
      }),
      [true, 1],
      'step8-img-loaded'
    );
    eq(hits['/digest-js'], 2, 'step8-js-two-hits');
    eq(hits['/digest-img'], 2, 'step8-img-two-hits');
    resetEvents();

    // (9) POST form submissions behind Digest and Basic →
    // 200 echo pages proving method + body survived the retry.
    await page.goto(`${origin}/form-page`, { waitUntil: 'load', timeout: 15000 });
    let [navResp] = await Promise.all([
      page.waitForNavigation({ waitUntil: 'load', timeout: 15000 }),
      page.evaluate(() => document.getElementById('fd').submit()),
    ]);
    eq(navResp.status(), 200, 'step9a-digest-form-200');
    ok(
      (await page.evaluate(() => document.body.textContent)).includes('method=POST'),
      'step9a-method-post'
    );
    ok(
      (await page.evaluate(() => document.body.textContent)).includes('name=Elfan'),
      'step9a-body-echoed'
    );
    eq(hits['/digest-form'], 2, 'step9a-form-two-hits');
    await page.goto(`${origin}/form-page`, { waitUntil: 'load', timeout: 15000 });
    [navResp] = await Promise.all([
      page.waitForNavigation({ waitUntil: 'load', timeout: 15000 }),
      page.evaluate(() => document.getElementById('fb').submit()),
    ]);
    eq(navResp.status(), 200, 'step9b-basic-form-200');
    ok(
      (await page.evaluate(() => document.body.textContent)).includes('method=POST'),
      'step9b-method-post'
    );
    ok(
      (await page.evaluate(() => document.body.textContent)).includes('name=Elfan'),
      'step9b-body-echoed'
    );
    eq(hits['/basic-form'], 2, 'step9b-form-two-hits');

    console.error('[puppeteer-network-digest-bidi] ALL STEPS OK');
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
