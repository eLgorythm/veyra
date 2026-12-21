// M140 gate — credentials channel to the client, permanent regression (CDP driver).
// Finding (M138 §7.4): `credentials: 'omit'` did NOT suppress cookies
// and the default `same-origin` mode ALSO sent cookies cross-origin,
// because the client attached domain-matched cookies to EVERY request
// and the `FetchHook` carried no credentials channel. M140 threads
// `CredentialsMode` through the hook → `fetch_api` → client, and the
// client enforces the per-hop rule (Omit never, Include always,
// SameOrigin only while the fetch is untainted).
// Fixture: two loopback `http` servers (main origin + second origin,
// different ports — the M137/M138 gate shape). Both echo the received
// `Cookie` header as the response body ("" when absent); the xorigin
// server plants `sess=abc`, the main server plants `main=1`.
// Check 9 follows the LIVE Fetch Standard (§2.4 flip): a cross-origin
// fetch under default mode that redirects BACK to the document origin
// does NOT re-attach cookies (response tainting stays "cors" — Fetch
// §4.6 step 3 + §4.1 step 12 Otherwise branch; §4.5 step 10 note).
// Exit 0 = all 9 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node playwright-credentials.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// True when ANY OPTIONS request to that path carried a Cookie header.
const optionsCookieByPath = {};
const optionsByPath = {};
const count = (table, path) => {
  table[path] = (table[path] || 0) + 1;
};

const main = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const path = url.pathname;
  // The page runs on this origin; /echo is also the final hop of
  // check 9's redirect-back, whose response is CORS-tainted, so it
  // needs ACAO (any origin passes for same-origin credentials mode).
  if (path === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml);
    return;
  }
  if (path === '/set-cookie-main') {
    res.writeHead(200, { 'set-cookie': 'main=1; Path=/' });
    res.end('set');
    return;
  }
  if (path === '/echo') {
    res.writeHead(200, {
      'content-type': 'text/plain',
      'access-control-allow-origin': '*',
    });
    res.end(req.headers.cookie || '');
    return;
  }
  if (path === '/redirect-to-x') {
    res.writeHead(302, { location: `${xOrigin}/echo` });
    res.end();
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((r) => main.listen(0, '127.0.0.1', r));
const mainOrigin = `http://127.0.0.1:${main.address().port}`;

// The page HTML is served dynamically so the second origin is
// embedded (same shape as the M137/M138 gates' dynamic page).
let pageHtml = '';
let xOrigin = '';
const xorigin = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const path = url.pathname;
  const method = req.method;
  if (method === 'OPTIONS') {
    count(optionsByPath, path);
    if (req.headers.cookie !== undefined) optionsCookieByPath[path] = true;
    // Preflight for /put: ACAO must be the specific origin AND
    // Allow-Credentials: true — the M139 preflight check runs the
    // §4.10 cors_check, which rejects `*` under `include`.
    if (path === '/put') {
      res.writeHead(204, {
        'access-control-allow-origin': mainOrigin,
        'access-control-allow-credentials': 'true',
        'access-control-allow-methods': 'PUT',
        'access-control-allow-headers': 'X-Custom',
      });
      res.end();
      return;
    }
    res.writeHead(204, { 'access-control-allow-origin': '*' });
    res.end();
    return;
  }
  // Every /echo and /put response carries the specific origin +
  // Allow-Credentials, so both `include` and default-mode fetches
  // pass the CORS check on the final response.
  const corsEcho = {
    'content-type': 'text/plain',
    'access-control-allow-origin': mainOrigin,
    'access-control-allow-credentials': 'true',
  };
  switch (path) {
    case '/set-cookie-x':
      res.writeHead(200, {
        ...corsEcho,
        'set-cookie': 'sess=abc; Path=/',
      });
      res.end('set');
      return;
    case '/echo':
      res.writeHead(200, corsEcho);
      res.end(req.headers.cookie || '');
      return;
    case '/redirect-to-main':
      res.writeHead(302, { location: `${mainOrigin}/echo` });
      res.end();
      return;
    case '/put':
      res.writeHead(200, corsEcho);
      res.end(req.headers.cookie || '');
      return;
    default:
      res.writeHead(404, { 'content-type': 'text/plain' });
      res.end('not found');
  }
});
await new Promise((r) => xorigin.listen(0, '127.0.0.1', r));
xOrigin = `http://127.0.0.1:${xorigin.address().port}`;

