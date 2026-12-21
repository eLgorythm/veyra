// M138 gate — CORS Tier 1 for fetch(), permanent regression.
// Finding: fetch() was same-origin-only (bindings.rs: "cross-origin
// fetch not supported"). M138 adds Origin + the §4.10 CORS check +
// preflight (+ cache) + response-header filtering, fetch() ONLY.
// Fixture: two loopback `http` servers (main origin + second origin,
// different ports — the M137 gate shape). The second-origin server
// serves the CORS fixture paths with the exact headers each check
// needs and COUNTS OPTIONS requests per path (for the cache check).
// Each probe is a separate fetch() in try/catch; the page runs them
// sequentially and writes JSON to #out. The driver combines #out
// with the server-side counters and asserts the 32 checks.
// Exit 0 = all 32 checks pass; exit 1 = failure (summary JSON on stdout).
// M144 (in place): check 9 — the redirect-BACK hop of a tainted
// fetch sends `Origin` (item 2, live Fetch §3.2 step 3: the
// serialized origin is appended on EVERY hop once tainted — there
// is NO `Origin: null` rule). It is driven by a dynamic module
// import, NOT a page fetch(): fetch() carries its own `Origin` in
// the extra headers, re-sent on every hop, so a page fetch would
// pass on the old tree too. The /echo-origin.js target echoes ACAO:
// the import is cors-tainted by the first hop, so its final
// response needs ACAO to pass the module CORS check (M142 sticky
// taint) — the engine was right, the first fixture was wrong.
// Check 10 — a redirect to a credentialed
// URL rejects (item 3, Fetch §4.5 steps 9-10, step-10 shape: the
// target is the MAIN origin, so only the sticky taint blocks it).
// M145 (in place): checks 11-18 — Fetch §4.5 steps 12+13 redirect
// header hygiene. The /echo-headers endpoint (both origins) echoes
// the request the target actually saw (method, body length, body,
// and the headers under test) as JSON, so the page reads the
// observation from the response body. (a) Authorization + X-Custom
// stripped on a cross-origin 302, Accept survives. (b) Same-origin
// 302 control: Authorization survives. (c) POST 303 cross-origin
// -> GET, empty body, no Content-Type, no Authorization. (d) POST
// 302 same-origin -> GET, no Content-Type (step 12 runs
// same-origin too). (e) POST 307 cross-origin stays POST with the
// body intact, Authorization stripped. (f) BiDi-only: Digest
// 401 -> retry -> 302 cross-origin -> Authorization stripped.
// (g) A->B->B' trap: the fetch starts cross-origin but the
// redirect hop itself is same-origin (X->X), so NO strip —
// Authorization survives (catches a `tainted`-based strip).
// (h) Safelisted names survive a cross-origin strip:
// Content-Type text/plain AND application/json (the name-only
// rule — the (name,value) predicate would strip the latter),
// Content-Language too.
// M152 (in place): checks R1-R6 — `Response.redirected` (Fetch §5.5),
// `Response.clone()` (Fetch §5.5 + §2.2.6), and the M144 §5.3 pin (R6:
// no-cors + DEFAULT credentials + redirect-back does NOT attach
// cookies — the taint rule is mode-independent, same as cors mode
// under same-origin mode, M140). R2 uses a FRESH
// redirect chain (/r302-redir2 -> /echo-headers?m152): the old
// /r302-b chain's final response is cached from check 12 and a
// cache-hit HttpResponse carries empty hops. R4's header-mutation
// check is fresh-object identity, not headers.set — Veyra's Headers
// has only get/has (M83), no set.
// Usage: node puppeteer-cors-fetch-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const optionsByPath = {};
const methodByPath = {};
const count = (table, path) => {
  table[path] = (table[path] || 0) + 1;
};

// M151: the last request the X server saw at /nocors-echo
// (the no-cors observation — the page CANNOT read it from
// the opaque response body, so it reads it back through
// /__observed-nocors with a normal cors-mode fetch).
let lastNocors = null;

// M152: the `Cookie` the main server last saw on the
// redirect-BACK hop (/cookie-echo-main); null = never hit (or
// hit with no `Cookie` — the R6 pin asserts the latter).
let lastCookieBack = null;

// M144 check 9: the `Origin` the main server last saw on the
// redirect-BACK module (/echo-origin.js); null = never fetched
// (or fetched with no `Origin` — the M142 behaviour).
let observedRedirectBackOrigin = null;

// M145: read a request body fully (small test bodies only).
const readBody = (req) => new Promise((resolve) => {
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
});
// M145: the /echo-headers observation — what the target actually
// saw. JSON so the page can parse it from the response body;
// `text/html` so a navigation can land on it too (check 16).
const echoHeaders = (req, body) => ({
  method: req.method,
  bodyLen: body.length,
  body,
  authorization: req.headers.authorization ?? null,
  'x-custom': req.headers['x-custom'] ?? null,
  accept: req.headers.accept ?? null,
  'content-type': req.headers['content-type'] ?? null,
  'content-language': req.headers['content-language'] ?? null,
  origin: req.headers.origin ?? null,
});

