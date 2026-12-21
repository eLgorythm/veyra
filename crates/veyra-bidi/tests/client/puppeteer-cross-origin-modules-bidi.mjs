// M137 gate — cross-origin modules, permanent regression.
// M142 REWORK (in place, same files): the M137 deviation — "loads
// without CORS" — is closed. The fixture now sends CORS headers per
// path, checks 1–8 become ACAO allow-cases, and checks 9–15 are added
// (deny x3, allow x2, inheritance, same-origin control). See the
// M142 eval for the live-spec answers (§2) and the seam (§2.9).
// M143 (in place): check 16 — worker cross-origin module import deny.
// The M142 engine test proved the worker's loader goes through the
// shared seam; this gate proves the END-TO-END denial over the wire,
// in a real worker, through a real driver. See docs/M143_PLAN.md §2.
// Finding: Testing #3 JS-compat DEFERRED `(B) cross-origin modules`
// — the loader rejected every cross-origin import with
// `TypeError: cross-origin module import not supported` (loader.rs).
// M137 removes that gate: the resolved absolute URL goes to the
// fetch hook exactly as a same-origin URL does.
// NEGCTL EXPECTATION (M112 precedent, written BEFORE the fixed-tree
// run): on the unmodified (M141) tree there is NO CORS at all, so
// PASS {1,2,3,4,5,6,7,8,12,13,15} and FAIL {9,10,11,14,16}. Read both
// negctl logs in full; any check whose negctl verdict differs from
// this set means the GATE is wrong (or the plan is), not the engine.
// M144 (in place): check 17 — the anonymous entry's fetch sends
// `Origin` (item 6, gate-only pin of M142's same-origin-vs-omit
// distinction). FAILS on the M141 binary by design (no `Origin`
// insertion before M142). Check 19 (item 5) — two inline modules
// with different `crossorigin` keep their own modes — FAILS on
// the M141 binary by design (last-wins: the deferred import from
// the `anonymous` module reads the `use-credentials` mode).
// Check 20 (item 4, BiDi-ONLY) — the M68 auth retry carries the
// module mode: a `use-credentials` entry behind a Basic gate loads
// after `page.authenticate`, and the RETRIED request (the one
// carrying `Authorization`) sends `Origin`. FAILS on the M141
// binary by design (the retry has no `Origin`, so the echo ACAO
// is empty and the CORS check fails). The CDP twin has NO check
// 20: Veyra's CDP server has no auth stage (`Fetch.continueWithAuth`
// does not exist; the CDP server auto-continues auth pauses, see
// `server.rs` `Fetch.enable`), so Playwright's `setHTTPCredentials`
// cannot provide credentials there — the same reason the M64 auth
// gates are BiDi-only. Item 1 gets NO gate check (no
// protocol-visible observable — see
// docs/FOLLOWUP_M144_EVALUATION.md §5.1).
// Fixture: TWO loopback `http` servers (main origin + second origin,
// different ports — a different port IS cross-origin per
// `same_origin`). The x-origin server sends ACAO per path: `*` on the
// allow set, no ACAO / mismatched ACAO / echo-Origin without ACAC on
// the deny set, echo-Origin WITH ACAC on the include-allow set. The
// echo endpoints prove the client actually sends `Origin` (a missing
// `Origin` echoes as `undefined` and the check fails). Each probe is
// a separate inline module using dynamic `import()` in try/catch (a
// failed STATIC import fails the link phase before any code runs, so
// static imports cannot be probed per-check); check 7 is a
// cross-origin ENTRY module (`<script type="module" src>` from the
// second origin); checks 11–14 are four ENTRY modules on ONE page
// (deny observed by polling until the allow siblings land, then
// asserting the deny marker is still absent).
// Exit 0 = all 19 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node puppeteer-cross-origin-modules-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// Modules served by the SECOND origin (cross-origin vs the page).
// Allow set: ACAO `*` — checks 1–3, 5–8 (+ check 13's entry module
// fetch; the `use-credentials` entries 11/12/14 need echo-Origin +
// ACAC on their own fetches — see X_ECHO_ACAC below).
const X_MODULES = {
  '/xlib.js': `export const v = 'x-ok';\n`,
  '/xmid.js': `import { v as leaf } from './xleaf.js';\nexport const w = 'mid-' + leaf;\n`,
  '/xleaf.js': `export const v = 'leaf-ok';\n`,
  '/url.js': `export const u = import.meta.url;\n`,
  '/sub.js': `export const v = 'xsub-ok';\n`,
  // Entry module for check 13 (`anonymous` → `same-origin`):
  // its own fetch is allow-set, like the rest here.
  '/entry13.js': `import { v } from './xlib.js';\nwindow.__e13 = 'e13-' + v;\n`,
};