pageHtml =
  '<!DOCTYPE html><html><head><title>Credentials Page</title></head><body>' +
  '<div id="out">unset</div>' +
  '<script>' +
  'const M = ' + JSON.stringify(mainOrigin) + ';' +
  'const X = ' + JSON.stringify(xOrigin) + ';' +
  'const out = window.__out = {};' +
  'const write = () => { document.getElementById("out").textContent = JSON.stringify(out); };' +
  'const echo = async (url, init) => { const r = await fetch(url, init); return r.text(); };' +
  'const run = async () => {' +
  // Plant both cookies first: main=1 on the main origin
  // (same-origin, no CORS needed) and sess=abc on the xorigin
  // (credentials: include + specific ACAO + Allow-Credentials).
  'try { await fetch(M + "/set-cookie-main");' +
  'await fetch(X + "/set-cookie-x", { credentials: "include" });' +
  'out.plant = { ok: true }; }' +
  'catch (e) { out.plant = { ok: false, name: e.name, message: e.message }; } write();' +
  // 1. omit, cross-origin -> no Cookie.
  'try { out.c1 = await echo(X + "/echo", { credentials: "omit" }); }' +
  'catch (e) { out.c1 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 2. omit, same-origin -> no Cookie.
  'try { out.c2 = await echo(M + "/echo", { credentials: "omit" }); }' +
  'catch (e) { out.c2 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 3. default, cross-origin -> no Cookie.
  'try { out.c3 = await echo(X + "/echo"); }' +
  'catch (e) { out.c3 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 4. default, same-origin -> main=1.
  'try { out.c4 = await echo(M + "/echo"); }' +
  'catch (e) { out.c4 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 5. include, cross-origin -> sess=abc.
  'try { out.c5 = await echo(X + "/echo", { credentials: "include" }); }' +
  'catch (e) { out.c5 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 6. include, same-origin -> main=1.
  'try { out.c6 = await echo(M + "/echo", { credentials: "include" }); }' +
  'catch (e) { out.c6 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 7. Redirect, default mode, main -> xorigin: dropped on the hop.
  'try { out.c7 = await echo(M + "/redirect-to-x"); }' +
  'catch (e) { out.c7 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 8. Preflight with include: PUT + X-Custom; the OPTIONS request
  // must carry NO Cookie and the main PUT must carry sess=abc.
  'try { out.c8 = await echo(X + "/put", { method: "PUT", headers: { "X-Custom": "1" }, credentials: "include" }); }' +
  'catch (e) { out.c8 = "ERR:" + e.name + ":" + e.message; } write();' +
  // 9. Redirect-back, default mode, xorigin -> main: NO cookie
  // (live spec §2.4 flip — tainting stays "cors", never re-attaches).
  'try { out.c9 = await echo(X + "/redirect-to-main"); }' +
  'catch (e) { out.c9 = "ERR:" + e.name + ":" + e.message; } write();' +
  '}; run();' +
  '</script>' +
  '</body></html>';

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[credentials-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const port = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(t); resolve(Number(m[1])); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const ctx = browser.contexts()[0] ?? (await browser.newContext());
  const page = await ctx.newPage();
  // Every evaluate races a 10 s watchdog so a hung engine fails the
  // check instead of hanging the gate.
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
  const o = await waitOut(['plant', 'c1', 'c2', 'c3', 'c4', 'c5', 'c6', 'c7', 'c8', 'c9']);
  const fail = (detail) => `out=${JSON.stringify(o).slice(0, 500)}${detail ? ' ' + detail : ''}`;
  const has = (v, needle) => typeof v === 'string' && v.includes(needle);

  check("1 omit cross-origin: no Cookie",
    o.plant?.ok === true && o.c1 === '',
    fail());
  check("2 omit same-origin: no Cookie",
    o.c2 === '',
    fail());
  check("3 default cross-origin: no Cookie",
    o.c3 === '',
    fail());
  check("4 default same-origin: main=1",
    has(o.c4, 'main=1'),
    fail());
  check("5 include cross-origin: sess=abc",
    has(o.c5, 'sess=abc'),
    fail());
  check("6 include same-origin: main=1",
    has(o.c6, 'main=1'),
    fail());
  check("7 redirect default to cross-origin: no Cookie",
    o.c7 === '',
    fail());
  check("8 preflight include: OPTIONS no Cookie, PUT sess=abc",
    has(o.c8, 'sess=abc') && !optionsCookieByPath['/put']
      && (optionsByPath['/put'] || 0) === 1,
    fail(`OPTIONS /put=${optionsByPath['/put'] || 0} cookieOnOptions=${!!optionsCookieByPath['/put']}`));
  check("9 redirect-back default: no Cookie (live spec §2.4 flip)",
    o.c9 === '',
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