const main = http.createServer(async (req, res) => {
  const body = await readBody(req);
  const url = new URL(req.url, 'http://127.0.0.1');
  // M145: preflights for the main-origin redirect routes — the
  // (a)/(c)/(e)/(h) fetches START on the main origin and their
  // preflight goes here (the redirect target is the X origin).
  if (req.method === 'OPTIONS') {
    if (url.pathname === '/r302-a') {
      res.writeHead(204, { 'access-control-allow-origin': '*', 'access-control-allow-methods': 'GET', 'access-control-allow-headers': 'Authorization, X-Custom' });
      res.end();
      return;
    }
    if (url.pathname === '/r303-c' || url.pathname === '/r307-e') {
      res.writeHead(204, { 'access-control-allow-origin': '*', 'access-control-allow-methods': 'POST', 'access-control-allow-headers': 'Authorization, Content-Type' });
      res.end();
      return;
    }
    if (url.pathname === '/r302-h') {
      res.writeHead(204, { 'access-control-allow-origin': '*', 'access-control-allow-methods': 'GET', 'access-control-allow-headers': 'Authorization, Content-Type' });
      res.end();
      return;
    }
  }
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml);
    return;
  }
  // M144 check 9: the redirect-BACK target — a module that records
  // the `Origin` its fetch carried, then loads (same-origin with
  // the document, so no CORS check runs on it).
  if (url.pathname === '/echo-origin.js') {
    observedRedirectBackOrigin = req.headers.origin ?? null;
    // The import is cors-tainted by the first hop, so the final
    // response must carry ACAO to pass the module CORS check
    // (M142 sticky taint) — echo the request's Origin. On the
    // old tree no Origin arrives, the ACAO is empty, and the
    // import CORS-fails, so check 9 fails there on BOTH halves.
    res.writeHead(200, {
      'content-type': 'text/javascript',
      'access-control-allow-origin': req.headers.origin ?? '',
    });
    res.end(`export const v = 'rb-ok';\n`);
    return;
  }
  if (url.pathname === '/__observed-redirectback-origin') {
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end(observedRedirectBackOrigin ?? '');
    return;
  }
  // M144 check 10: the step-10 target — a plain same-origin JSON
  // endpoint the credentialed redirect points back to. The fetch
  // must REJECT before ever reaching it.
  if (url.pathname === '/cred-target') {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end('{"cred":1}');
    return;
  }
  // M145: the echo endpoint (main side) + the same-origin
  // redirect routes for checks 12 (b) and 14 (d).
  if (url.pathname === '/echo-headers') {
    res.writeHead(200, { 'content-type': 'text/html', 'access-control-allow-origin': '*' });
    res.end(JSON.stringify(echoHeaders(req, body)));
    return;
  }
  if (url.pathname === '/r302-b' || url.pathname === '/r302-d') {
    res.writeHead(302, { location: '/echo-headers', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
    res.end();
    return;
  }
  // M152 (R2): a FRESH redirect chain with a DISTINCT final
  // URL — /echo-headers?m152 has never been fetched, so the
  // hop cannot be served from cache (a cache-hit response
  // carries empty hops and would read redirected === false).
  if (url.pathname === '/r302-redir2') {
    res.writeHead(302, { location: '/echo-headers?m152', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
    res.end();
    return;
  }
  // M152 (R6): seed a main-origin cookie, echo what the
  // redirect-BACK hop carried, and read the observation back.
  // /cookie-echo-main is no-store so the redirect-back hop
  // cannot be served from the control fetch's cache.
  if (url.pathname === '/set-cookie-main') {
    res.writeHead(200, { 'content-type': 'text/plain', 'set-cookie': 'm152-back=1; Path=/', 'cache-control': 'no-store' });
    res.end('set-ok');
    return;
  }
  if (url.pathname === '/cookie-echo-main') {
    lastCookieBack = req.headers.cookie ?? null;
    res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
    res.end(JSON.stringify({ cookie: lastCookieBack }));
    return;
  }
  if (url.pathname === '/__observed-cookie-back') {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ cookie: lastCookieBack }));
    return;
  }
  // M145: the cross-origin redirect routes for checks 11 (a),
  // 13 (c), 15 (e), 18 (h). The fetch STARTS on the main origin
  // and the redirect goes to the X origin's /echo-headers — the
  // hop IS cross-origin (main -> X), so step 13 strips. (An
  // earlier draft put these routes on the X server, which made
  // the hop X -> X same-origin — no strip per the spec, and the
  // four checks failed on the FIXED tree while (g) passed. The
  // engine was right; the fixture was wrong.)
  if (url.pathname === '/r302-a' || url.pathname === '/r302-h') {
    res.writeHead(302, { location: xOrigin + '/echo-headers', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
    res.end();
    return;
  }
  if (url.pathname === '/r303-c') {
    res.writeHead(303, { location: xOrigin + '/echo-headers', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
    res.end();
    return;
  }
  if (url.pathname === '/r307-e') {
    res.writeHead(307, { location: xOrigin + '/echo-headers', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
    res.end();
    return;
  }
  // M145 check 16 (f), BiDi-only: Digest 401 -> retry -> 302
  // cross-origin. The first request (no valid Digest auth) gets
  // the challenge; the retried request (valid Digest auth) gets
  // the 302 to the x-origin echo. The light check (Digest prefix
  // + username + nonce) is enough here: the first request never
  // carries Authorization, so a valid Digest header proves the
  // M68 retry happened. Full RFC verification lives in the M64
  // Digest gate.
  if (url.pathname === '/auth302') {
    const auth = req.headers.authorization ?? '';
    if (auth.startsWith('Digest ') && auth.includes('username="user"') && auth.includes('nonce="f1nonce"')) {
      res.writeHead(302, { location: xOrigin + '/echo-headers', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
      res.end();
    } else {
      res.writeHead(401, { 'content-type': 'text/html', 'www-authenticate': 'Digest realm="Veyra", nonce="f1nonce", algorithm=MD5, qop="auth", opaque="f1opaque"' });
      res.end('auth required');
    }
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((r) => main.listen(0, '127.0.0.1', r));
const mainOrigin = `http://127.0.0.1:${main.address().port}`;

// The page HTML is served dynamically so the second origin is
// embedded (same shape as the M137 gate's dynamic /entry.js).
let pageHtml = '';
const xorigin = http.createServer(async (req, res) => {
  const body = await readBody(req);
  const url = new URL(req.url, 'http://127.0.0.1');
  const path = url.pathname;
  const method = req.method;
  count(methodByPath, `${method} ${path}`);
  if (method === 'OPTIONS') count(optionsByPath, path);
  const cors = (extra = {}) => ({
    'content-type': 'application/json',
    ...extra,
  });
  // Preflight responses: status 204, Allow-Origin + the
  // Allow-Methods / Allow-Headers each path allows.
  if (method === 'OPTIONS') {
    if (path === '/r302-g') {
      res.writeHead(204, cors({
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'GET',
        'access-control-allow-headers': 'Authorization, X-Custom',
      }));
      res.end();
      return;
    }
    if (path === '/put.json' || path === '/put2.json') {
      res.writeHead(204, cors({
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'PUT',
        'access-control-allow-headers': 'X-Custom',
      }));
      res.end();
      return;
    }
    if (path === '/put-deny.json') {
      res.writeHead(204, cors({
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'GET',
      }));
      res.end();
      return;
    }
    if (path === '/headers.json') {
      res.writeHead(204, cors({
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'POST',
        'access-control-allow-headers': 'X-Custom',
      }));
      res.end();
      return;
    }
    if (path === '/headers-deny.json') {
      res.writeHead(204, cors({
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'POST',
      }));
      res.end();
      return;
    }
    res.writeHead(204, cors({ 'access-control-allow-origin': '*' }));
    res.end();
    return;
  }
  switch (path) {
    case '/allow.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('{"ok":1}');
      return;
    case '/deny.json':
      res.writeHead(200, cors());
      res.end('{"ok":1}');
      return;
    case '/origin-allow.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': mainOrigin }));
      res.end('{"ok":1}');
      return;
    case '/origin-other.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': 'http://127.0.0.1:9' }));
      res.end('{"ok":1}');
      return;
    case '/put2.json':
    case '/put.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('{"put":1}');
      return;
    case '/put-deny.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('{"put":1}');
      return;
    case '/headers.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('{"h":1}');
      return;
    case '/headers-deny.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('{"h":1}');
      return;
    case '/cred-wild.json':
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('{"c":1}');
      return;
    case '/cred.json':
      res.writeHead(200, cors({
        'access-control-allow-origin': mainOrigin,
        'access-control-allow-credentials': 'true',
      }));
      res.end('{"c":1}');
      return;
    case '/cookie-set':
      res.writeHead(200, {
        'content-type': 'application/json',
        'access-control-allow-origin': mainOrigin,
        'access-control-allow-credentials': 'true',
        'set-cookie': 'cors-test=1; Path=/',
      });
      res.end('{"set":1}');
      return;
    case '/cookie-echo': {
      const seen = (req.headers.cookie || '').includes('cors-test=1');
      res.writeHead(200, cors({
        'access-control-allow-origin': mainOrigin,
        'access-control-allow-credentials': 'true',
      }));
      res.end(seen ? 'cookie-seen:yes' : 'cookie-seen:no');
      return;
    }
    case '/filter.json':
      res.writeHead(200, {
        'content-type': 'application/json',
        'access-control-allow-origin': '*',
        'access-control-expose-headers': 'X-Exposed',
        'x-secret': '1',
        'x-exposed': '1',
      });
      res.end('{"f":1}');
      return;
    case '/hop-a.js':
      // M144 check 9, hop 1: cross-origin, 302 to /hop-b.js.
      // ACAO `*`: the module CORS check runs on EVERY tainted
      // hop (M142 §2.5), including redirect responses.
      res.writeHead(302, { location: '/hop-b.js', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
      res.end();
      return;
    case '/hop-b.js':
      // M144 check 9, hop 2: still cross-origin, 302 BACK to the
      // main origin's /echo-origin.js (the redirect-back hop).
      // ACAO `*` for the same per-hop reason (mode is the
      // default same-origin, so `*` passes).
      res.writeHead(302, { location: mainOrigin + '/echo-origin.js', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
      res.end();
      return;
    case '/redirect-cred':
      // M144 check 10: 302 to a URL with embedded credentials on
      // the MAIN origin (same-origin target — Fetch §4.5 step 10:
      // only the sticky taint blocks it).
      res.writeHead(302, { location: mainOrigin.replace('http://', 'http://user:pass@') + '/cred-target', 'cache-control': 'no-store' });
      res.end();
      return;
    case '/echo-headers':
      // M145: the echo endpoint (x-origin side) — what the
      // target actually saw. `text/html` so a navigation can
      // land on it too (check 16).
      res.writeHead(200, { 'content-type': 'text/html', 'access-control-allow-origin': '*' });
      res.end(JSON.stringify(echoHeaders(req, body)));
      return;
    case '/nocors-echo':
      // M151: the no-cors observation point. Records what the
      // target actually saw (the opaque response carries no
      // body, so the page reads the observation back via
      // /__observed-nocors). ACAO `*` is irrelevant for the
      // opaque response itself.
      lastNocors = echoHeaders(req, body);
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end('{"ok":1}');
      return;
    case '/__observed-nocors':
      // M151: the recorded /nocors-echo observation, served
      // with ACAO `*` so the page can read it with a normal
      // cors-mode fetch.
      res.writeHead(200, cors({ 'access-control-allow-origin': '*' }));
      res.end(JSON.stringify(lastNocors ?? {}));
      return;
    case '/r302-nocors':
      // M151: 302 to this server's own /allow.json — the
      // no-cors fetch must FOLLOW it and still resolve opaque.
      res.writeHead(302, { location: '/allow.json', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
      res.end();
      return;
    case '/r302-cookie-back':
      // M152 (R6): 302 BACK to the main origin's
      // /cookie-echo-main — the redirect-back hop. ACAO `*`
      // is irrelevant (no-cors fetch, no CORS check runs).
      res.writeHead(302, { location: mainOrigin + '/cookie-echo-main', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
      res.end();
      return;
    case '/r302-g':
      // M145 (g): 302 to this server's own /echo-headers. The
      // FETCH starts cross-origin, but this hop is X -> X (same
      // origin), so no strip — the trap.
      res.writeHead(302, { location: '/echo-headers', 'access-control-allow-origin': '*', 'cache-control': 'no-store' });
      res.end();
      return;
    default:
      res.writeHead(404, { 'content-type': 'text/plain' });
      res.end('not found');
  }
});
await new Promise((r) => xorigin.listen(0, '127.0.0.1', r));
const xOrigin = `http://127.0.0.1:${xorigin.address().port}`;

pageHtml =
  '<!DOCTYPE html><html><head><title>CORS Fetch Page</title></head><body>' +
  '<div id="out">unset</div>' +
  '<script>' +
  'const X = ' + JSON.stringify(xOrigin) + ';' +
  'const out = window.__out = {};' +
  'const write = () => { document.getElementById("out").textContent = JSON.stringify(out); };' +
  'const run = async () => {' +
  // 1. Simple cross-origin GET, Allow-Origin: *.
  'try { const r = await fetch(X + "/allow.json"); const t = await r.text(); out.lib = { ok: true, body: t, type: r.type }; }' +
  'catch (e) { out.lib = { ok: false, name: e.name, message: e.message }; } write();' +
  // 2. Cross-origin GET, NO Allow-Origin -> rejects.
  'try { await fetch(X + "/deny.json"); out.deny = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.deny = { ok: true, name: e.name, message: e.message }; } write();' +
  // 3. Allow-Origin: main origin resolves; other origin rejects.
  'try { const r = await fetch(X + "/origin-allow.json"); const t = await r.text();' +
  'let other; try { await fetch(X + "/origin-other.json"); other = { ok: false }; }' +
  'catch (e) { other = { ok: true, name: e.name, message: e.message }; }' +
  'out.origin = { ok: true, body: t, other }; }' +
  'catch (e) { out.origin = { ok: false, name: e.name, message: e.message }; } write();' +
  // 4. Preflight: PUT with Allow-Methods: PUT resolves.
  'try { const r = await fetch(X + "/put.json", { method: "PUT" }); const t = await r.text(); out.put = { ok: true, body: t }; }' +
  'catch (e) { out.put = { ok: false, name: e.name, message: e.message }; } write();' +
  // 5. Preflight: PUT with Allow-Methods: GET only rejects.
  'try { await fetch(X + "/put-deny.json", { method: "PUT" }); out.putdeny = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.putdeny = { ok: true, name: e.name, message: e.message }; } write();' +
  // 6. Preflight + header: POST with X-Custom, Allow-Headers present vs absent.
  'try { const r = await fetch(X + "/headers.json", { method: "POST", headers: { "X-Custom": "1" } }); const t = await r.text();' +
  'let second; try { await fetch(X + "/headers-deny.json", { method: "POST", headers: { "X-Custom": "1" } }); second = { ok: false }; }' +
  'catch (e) { second = { ok: true, name: e.name, message: e.message }; }' +
  'out.headers = { ok: true, body: t, second }; }' +
  'catch (e) { out.headers = { ok: false, name: e.name, message: e.message }; } write();' +
  // 7. Credentials: include + Allow-Origin: * rejects; include +
  // specific origin + Allow-Credentials: true resolves; and the
  // cookie set by /cookie-set arrives at /cookie-echo.
  'try { let wild; try { await fetch(X + "/cred-wild.json", { credentials: "include" }); wild = { ok: false }; }' +
  'catch (e) { wild = { ok: true, name: e.name, message: e.message }; }' +
  'const r = await fetch(X + "/cred.json", { credentials: "include" }); const t = await r.text();' +
  'await fetch(X + "/cookie-set", { credentials: "include" });' +
  'const r2 = await fetch(X + "/cookie-echo", { credentials: "include" }); const echo = await r2.text();' +
  'out.cred = { ok: true, wild, body: t, echo }; }' +
  'catch (e) { out.cred = { ok: false, name: e.name, message: e.message }; } write();' +
  // 8. Filtering + cache: X-Secret hidden, X-Exposed visible; a
  // second identical PUT reuses the preflight cache (no 2nd OPTIONS).
  // Check 8 uses its OWN path (/put2.json): check 4 asserts PUT /put.json === 1
  // against the FINAL counters, so sharing the path made 4 and 8 unpassable
  // together (M138 gate correction — the engine was right, the gate counted wrong).
  'try { const r = await fetch(X + "/filter.json");' +
  'const secret = r.headers.get("X-Secret"); const exposed = r.headers.get("X-Exposed");' +
  'const r2a = await fetch(X + "/put2.json", { method: "PUT" }); await r2a.text();' +
  'const r2 = await fetch(X + "/put2.json", { method: "PUT" }); const t2 = await r2.text();' +
  'out.filter = { ok: true, secret, exposed, body2: t2 }; }' +
  'catch (e) { out.filter = { ok: false, name: e.name, message: e.message }; } write();' +
  // 9. Redirect-back (M144 item 2): a dynamic import whose chain
  // is X /hop-a.js -> X /hop-b.js -> main /echo-origin.js. The
  // final hop is same-origin, but the fetch is tainted, so it
  // must carry Origin == main origin. Driven by import(), not
  // fetch(): fetch() re-sends its own Origin per hop (see the
  // header note), which would pass on the old tree too.
  'try { const m = await import(X + "/hop-a.js"); out.redirectBack = { ok: true, value: m.v }; }' +
  'catch (e) { out.redirectBack = { ok: false, name: e.name, message: e.message }; } write();' +
  // 10. Credentialed redirect (M144 item 3): X /redirect-cred
  // 302s to http://user:pass@<main>/cred-target — a cors-mode
  // fetch must reject with a network error (TypeError).
  'try { await fetch(X + "/redirect-cred"); out.credRedirect = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.credRedirect = { ok: true, name: e.name, message: e.message }; } write();' +
  // 11. (a) Strip on a cross-origin 302: fetch() + Authorization
  // + X-Custom + Accept -> MAIN /r302-a 302s to the X echo:
  // Authorization + X-Custom absent, Accept present. The fetch
  // starts on main, so the hop main -> X IS cross-origin.
  'try { const r = await fetch("/r302-a", { headers: { "Authorization": "Bearer a", "X-Custom": "1", "Accept": "text/html" } }); const t = await r.text(); out.stripA = { ok: true, echo: JSON.parse(t) }; }' +
  'catch (e) { out.stripA = { ok: false, name: e.name, message: e.message }; } write();' +
  // 12. (b) Same-origin control: Authorization survives a
  // same-origin 302.
  'try { const r = await fetch("/r302-b", { headers: { "Authorization": "Bearer b" } }); const t = await r.text(); out.stripB = { ok: true, echo: JSON.parse(t) }; }' +
  'catch (e) { out.stripB = { ok: false, name: e.name, message: e.message }; } write();' +
  // 13. (c) POST 303 cross-origin -> GET, empty body, no
  // Content-Type, no Authorization. MAIN /r303-c 303s to X echo.
  'try { const r = await fetch("/r303-c", { method: "POST", headers: { "Authorization": "Bearer c", "Content-Type": "application/x-www-form-urlencoded" }, body: "hello=1" }); const t = await r.text(); out.stripC = { ok: true, echo: JSON.parse(t) }; }' +
  'catch (e) { out.stripC = { ok: false, name: e.name, message: e.message }; } write();' +
  // 14. (d) POST 302 same-origin -> GET, no Content-Type (step 12
  // runs same-origin too).
  'try { const r = await fetch("/r302-d", { method: "POST", headers: { "Content-Type": "application/x-www-form-urlencoded" }, body: "hello=1" }); const t = await r.text(); out.stripD = { ok: true, echo: JSON.parse(t) }; }' +
  'catch (e) { out.stripD = { ok: false, name: e.name, message: e.message }; } write();' +
  // 15. (e) POST 307 cross-origin -> stays POST, body intact,
  // Authorization stripped (step 13 only). MAIN /r307-e 307s to
  // X echo.
  'try { const r = await fetch("/r307-e", { method: "POST", headers: { "Authorization": "Bearer e", "Content-Type": "application/x-www-form-urlencoded" }, body: "hello=1" }); const t = await r.text(); out.stripE = { ok: true, echo: JSON.parse(t) }; }' +
  'catch (e) { out.stripE = { ok: false, name: e.name, message: e.message }; } write();' +
  // 17. (g) A->B->B' trap: the fetch starts cross-origin, but the
  // redirect hop itself is X -> X (same origin), so NO strip —
  // Authorization + X-Custom survive.
  'try { const r = await fetch(X + "/r302-g", { headers: { "Authorization": "Bearer g", "X-Custom": "1" } }); const t = await r.text(); out.stripG = { ok: true, echo: JSON.parse(t) }; }' +
  'catch (e) { out.stripG = { ok: false, name: e.name, message: e.message }; } write();' +
  // 18. (h) Safelisted names survive a cross-origin strip:
  // Content-Type text/plain AND application/json (the name-only
  // rule), Content-Language too; Authorization goes. MAIN
  // /r302-h 302s to X echo.
  'try { const r1 = await fetch("/r302-h", { headers: { "Authorization": "Bearer h", "Content-Type": "text/plain", "Content-Language": "en" } }); const t1 = await r1.text();' +
  'const r2 = await fetch("/r302-h", { headers: { "Authorization": "Bearer h", "Content-Type": "application/json" } }); const t2 = await r2.text();' +
  'out.stripH = { ok: true, echo1: JSON.parse(t1), echo2: JSON.parse(t2) }; }' +
  'catch (e) { out.stripH = { ok: false, name: e.name, message: e.message }; } write();' +
  // 19. (M151) no-cors cross-origin 200 -> opaque filtered
  // response: type opaque, status 0, ok false, url "", empty
  // headers, text() "", json() throws SyntaxError.
  'try { const r = await fetch(X + "/allow.json", { mode: "no-cors" }); const t = await r.text();' +
  'let j = ""; try { await r.json(); } catch (e) { j = e.name; }' +
  'out.nc1 = { ok: true, type: r.type, status: r.status, okFlag: r.ok, url: r.url, statusText: r.statusText, text: t, jsonErr: j, ct: r.headers.get("Content-Type") }; }' +
  'catch (e) { out.nc1 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 20. (M151) no-cors SAME-origin -> basic, body + headers
  // intact (Fetch §4.1 step 12 rule 1 — the trap: opaque is
  // cross-origin only).
  'try { const r = await fetch("/echo-headers", { mode: "no-cors" }); const t = await r.text();' +
  'out.nc2 = { ok: true, type: r.type, status: r.status, echo: JSON.parse(t), ct: r.headers.get("content-type") }; }' +
  'catch (e) { out.nc2 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 21. (M151) no-cors + PUT -> TypeError at construction
  // (Fetch §5.4 step 32) — no PUT ever reaches the server.
  'try { await fetch(X + "/allow.json", { method: "PUT", mode: "no-cors" }); out.nc3 = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.nc3 = { ok: true, name: e.name, message: e.message }; } write();' +
  // 22. (M151) no-cors + X-Custom + Authorization -> dropped
  // by the request-no-cors guard; Accept (safelisted)
  // survives. Observed server-side via /__observed-nocors
  // (the opaque response carries no body).
  'try { await fetch(X + "/nocors-echo", { mode: "no-cors", headers: { "X-Custom": "1", "Authorization": "Bearer n", "Accept": "text/html" } });' +
  'const o = await (await fetch(X + "/__observed-nocors")).json(); out.nc4 = { ok: true, obs: o }; }' +
  'catch (e) { out.nc4 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 23. (M151) no-cors + Content-Type application/json ->
  // dropped (the body still arrives); text/plain survives.
  'try { await fetch(X + "/nocors-echo", { mode: "no-cors", method: "POST", headers: { "Content-Type": "application/json" }, body: "x" });' +
  'const o1 = await (await fetch(X + "/__observed-nocors")).json();' +
  'await fetch(X + "/nocors-echo", { mode: "no-cors", method: "POST", headers: { "Content-Type": "text/plain" }, body: "y" });' +
  'const o2 = await (await fetch(X + "/__observed-nocors")).json();' +
  'out.nc5 = { ok: true, obs1: o1, obs2: o2 }; }' +
  'catch (e) { out.nc5 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 24. (M151) no-cors + redirect manual -> network error
  // (Fetch §4.1 step 12 rule 5) — before any fetch.
  'try { await fetch(X + "/allow.json", { mode: "no-cors", redirect: "manual" }); out.nc6 = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.nc6 = { ok: true, name: e.name, message: e.message }; } write();' +
  // 25. (M151) no-cors cross-origin redirect -> followed and
  // still opaque (the redirect target's GET proves the hop
  // was followed — see the driver count).
  'try { const r = await fetch(X + "/r302-nocors", { mode: "no-cors" }); out.nc7 = { ok: true, type: r.type, status: r.status }; }' +
  'catch (e) { out.nc7 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 26. (M151) no-cors + credentials include + cross-origin
  // 200 -> opaque, status 0 (no CORS check runs for opaque).
  'try { const r = await fetch(X + "/cred.json", { mode: "no-cors", credentials: "include" }); out.nc8 = { ok: true, type: r.type, status: r.status }; }' +
  'catch (e) { out.nc8 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 27/26. (M152 R1) Direct same-origin fetch -> redirected
  // === false, url is the fetched URL.
  'try { const r = await fetch("/echo-headers"); out.rdir1 = { ok: true, redirected: r.redirected, url: r.url, type: r.type, status: r.status }; }' +
  'catch (e) { out.rdir1 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 28/27. (M152 R2) Fetch through the FRESH redirect chain
  // (/r302-redir2 -> /echo-headers?m152) -> redirected ===
  // true, url is the final URL.
  'try { const r = await fetch("/r302-redir2"); out.rdir2 = { ok: true, redirected: r.redirected, url: r.url }; }' +
  'catch (e) { out.rdir2 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 29/28. (M152 R3) no-cors cross-origin redirect -> still
  // opaque, redirected === false (the opaque URL list is « »,
  // even when hops were followed).
  'try { const r = await fetch(X + "/r302-nocors", { mode: "no-cors" }); out.rdir3 = { ok: true, type: r.type, status: r.status, url: r.url, redirected: r.redirected }; }' +
  'catch (e) { out.rdir3 = { ok: false, name: e.name, message: e.message }; } write();' +
  // 30/29. (M152 R4) clone() on a basic response: identical
  // status/statusText/url/type/redirected/headers, same text;
  // the ORIGINAL stays readable after the clone; the clone's
  // headers are a FRESH object (identity, not set — Veyra's
  // Headers has no set method).
  'try { const r = await fetch("/echo-headers"); const c = r.clone(); const cc = c.clone();' +
  'const t0 = await r.text(); const t1 = await c.text(); const t2 = await cc.text();' +
  'out.cloneBasic = { ok: true, status: r.status, statusText: r.statusText, url: r.url, type: r.type, redirected: r.redirected, ct: r.headers.get("content-type"), cStatus: c.status, cUrl: c.url, cType: c.type, cRedirected: c.redirected, cCt: c.headers.get("content-type"), headersDistinct: r.headers !== c.headers, textEq: t0 === t1 && t1 === t2 }; }' +
  'catch (e) { out.cloneBasic = { ok: false, name: e.name, message: e.message }; } write();' +
  // 31/30. (M152 R5) clone() on an opaque response: type
  // opaque, status 0, url "", redirected false; cloning the
  // clone works.
  'try { const r = await fetch(X + "/allow.json", { mode: "no-cors" }); const c = r.clone(); const cc = c.clone();' +
  'out.cloneOpaque = { ok: true, type: r.type, status: r.status, url: r.url, redirected: r.redirected, cType: c.type, cStatus: c.status, cUrl: c.url, cRedirected: c.redirected, ccType: cc.type }; }' +
  'catch (e) { out.cloneOpaque = { ok: false, name: e.name, message: e.message }; } write();' +
  // 32/31. (M152 R6) §5.3 pin: no-cors + DEFAULT
  // credentials + redirect-back does NOT attach cookies —
  // the taint rule is mode-independent (no-cors behaves like
  // cors under same-origin mode). CORRECTED 2026-11-30: the
  // plan's `include` variant was wrong — Fetch §4.6 step 3
  // (M140 eval §7.5, verbatim) makes `include` attach
  // ALWAYS, so an include-mode pin asserting NO cookie
  // contradicts the spec and the (correct) engine. The
  // include run is the no-over-blocking evidence instead
  // (see the eval). Seed a main-origin cookie, CONTROL that
  // it is in the jar (direct same-origin fetch must see it —
  // so the pin cannot pass vacuously), then fetch X
  // /r302-cookie-back (302 BACK to main /cookie-echo-main)
  // and read the observation: the redirect-back hop must
  // carry NO Cookie.
  'try { await fetch("/set-cookie-main", { credentials: "include" });' +
  'await fetch("/cookie-echo-main", { credentials: "include" });' +
  'const obs1 = await (await fetch("/__observed-cookie-back")).json();' +
  'const rb = await fetch(X + "/r302-cookie-back", { mode: "no-cors" });' +
  'const obs2 = await (await fetch("/__observed-cookie-back")).json();' +
  'out.ncBack = { ok: true, control: obs1, back: obs2, rbType: rb.type }; }' +
  'catch (e) { out.ncBack = { ok: false, name: e.name, message: e.message }; } write();' +
  '}; run();' +
  '</script>' +
  '</body></html>';

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[cors-fetch-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(t); resolve(m[1]); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  // Every evaluate races a 10 s watchdog so a hung engine fails the
  // check instead of hanging the gate. NOTE (negctl): checks 2/5 must
  // fail on the unmodified tree BECAUSE the throw is the wrong one —
  // the old tree rejects with "cross-origin fetch not supported",
  // which CONTAINS "not supported", so the message guards below fail.
  const evalSafe = async (fn) => {
    try {
      const value = await Promise.race([
        page.evaluate(fn),
        new Promise((_, rej) => setTimeout(() => rej(new Error('evaluate watchdog 10s')), 10_000)),
      ]);
      return { ok: true, value };
    } catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  const waitOut = async (keys) => {
    let out = null;
    for (let i = 0; i < 100 && out === null; i++) {
      const r = await evalSafe(() => document.getElementById('out').textContent);
      if (r.ok && typeof r.value === 'string' && r.value.startsWith('{')) {
        try {
          const parsed = JSON.parse(r.value);
          if (keys.every((k) => Object.prototype.hasOwnProperty.call(parsed, k))) out = parsed;
        } catch { out = null; }
      }
      if (out === null) await new Promise((res) => setTimeout(res, 100));
    }
    return out || {};
  };

  await page.goto(`${mainOrigin}/page`);
  const o = await waitOut(['lib', 'deny', 'origin', 'put', 'putdeny', 'headers', 'cred', 'filter', 'redirectBack', 'credRedirect', 'stripA', 'stripB', 'stripC', 'stripD', 'stripE', 'stripG', 'stripH', 'nc1', 'nc2', 'nc3', 'nc4', 'nc5', 'nc6', 'nc7', 'nc8', 'rdir1', 'rdir2', 'rdir3', 'cloneBasic', 'cloneOpaque', 'ncBack']);
  const fail = (detail) => `out=${JSON.stringify(o).slice(0, 500)}${detail ? ' ' + detail : ''}`;

  // 1. Simple cross-origin GET, Allow-Origin: * -> resolves, type 'cors'.
  check("1 simple GET Allow-Origin * resolves, type cors",
    o.lib?.ok === true && o.lib.body === '{"ok":1}' && o.lib.type === 'cors',
    fail());
  // 2. No Allow-Origin -> rejects with the CORS-check message (never "not supported").
  check("2 no Allow-Origin rejects, CORS check failed",
    o.deny?.ok === true && o.deny.name === 'TypeError'
      && String(o.deny.message).includes('CORS check failed')
      && !String(o.deny.message).includes('not supported'),
    fail());
  // 3. Allow-Origin: main origin resolves; other origin rejects.
  check("3 Allow-Origin main resolves, other rejects",
    o.origin?.ok === true && o.origin.body === '{"ok":1}'
      && o.origin.other?.ok === true && o.origin.other.name === 'TypeError'
      && !String(o.origin.other.message).includes('not supported'),
    fail());
  // 4. Preflight PUT resolves; exactly 1 OPTIONS + 1 PUT seen.
  check("4 preflight PUT resolves, 1 OPTIONS + 1 PUT",
    o.put?.ok === true && o.put.body === '{"put":1}'
      && (optionsByPath['/put.json'] || 0) === 1
      && (methodByPath['PUT /put.json'] || 0) === 1,
    fail(`OPTIONS /put.json=${optionsByPath['/put.json'] || 0} PUT=${methodByPath['PUT /put.json'] || 0}`));
  // 5. Preflight PUT with Allow-Methods: GET only -> preflight failure (distinct message).
  check("5 preflight PUT denied rejects, preflight failed",
    o.putdeny?.ok === true && o.putdeny.name === 'TypeError'
      && String(o.putdeny.message).includes('CORS preflight failed')
      && !String(o.putdeny.message).includes('not supported'),
    fail());
  // 6. POST with X-Custom resolves when Allow-Headers lists it, rejects without.
  check("6 POST X-Custom resolves with Allow-Headers, rejects without",
    o.headers?.ok === true && o.headers.body === '{"h":1}'
      && o.headers.second?.ok === true && o.headers.second.name === 'TypeError'
      && String(o.headers.second.message).includes('CORS preflight failed'),
    fail());
  // 7. Credentials: include + * rejects; include + specific origin +
  // Allow-Credentials resolves; the cookie arrives at /cookie-echo.
  check("7 credentials include: * rejects, specific + Allow-Credentials resolves, cookie arrives",
    o.cred?.ok === true
      && o.cred.wild?.ok === true && o.cred.wild.name === 'TypeError'
      && !String(o.cred.wild.message).includes('not supported')
      && o.cred.body === '{"c":1}' && o.cred.echo === 'cookie-seen:yes',
    fail());
  // 8. Filtering: X-Secret hidden, X-Exposed visible; second PUT
  // reuses the preflight cache (OPTIONS count stays 1, PUT count 2).
  check("8 filtering + cache: X-Secret null, X-Exposed visible, no 2nd OPTIONS",
    o.filter?.ok === true && o.filter.secret === null && o.filter.exposed === '1'
      && o.filter.body2 === '{"put":1}'
      && (optionsByPath['/put2.json'] || 0) === 1
      && (methodByPath['PUT /put2.json'] || 0) === 2,
    fail(`OPTIONS /put2.json=${optionsByPath['/put2.json'] || 0} PUT=${methodByPath['PUT /put2.json'] || 0}`));
  // 9. Redirect-back: the module chain resolves AND the final
  // (redirect-back) hop carried Origin == main origin. Read from
  // the node side (the page cannot read a module fetch's request
  // headers). FAILS on the old tree: the module loads, but the
  // recorded Origin is '' (no Origin on the redirect-back hop).
  let observedRb = null;
  try {
    observedRb = await fetch(`${mainOrigin}/__observed-redirectback-origin`).then((r) => r.text());
  } catch (e) { observedRb = 'fetch-error:' + (e?.message ?? String(e)); }
  check("9 redirect-back hop sends Origin == main origin",
    o.redirectBack?.ok === true && o.redirectBack.value === 'rb-ok'
      && observedRb === mainOrigin,
    fail(`observedRb=${JSON.stringify(observedRb)} mainOrigin=${mainOrigin}`));
  // 10. Credentialed redirect rejects (Fetch §4.5 steps 9-10).
  // On the old tree the redirect is followed (userinfo stripped)
  // and the fetch resolves, so this check FAILS there by design.
  check("10 redirect to credentialed URL rejects, embedded credentials",
    o.credRedirect?.ok === true && o.credRedirect.name === 'TypeError'
      && String(o.credRedirect.message).includes('CredentialedRedirect'),
    fail());
  // 11. (a) Strip on a cross-origin 302 (M145 step 13):
  // Authorization + X-Custom gone, Accept (safelisted) present.
  check("11 cross-origin 302 strips Authorization + X-Custom, Accept survives",
    o.stripA?.ok === true && o.stripA.echo?.authorization === null
      && o.stripA.echo?.['x-custom'] === null
      && o.stripA.echo?.accept === 'text/html',
    fail());
  // 12. (b) Same-origin 302 control: Authorization survives.
  check("12 same-origin 302 keeps Authorization",
    o.stripB?.ok === true && o.stripB.echo?.authorization === 'Bearer b',
    fail());
  // 13. (c) POST 303 cross-origin -> GET, empty body, no
  // Content-Type, no Authorization (M145 step 12 + 13).
  check("13 POST 303 cross-origin -> GET, empty body, no Content-Type, no Authorization",
    o.stripC?.ok === true && o.stripC.echo?.method === 'GET'
      && o.stripC.echo?.bodyLen === 0 && o.stripC.echo?.body === ''
      && o.stripC.echo?.['content-type'] === null
      && o.stripC.echo?.authorization === null,
    fail());
  // 14. (d) POST 302 same-origin -> GET, no Content-Type
  // (step 12 runs same-origin too).
  check("14 POST 302 same-origin -> GET, no Content-Type",
    o.stripD?.ok === true && o.stripD.echo?.method === 'GET'
      && o.stripD.echo?.bodyLen === 0 && o.stripD.echo?.body === ''
      && o.stripD.echo?.['content-type'] === null,
    fail());
  // 15. (e) POST 307 cross-origin stays POST with the body
  // intact, Authorization stripped (step 13 only — step 12
  // does not apply to 307).
  check("15 POST 307 cross-origin stays POST, body intact, Authorization stripped",
    o.stripE?.ok === true && o.stripE.echo?.method === 'POST'
      && o.stripE.echo?.bodyLen === 7 && o.stripE.echo?.body === 'hello=1'
      && o.stripE.echo?.['content-type'] === 'application/x-www-form-urlencoded'
      && o.stripE.echo?.authorization === null,
    fail());
  // 16. (f) Digest 401 -> retry -> 302 cross-origin ->
  // Authorization stripped (BiDi-only — CDP has no auth stage).
  // Node-side: the navigation leaves /page AFTER #out was
  // collected, so checks 11-15 + 17-18 (all read from `o`)
  // are unaffected.
  let stripF = null;
  try {
    await page.authenticate({ username: 'user', password: 'pass' });
    await page.goto(`${mainOrigin}/auth302`);
    const bodyText = await page.evaluate(() => document.body.textContent);
    stripF = { ok: true, echo: JSON.parse(bodyText) };
    await page.authenticate(null);
  } catch (e) { stripF = { ok: false, name: e?.name, message: e?.message ?? String(e) }; }
  check("16 Digest retry + cross-origin 302 strips Authorization",
    stripF?.ok === true && stripF.echo?.authorization === null,
    fail(`stripF=${JSON.stringify(stripF)}`));
  // 17. (g) A->B->B' trap: the fetch starts cross-origin but
  // the redirect hop is X -> X (same origin), so NO strip —
  // Authorization + X-Custom survive. Catches a `tainted`-
  // based strip (tainted is true from hop 1).
  check("17 A->B->B' trap: same-origin hop keeps Authorization + X-Custom",
    o.stripG?.ok === true && o.stripG.echo?.authorization === 'Bearer g'
      && o.stripG.echo?.['x-custom'] === '1',
    fail());
  // 18. (h) Safelisted names survive a cross-origin strip:
  // Content-Type text/plain AND application/json (the
  // name-only rule — the (name,value) predicate would strip
  // the latter), Content-Language too; Authorization goes.
  check("18 safelisted names survive cross-origin strip: Content-Type text/plain + application/json, Content-Language",
    o.stripH?.ok === true
      && o.stripH.echo1?.['content-type'] === 'text/plain'
      && o.stripH.echo1?.['content-language'] === 'en'
      && o.stripH.echo1?.authorization === null
      && o.stripH.echo2?.['content-type'] === 'application/json'
      && o.stripH.echo2?.authorization === null,
    fail());
  // 19. (M151) no-cors cross-origin 200 -> opaque filtered
  // response: type opaque, status 0, ok false, url "", empty
  // headers, text() "", json() throws SyntaxError. On the old
  // tree the fetch rejects with "not supported yet".
  check("19 no-cors cross-origin 200 resolves opaque: type opaque, status 0, ok false, url '', headers empty, text '', json SyntaxError",
    o.nc1?.ok === true && o.nc1.type === 'opaque' && o.nc1.status === 0
      && o.nc1.okFlag === false && o.nc1.url === '' && o.nc1.statusText === ''
      && o.nc1.text === '' && o.nc1.jsonErr === 'SyntaxError' && o.nc1.ct === null,
    fail());
  // 20. (M151) no-cors SAME-origin -> basic, body + headers
  // intact (Fetch §4.1 step 12 rule 1). A build that returns
  // opaque for same-origin fails here by design.
  check("20 no-cors same-origin resolves basic, body + headers intact",
    o.nc2?.ok === true && o.nc2.type === 'basic' && o.nc2.status === 200
      && o.nc2.echo?.method === 'GET' && o.nc2.ct === 'text/html',
    fail());
  // 21. (M151) no-cors + PUT -> TypeError at construction,
  // and no PUT reaches the server (methodByPath proves it).
  check("21 no-cors + PUT rejects TypeError, no PUT sent",
    o.nc3?.ok === true && o.nc3.name === 'TypeError'
      && String(o.nc3.message).includes('CORS-safelisted methods')
      && (methodByPath['PUT /allow.json'] || 0) === 0,
    fail(`PUT /allow.json=${methodByPath['PUT /allow.json'] || 0}`));
  // 22. (M151) no-cors guard drops X-Custom + Authorization;
  // Accept (safelisted) survives. Observed server-side.
  check("22 no-cors guard drops X-Custom + Authorization, Accept survives",
    o.nc4?.ok === true && o.nc4.obs?.['x-custom'] === null
      && o.nc4.obs?.authorization === null
      && o.nc4.obs?.accept === 'text/html',
    fail());
  // 23. (M151) no-cors + Content-Type application/json ->
  // dropped (body still arrives); text/plain survives.
  check("23 no-cors Content-Type application/json dropped (body arrives), text/plain survives",
    o.nc5?.ok === true && o.nc5.obs1?.['content-type'] === null
      && o.nc5.obs1?.body === 'x'
      && o.nc5.obs2?.['content-type'] === 'text/plain'
      && o.nc5.obs2?.body === 'y',
    fail());
  // 24. (M151) no-cors + redirect manual -> network error
  // (Fetch §4.1 step 12 rule 5).
  check("24 no-cors + redirect manual rejects, redirect mode must be follow",
    o.nc6?.ok === true && o.nc6.name === 'TypeError'
      && String(o.nc6.message).includes('follow'),
    fail());
  // 25. (M151) no-cors cross-origin redirect -> followed and
  // still opaque. The /allow.json GET count is 5 (check 1 +
  // check 19 + this redirect's target + M152 R3's redirect +
  // M152 R5's direct fetch) — if a 302 itself were returned
  // as opaque without following, it would be 3.
  check("25 no-cors cross-origin redirect followed, still opaque",
    o.nc7?.ok === true && o.nc7.type === 'opaque' && o.nc7.status === 0
      && (methodByPath['GET /allow.json'] || 0) === 5,
    fail(`GET /allow.json=${methodByPath['GET /allow.json'] || 0}`));
  // 26. (M151) no-cors + credentials include + cross-origin
  // 200 -> opaque, status 0 (no CORS check runs for opaque).
  check("26 no-cors + credentials include cross-origin 200 resolves opaque",
    o.nc8?.ok === true && o.nc8.type === 'opaque' && o.nc8.status === 0,
    fail());

  // 27. (M152 R1) Direct same-origin fetch -> redirected
  // === false, url is the fetched URL. On the old tree
  // `redirected` is undefined, so this FAILS there by design.
  check("27 direct same-origin fetch: redirected false, url is the fetched URL",
    o.rdir1?.ok === true && o.rdir1.redirected === false
      && o.rdir1.url === mainOrigin + '/echo-headers'
      && o.rdir1.type === 'basic' && o.rdir1.status === 200,
    fail());
  // 28. (M152 R2) Redirect chain -> redirected === true,
  // url is the final URL.
  check("28 redirect chain: redirected true, url is the final URL",
    o.rdir2?.ok === true && o.rdir2.redirected === true
      && o.rdir2.url === mainOrigin + '/echo-headers?m152',
    fail());
  // 29. (M152 R3) no-cors cross-origin redirect -> still
  // opaque, redirected === false (URL list « »).
  check("29 no-cors cross-origin redirect: still opaque, redirected false",
    o.rdir3?.ok === true && o.rdir3.type === 'opaque' && o.rdir3.status === 0
      && o.rdir3.url === '' && o.rdir3.redirected === false,
    fail());
  // 30. (M152 R4) clone() on a basic response preserves
  // everything; the original stays readable; the clone's
  // headers are a fresh object.
  check("30 clone() basic: identical status/statusText/url/type/redirected/headers/text, fresh headers object",
    o.cloneBasic?.ok === true && o.cloneBasic.status === 200
      && o.cloneBasic.statusText === 'OK'
      && o.cloneBasic.url === mainOrigin + '/echo-headers'
      && o.cloneBasic.type === 'basic' && o.cloneBasic.redirected === false
      && o.cloneBasic.ct === 'text/html'
      && o.cloneBasic.cStatus === 200 && o.cloneBasic.cUrl === mainOrigin + '/echo-headers'
      && o.cloneBasic.cType === 'basic' && o.cloneBasic.cRedirected === false
      && o.cloneBasic.cCt === 'text/html'
      && o.cloneBasic.headersDistinct === true && o.cloneBasic.textEq === true,
    fail());
  // 31. (M152 R5) clone() on an opaque response preserves
  // the opaque shape; cloning the clone works.
  check("31 clone() opaque: type opaque, status 0, url '', redirected false, clone of clone works",
    o.cloneOpaque?.ok === true && o.cloneOpaque.type === 'opaque'
      && o.cloneOpaque.status === 0 && o.cloneOpaque.url === ''
      && o.cloneOpaque.redirected === false
      && o.cloneOpaque.cType === 'opaque' && o.cloneOpaque.cStatus === 0
      && o.cloneOpaque.cUrl === '' && o.cloneOpaque.cRedirected === false
      && o.cloneOpaque.ccType === 'opaque',
    fail());
  // 32. (M152 R6) §5.3 pin (default credentials): the control
  // proves the cookie IS in the jar; the redirect-back hop
  // must carry NO Cookie. (Passes on the old tree too — it
  // pins already-correct behavior, it does not discriminate.)
  check("32 §5.3 pin: no-cors + default credentials + redirect-back sends NO Cookie (control saw it)",
    o.ncBack?.ok === true
      && typeof o.ncBack.control?.cookie === 'string'
      && o.ncBack.control.cookie.includes('m152-back=1')
      && o.ncBack.back?.cookie === null && o.ncBack.rbType === 'opaque',
    fail());

  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  main.close();
  xorigin.close();
}
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
process.exit(code === 0 && passed === results.length ? 0 : 1);