// Entry modules fetched with `use-credentials` (checks 11, 12, 14):
// their OWN fetches need echo-Origin + ACAC — ACAO `*` NEVER
// satisfies `include` (Fetch §4.10 step 2), so serving them with
// `*` would refuse the entry before its import is even attempted
// (that is what the first fixed-tree run showed: entries=null).
// Their IMPORTS are what the checks exercise (see X_DENY).
const X_ECHO_ACAC = {
  '/entry11.js': `import { v } from './echo-noacac.js';\nwindow.__e11 = 'e11-' + v;\n`,
  '/entry12.js': `import { v } from './echo-acac.js';\nwindow.__e12 = 'e12-' + v;\n`,
  '/entry14.js':
    `window.__e14 = {};\n` +
    `try { const m = await import('./echo-acac.js'); window.__e14.allow = { ok: true, value: m.v }; }\n` +
    `catch (e) { window.__e14.allow = { ok: false, name: e.name, message: e.message }; }\n` +
    `try { const m = await import('./echo-noacac.js'); window.__e14.deny = { ok: true, value: m.v }; }\n` +
    `catch (e) { window.__e14.deny = { ok: false, name: e.name, message: e.message }; }\n`,
};

// Deny set (200, no `*`): no ACAO (check 9), mismatched ACAO
// (check 10), echo-Origin without ACAC (checks 11, 14-deny).
const X_DENY = {
  '/noacao.js': { body: `export const v = 'noacao-ok';\n`, headers: {} },
  '/mismatch.js': {
    body: `export const v = 'mismatch-ok';\n`,
    headers: { 'Access-Control-Allow-Origin': 'https://example.invalid' },
  },
  '/echo-noacac.js': {
    body: `export const v = 'echo-ok';\n`,
    headers: (req) => ({ 'Access-Control-Allow-Origin': req.headers.origin ?? '' }),
  },
  '/echo-acac.js': {
    body: `export const v = 'echo-ok';\n`,
    headers: (req) => ({
      'Access-Control-Allow-Origin': req.headers.origin ?? '',
      'Access-Control-Allow-Credentials': 'true',
    }),
  },
};

const page1Html = (xOrigin) =>
  '<!DOCTYPE html><html><head><title>XOrigin Page 1</title>' +
  '<script type="importmap">' +
  JSON.stringify({ imports: { 'x-lib': `${xOrigin}/xlib.js`, 'x/': `${xOrigin}/` } }) +
  '</script></head><body>' +
  '<div id="out">unset</div>' +
  '<script type="module">' +
  'const out = window.__out = {};' +
  `const X = ${JSON.stringify(xOrigin)};` +
  'const write = () => { document.getElementById("out").textContent = JSON.stringify(out); };' +
  'try { const m = await import(X + "/xlib.js"); out.lib = { ok: true, value: m.v }; }' +
  'catch (e) { out.lib = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import(X + "/xmid.js"); out.trans = { ok: true, value: m.w }; }' +
  'catch (e) { out.trans = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const u = import.meta.resolve(X + "/xlib.js"); const m = await import(u); out.resolved = { ok: true, url: u, value: m.v }; }' +
  'catch (e) { out.resolved = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { await import(X + "/does-not-exist.js"); out.missing = { ok: true }; }' +
  'catch (e) { out.missing = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import(X + "/url.js"); out.metaurl = { ok: true, value: m.u }; }' +
  'catch (e) { out.metaurl = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import("x-lib"); out.mapx = { ok: true, value: m.v }; }' +
  'catch (e) { out.mapx = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import("x/sub.js"); out.xsub = { ok: true, value: m.v }; }' +
  'catch (e) { out.xsub = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { await import(X + "/noacao.js"); out.noacao = { ok: true }; }' +
  'catch (e) { out.noacao = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { await import(X + "/mismatch.js"); out.mismatch = { ok: true }; }' +
  'catch (e) { out.mismatch = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import("/same.js"); out.same = { ok: true, value: m.v }; }' +
  'catch (e) { out.same = { ok: false, name: e.name, message: e.message }; } write();' +
  '</script>' +
  '</body></html>';

const page2Html = (xOrigin) =>
  '<!DOCTYPE html><html><head><title>XOrigin Entry</title></head><body>' +
  `<script type="module" src="${xOrigin}/entry.js"></script>` +
  '</body></html>';

// Checks 11–14: four entries on ONE page. 11 denies (its static
// import has no ACAC under `use-credentials`), 12 allows (echo +
// ACAC), 13 allows (`anonymous` + ACAO `*`), 14 inherits the entry's
// `use-credentials` mode into its dynamic imports.
const page3Html = (xOrigin) =>
  '<!DOCTYPE html><html><head><title>XOrigin Entries</title></head><body>' +
  `<script type="module" crossorigin="use-credentials" src="${xOrigin}/entry11.js"></script>` +
  `<script type="module" crossorigin="use-credentials" src="${xOrigin}/entry12.js"></script>` +
  `<script type="module" crossorigin="anonymous" src="${xOrigin}/entry13.js"></script>` +
  `<script type="module" crossorigin="use-credentials" src="${xOrigin}/entry14.js"></script>` +
  '</body></html>';

// Check 19 (M144 item 5): two INLINE modules with different
// `crossorigin` on one page. A (`anonymous`) only defines its
// import; a defer classic script calls it AFTER both entries
// recorded — on the old tree the lookup reads B's mode
// (`include`, last-wins) and the echo-without-ACAC import
// CORS-fails. B (`use-credentials`) dynamically imports both
// echo endpoints: echo+ACAC loads, echo-without-ACAC fails.
// The two imports of `/echo-noacac.js` use different URLs
// (`?b=1` for B's deny case): the parse cache dedupes by URL,
// so the same URL would call the hook only once.
const page5Html = (xOrigin) =>
  '<!DOCTYPE html><html><head><title>XOrigin Inline Modes</title></head><body>' +
  '<script type="module" crossorigin="anonymous">' +
  `window.__import19a = () => import(${JSON.stringify(xOrigin)} + '/echo-noacac.js');` +
  '</script>' +
  '<script type="module" crossorigin="use-credentials">' +
  `window.__e19b = {};` +
  `try { const m = await import(${JSON.stringify(xOrigin)} + '/echo-acac.js'); window.__e19b.allow = { ok: true, value: m.v }; }` +
  `catch (e) { window.__e19b.allow = { ok: false, name: e.name, message: e.message }; }` +
  `try { const m = await import(${JSON.stringify(xOrigin)} + '/echo-noacac.js?b=1'); window.__e19b.deny = { ok: true, value: m.v }; }` +
  `catch (e) { window.__e19b.deny = { ok: false, name: e.name, message: e.message }; }` +
  '</script>' +
  '<script defer>' +
  'window.__import19a().then(m => { window.__e19a = { ok: true, value: m.v }; }).catch(e => { window.__e19a = { ok: false, name: e.name, message: e.message }; });' +
  '</script></body></html>';

// M144 item 4: page6 loads a `use-credentials` entry from behind a
// Basic gate on the cross-origin server. The driver calls
// `page.authenticate({username: 'user', password: 'pass'})` first.
const page6Html = (xOrigin) =>
  '<!DOCTYPE html><html><head><title>XOrigin Auth Entry</title></head><body>' +
  `<script type="module" crossorigin="use-credentials" src="${xOrigin}/auth-entry.js"></script>` +
  '</body></html>';

// Check 16 (M143): the worker page. The worker is a CLASSIC script;
// its dynamic import of the x-origin no-ACAO module must CORS-fail
// and the worker reports the rejection back via postMessage. The URL
// to import arrives via postMessage so the fixture stays static.
const page4Html = (xOrigin) =>
  '<!DOCTYPE html><html><head><title>XOrigin Worker</title></head><body>' +
  '<script>' +
  `const X = ${JSON.stringify(xOrigin)};` +
  `const w = new Worker('/w16.js');` +
  `w.onmessage = (e) => { window.__w16 = e.data; };` +
  `w.postMessage(X + '/noacao.js');` +
  '</script></body></html>';

// M144 item 6: the `Origin` header the x-origin server last saw on
// /entry13.js (check 13's anonymous entry fetch), exposed via
// GET /__observed-entry13-origin below. `null` = never fetched
// (or fetched with no `Origin` header — the M141 behaviour).
let observedEntry13Origin = null;

// M144 item 4: the `Origin` the x-origin server last saw on the
// RETRIED /auth-entry.js request — the one carrying `Authorization`
// (the first fetch has none); `null` = no retried request arrived
// (or it carried no `Origin` — the M141 behaviour).
let observedAuthOrigin = null;

const serveModules = (req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/entry13.js') observedEntry13Origin = req.headers.origin ?? null;
  const body = X_MODULES[url.pathname];
  if (body !== undefined) {
    res.writeHead(200, { 'content-type': 'text/javascript', 'Access-Control-Allow-Origin': '*' });
    res.end(body);
    return;
  }
  const echoBody = X_ECHO_ACAC[url.pathname];
  if (echoBody !== undefined) {
    res.writeHead(200, {
      'content-type': 'text/javascript',
      'Access-Control-Allow-Origin': req.headers.origin ?? '',
      'Access-Control-Allow-Credentials': 'true',
    });
    res.end(echoBody);
    return;
  }
  const deny = X_DENY[url.pathname];
  if (deny !== undefined) {
    const headers = typeof deny.headers === 'function' ? deny.headers(req) : deny.headers;
    res.writeHead(200, { 'content-type': 'text/javascript', ...headers });
    res.end(deny.body);
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
};

// The main origin is only known after its server listens; /entry.js
// is served dynamically so it can import an ABSOLUTE URL on the main
// origin — cross-origin relative to the entry module itself.
let mainOrigin = '';
const xServer = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/__observed-entry13-origin') {
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end(observedEntry13Origin ?? '');
    return;
  }
  if (url.pathname === '/__observed-auth-origin') {
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end(observedAuthOrigin ?? '');
    return;
  }
  // M144 item 4: a `use-credentials` entry behind a Basic gate.
  // Without `Authorization` -> 401 (the loader's M68 consult then
  // retries with the credentials `page.authenticate` provided);
  // with it -> 200, echoing the request's `Origin` as ACAO (+
  // ACAC true, so the Include-mode entry passes the CORS check).
  // Only the retried (authed) request's `Origin` is recorded:
  // the first fetch's `Origin` is the same on both trees (the
  // batch fetch already carries the mode since M142), so it
  // cannot discriminate the retry.
  if (url.pathname === '/auth-entry.js') {
    if (req.headers.authorization) {
      observedAuthOrigin = req.headers.origin ?? null;
    }
    if (req.headers.authorization === 'Basic dXNlcjpwYXNz') {
      res.writeHead(200, {
        'content-type': 'text/javascript',
        'access-control-allow-origin': req.headers.origin ?? '',
        'access-control-allow-credentials': 'true',
      });
      res.end(`window.__e20 = 'e20-auth-ok';`);
    } else {
      res.writeHead(401, {
        'content-type': 'text/javascript',
        'www-authenticate': 'Basic realm="Veyra"',
      });
      res.end(`// auth required`);
    }
    return;
  }
  if (url.pathname === '/entry.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'Access-Control-Allow-Origin': '*' });
    res.end(`import { v } from '${mainOrigin}/abs.js';\nwindow.__entry = 'entry-' + v;\n`);
    return;
  }
  serveModules(req, res);
});
await new Promise((r) => xServer.listen(0, '127.0.0.1', r));
const xOrigin = `http://127.0.0.1:${xServer.address().port}`;

const main = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page1') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page1Html(xOrigin));
    return;
  }
  if (url.pathname === '/entry') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page2Html(xOrigin));
    return;
  }
  if (url.pathname === '/entries') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page3Html(xOrigin));
    return;
  }
  if (url.pathname === '/abs.js') {
    // Check 7's absolute import: same-origin vs the document, so no
    // check runs — the ACAO `*` is belt-and-braces (allow set).
    res.writeHead(200, { 'content-type': 'text/javascript', 'Access-Control-Allow-Origin': '*' });
    res.end(`export const v = 'abs-ok';\n`);
    return;
  }
  if (url.pathname === '/same.js') {
    // Check 15: same-origin module with NO ACAO — must load.
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(`export const v = 'same-ok';\n`);
    return;
  }
  if (url.pathname === '/inline19') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page5Html(xOrigin));
    return;
  }
  if (url.pathname === '/auth20') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page6Html(xOrigin));
    return;
  }
  if (url.pathname === '/worker') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page4Html(xOrigin));
    return;
  }
  if (url.pathname === '/w16.js') {
    // Check 16 (M143): CLASSIC worker script. Catches the import
    // rejection and reports it back via postMessage.
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(`self.onmessage = async (e) => { try { const m = await import(e.data); self.postMessage({ok:true, value:m.v}); } catch (err) { self.postMessage({ok:false, name:err.name, message:err.message}); } };\n`);
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((r) => main.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${main.address().port}`;
mainOrigin = origin;
const page1Url = `${origin}/page1`;
const entryUrl = `${origin}/entry`;
const entriesUrl = `${origin}/entries`;
const inline19Url = `${origin}/inline19`;
const auth20Url = `${origin}/auth20`;
const workerUrl = `${origin}/worker`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[xorigin-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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

  await page.goto(page1Url);
  const o = await waitOut(['lib', 'trans', 'resolved', 'missing', 'metaurl', 'mapx', 'xsub', 'noacao', 'mismatch', 'same']);
  const fail1 = (detail) => `out=${JSON.stringify(o).slice(0, 500)}${detail ? ' ' + detail : ''}`;

  // 1. Cross-origin import loads, export reads back (ACAO `*`).
  check("1 cross-origin import loads",
    o.lib?.ok === true && o.lib.value === 'x-ok',
    fail1());
  // 2. Transitive cross-origin import (mid imports leaf relatively).
  check("2 transitive cross-origin import loads",
    o.trans?.ok === true && o.trans.value === 'mid-leaf-ok',
    fail1());
  // 3. import.meta.resolve of the cross-origin URL + the import loads.
  check("3 import.meta.resolve cross-origin URL + import loads",
    o.resolved?.ok === true && o.resolved.url === xOrigin + '/xlib.js' && o.resolved.value === 'x-ok',
    fail1());
  // 4. Cross-origin 404 throws a fetch error, NOT the deleted message.
  // (On the fixed tree the 404's missing ACAO makes it a CORS
  // `TypeError` instead — still a TypeError, still not 'not supported'.)
  check("4 cross-origin 404 throws (not 'not supported')",
    o.missing?.ok === false && o.missing.name === 'TypeError' && !String(o.missing.message).includes('not supported'),
    fail1());
  // 5. A cross-origin module's import.meta.url is its cross-origin URL.
  check("5 cross-origin module import.meta.url is its URL",
    o.metaurl?.ok === true && o.metaurl.value === xOrigin + '/url.js',
    fail1());
  // 6. Import-map entry pointing cross-origin loads (M136 + M137).
  check("6 import-map entry pointing cross-origin loads",
    o.mapx?.ok === true && o.mapx.value === 'x-ok',
    fail1());
  // 8. Import-map PREFIX entry pointing cross-origin loads (M136 + M137).
  check("8 import-map prefix entry pointing cross-origin loads",
    o.xsub?.ok === true && o.xsub.value === 'xsub-ok',
    fail1());
  // 9. DENY: dynamic import() cross-origin with NO ACAO -> CORS TypeError.
  check("9 dynamic import cross-origin no ACAO -> CORS TypeError",
    o.noacao?.ok === false && o.noacao.name === 'TypeError' && String(o.noacao.message).includes('CORS check failed'),
    fail1());
  // 10. DENY: mismatched ACAO -> same CORS TypeError.
  check("10 dynamic import mismatched ACAO -> CORS TypeError",
    o.mismatch?.ok === false && o.mismatch.name === 'TypeError' && String(o.mismatch.message).includes('CORS check failed'),
    fail1());
  // 15. CONTROL: same-origin module import with NO ACAO loads.
  // Passes on the old tree BY DESIGN (M112 precedent) — it pins that
  // the check is cross-origin-only, it does not discriminate.
  check("15 same-origin module import with no ACAO loads",
    o.same?.ok === true && o.same.value === 'same-ok',
    fail1());

  // 7. Cross-origin ENTRY module loads and its ABSOLUTE cross-origin
  // import loads. NOTE (negctl correction, second round): the entry
  // module itself was NEVER gated — the resource-loader fetch has no
  // origin check and entry modules bypass load_imported_module via
  // eval_module — so a bare entry load passes on the old tree. The
  // first corrected version (entry imports './xleaf.js' relatively)
  // ALSO passed on the old tree, correctly: the origin check is
  // referrer-relative, and a relative import from a cross-origin
  // entry module is same-origin relative to that module itself.
  // So the entry module imports an ABSOLUTE URL on the main origin
  // instead — cross-origin relative to the entry module — which the
  // old tree blocks and the fixed tree loads. This still covers
  // cross-origin entry modules end to end.
  await page.goto(entryUrl);
  let entryVal = null;
  for (let i = 0; i < 100 && entryVal === null; i++) {
    const r = await evalSafe(() => window.__entry);
    if (r.ok && typeof r.value === 'string') { entryVal = r.value; break; }
    await new Promise((res) => setTimeout(res, 100));
  }
  check("7 cross-origin entry module + absolute import loads",
    entryVal === 'entry-abs-ok',
    `window.__entry=${JSON.stringify(entryVal)}`);

  // 11–14. Four entries on one page. Poll until the allow siblings
  // (12, 13, 14) have all landed, then assert the deny marker (11)
  // is still absent — a denied entry never runs, so it never sets
  // its marker. On the old tree 11 loads and 14's deny import loads,
  // so 11 and 14 FAIL there by design (see the negctl expectation).
  await page.goto(entriesUrl);
  let entries = null;
  for (let i = 0; i < 100 && entries === null; i++) {
    const r = await evalSafe(() => ({
      e11: window.__e11,
      e12: window.__e12,
      e13: window.__e13,
      e14: window.__e14,
    }));
    if (r.ok && r.value && typeof r.value.e12 === 'string'
      && typeof r.value.e13 === 'string'
      && r.value.e14 && typeof r.value.e14 === 'object'
      && 'allow' in r.value.e14 && 'deny' in r.value.e14) {
      entries = r.value;
    } else {
      await new Promise((res) => setTimeout(res, 100));
    }
  }
  const failE = (detail) => `entries=${JSON.stringify(entries).slice(0, 500)}${detail ? ' ' + detail : ''}`;
  check("11 entry use-credentials, echo without ACAC -> entry never runs",
    entries !== null && entries.e11 == null,
    failE());
  // (== null, not === undefined: an unset `window.__e11`
  // serializes to `null` across the evaluate round-trip.)
  check("12 entry use-credentials, echo with ACAC -> loads",
    entries !== null && entries.e12 === 'e12-echo-ok',
    failE());
  check("13 entry anonymous + ACAO * -> loads (anonymous is same-origin, NOT omit)",
    entries !== null && entries.e13 === 'e13-x-ok',
    failE());
  check("14 dynamic import inherits entry use-credentials (allow loads, deny CORS-fails)",
    entries !== null
      && entries.e14?.allow?.ok === true && entries.e14.allow.value === 'echo-ok'
      && entries.e14?.deny?.ok === false && entries.e14.deny.name === 'TypeError'
      && String(entries.e14.deny.message).includes('CORS check failed'),
    failE());

  // 17. ORIGIN PIN (M144 item 6): check 13's anonymous entry fetch
  // sent `Origin` equal to the MAIN origin — `same-origin` mode
  // sends `Origin` on a cross-origin fetch, `omit` would send none.
  // Read from the node side (the page cannot read a module fetch's
  // request headers); the entries poll above guarantees the entry13
  // fetch already happened. FAILS on the M141 binary (no `Origin`
  // insertion before M142) by design.
  let observed13 = null;
  try {
    observed13 = await fetch(`${xOrigin}/__observed-entry13-origin`).then((r) => r.text());
  } catch (e) { observed13 = 'fetch-error:' + (e?.message ?? String(e)); }
  check("17 anonymous entry fetch sends Origin == main origin",
    observed13 === origin,
    `observed=${JSON.stringify(observed13)} origin=${origin}`);

  // 19. INLINE MODES (M144 item 5): the deferred import from the
  // `anonymous` inline module loads (same-origin + echo ACAO),
  // while the `use-credentials` inline module's own imports show
  // echo+ACAC loads and echo-without-ACAC CORS-fails. On the old
  // tree the deferred import reads the last-recorded mode
  // (`include`) and FAILS — the check fails there by design.
  await page.goto(inline19Url);
  let e19 = null;
  for (let i = 0; i < 100 && e19 === null; i++) {
    const r = await evalSafe(() => ({
      e19a: window.__e19a,
      e19b: window.__e19b,
    }));
    if (r.ok && r.value && r.value.e19a && typeof r.value.e19a === 'object'
      && r.value.e19b && typeof r.value.e19b === 'object'
      && 'allow' in r.value.e19b && 'deny' in r.value.e19b) {
      e19 = r.value;
    } else {
      await new Promise((res) => setTimeout(res, 100));
    }
  }
  const fail19 = (detail) => `e19=${JSON.stringify(e19).slice(0, 500)}${detail ? ' ' + detail : ''}`;
  check("19 inline modules keep their own modes (anonymous loads, use-credentials needs ACAC)",
    e19 !== null
      && e19.e19a?.ok === true && e19.e19a.value === 'echo-ok'
      && e19.e19b?.allow?.ok === true && e19.e19b.allow.value === 'echo-ok'
      && e19.e19b?.deny?.ok === false && e19.e19b.deny.name === 'TypeError'
      && String(e19.e19b.deny.message).includes('CORS check failed'),
    fail19());

  // 20. AUTH RETRY (M144 item 4, BiDi only): the entry 401s first,
  // the loader retries with `Authorization`, and on the fixed tree
  // the retried request carries `Origin` (the entry loads, echo
  // ACAO == main origin); on the old tree the retry has no `Origin`,
  // the echo ACAO is empty, the CORS check fails and the entry
  // never runs. Disarm authenticate afterwards so check 16 runs
  // exactly as before.
  await page.authenticate({ username: 'user', password: 'pass' });
  await page.goto(auth20Url);
  let e20 = null;
  for (let i = 0; i < 100 && e20 === null; i++) {
    const r = await evalSafe(() => window.__e20);
    if (r.ok && typeof r.value === 'string') { e20 = r.value; break; }
    await new Promise((res) => setTimeout(res, 100));
  }
  let observedAuth = null;
  try {
    observedAuth = await fetch(`${xOrigin}/__observed-auth-origin`).then((r) => r.text());
  } catch (e) { observedAuth = 'fetch-error:' + (e?.message ?? String(e)); }
  await page.authenticate(null);
  check("20 auth retry carries the module mode: entry loads + retried request sends Origin",
    e20 === 'e20-auth-ok' && observedAuth === origin,
    `e20=${JSON.stringify(e20)} observedAuth=${JSON.stringify(observedAuth)} origin=${origin}`);

  // 16. WORKER DENY (M143): a classic worker's dynamic import of a
  // cross-origin no-ACAO module CORS-fails; the worker catches the
  // rejection and reports it back via postMessage. On the old tree
  // the import LOADS (no CORS at all), so this check FAILS there by
  // design (see the negctl expectation).
  await page.goto(workerUrl);
  let w16 = null;
  for (let i = 0; i < 100 && w16 === null; i++) {
    const r = await evalSafe(() => window.__w16);
    if (r.ok && r.value && typeof r.value === 'object') { w16 = r.value; break; }
    await new Promise((res) => setTimeout(res, 100));
  }
  check("16 worker cross-origin module import no ACAO -> CORS TypeError",
    w16 !== null
      && w16.ok === false && w16.name === 'TypeError'
      && String(w16.message).includes('CORS check failed'),
    `window.__w16=${JSON.stringify(w16)}`);

  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  main.close();
  xServer.close();
}
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
process.exit(code === 0 && passed === results.length ? 0 : 1);
