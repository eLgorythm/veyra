// M136 gate — import maps (Tier 1: `imports`), permanent regression.
// Finding: Testing #3 JS-compat DEFERRED `(B) import maps` — no loader
// support (matrix row 103 NOT_IMPLEMENTED). M136 adds inline
// `<script type="importmap">` JSON with a top-level `"imports"`
// mapping, consulted by the module resolver (`resolve_specifier`,
// the M135 seam): bare specifiers resolve through the map; only bare
// specifiers consult it; mapped values resolve against the document
// base URL. `"scopes"` is Tier 2 (not parsed, not gated).
// Fixture: loopback `http` server only (no live network). Each probe
// is a separate inline module using dynamic `import()` in try/catch
// (a failed STATIC import fails the link phase before any code runs,
// so static imports cannot be probed per-check). Page 1 carries the
// main map (checks 1-6, 8); page 2 carries two importmaps (check 7:
// the second is ignored, the first wins). The driver polls #out until
// all keys are present, then asserts the 8 checks.
// Exit 0 = all 8 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node puppeteer-import-maps-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const MODULES = {
  '/lib.js': `export const v = 'lib-ok';\n`,
  '/lib/sub.js': `export const v = 'sub-ok';\n`,
  '/deep/x.js': `export const v = 'deep-ok';\n`,
  '/vendor/rel.js': `export const v = 'rel-ok';\n`,
  '/other.js': `export const v = 'other-ok';\n`,
};

const page1Html =
  '<!DOCTYPE html><html><head><title>ImportMaps Page 1</title>' +
  '<script type="importmap">' +
  JSON.stringify({ imports: {
    'my-lib': './lib.js',
    'my-lib/': './lib/',
    'my-lib/deep/': './deep/',
    'blocked-lib': null,
    'rel-lib': './vendor/rel.js',
  } }) +
  '</script></head><body>' +
  '<div id="out">unset</div>' +
  '<script type="module">' +
  'const out = window.__out = {};' +
  'const write = () => { document.getElementById("out").textContent = JSON.stringify(out); };' +
  'try { const m = await import("my-lib"); out.lib = { ok: true, value: m.v }; }' +
  'catch (e) { out.lib = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import("my-lib/sub.js"); out.sub = { ok: true, value: m.v }; }' +
  'catch (e) { out.sub = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import("my-lib/deep/x.js"); out.deep = { ok: true, value: m.v }; }' +
  'catch (e) { out.deep = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { out.resolved = { ok: true, value: import.meta.resolve("my-lib") }; }' +
  'catch (e) { out.resolved = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { await import("blocked-lib"); out.blocked = { ok: true }; }' +
  'catch (e) { out.blocked = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { await import("unmapped-xyz"); out.unmapped = { ok: true }; }' +
  'catch (e) { out.unmapped = { ok: false, name: e.name, message: e.message }; } write();' +
  'try { const m = await import("rel-lib"); out.rel = { ok: true, value: m.v }; }' +
  'catch (e) { out.rel = { ok: false, name: e.name, message: e.message }; } write();' +
  '</script>' +
  '</body></html>';

const page2Html =
  '<!DOCTYPE html><html><head><title>ImportMaps Page 2</title>' +
  '<script type="importmap">' +
  JSON.stringify({ imports: { 'my-lib': './lib.js' } }) +
  '</script>' +
  '<script type="importmap">' +
  JSON.stringify({ imports: { 'my-lib': './other.js' } }) +
  '</script></head><body>' +
  '<div id="out">unset</div>' +
  '<script type="module">' +
  'const out = window.__out = {};' +
  'try { const m = await import("my-lib"); out.lib2 = { ok: true, value: m.v }; }' +
  'catch (e) { out.lib2 = { ok: false, name: e.name, message: e.message }; }' +
  'document.getElementById("out").textContent = JSON.stringify(out);' +
  '</script>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page1') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page1Html);
    return;
  }
  if (url.pathname === '/page2') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(page2Html);
    return;
  }
  const body = MODULES[url.pathname];
  if (body !== undefined) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(body);
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const page1Url = `${origin}/page1`;
const page2Url = `${origin}/page2`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[import-maps-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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
  // check instead of hanging the gate. NOTE (negctl): checks 5/6 must
  // fail on the unmodified tree BECAUSE the throw is the wrong one —
  // the old tree throws "bare specifier not supported (no import
  // maps)", which would PASS a naive "throws TypeError" assertion.
  // Each check therefore also asserts the error message carries the
  // M136 wording ("blocked by import map" / "not in import map").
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
  const o = await waitOut(['lib', 'sub', 'deep', 'resolved', 'blocked', 'unmapped', 'rel']);
  const fail1 = (detail) => `out=${JSON.stringify(o).slice(0, 400)}${detail ? ' ' + detail : ''}`;

  // 1. Exact bare mapping loads and its export reads back.
  check("1 exact 'my-lib' loads",
    o.lib?.ok === true && o.lib.value === 'lib-ok',
    fail1());
  // 2. Prefix mapping loads via the trailing-slash entry.
  check("2 prefix 'my-lib/sub.js' loads",
    o.sub?.ok === true && o.sub.value === 'sub-ok',
    fail1());
  // 3. Longest prefix wins over the shorter one.
  check("3 longest prefix 'my-lib/deep/x.js' loads",
    o.deep?.ok === true && o.deep.value === 'deep-ok',
    fail1());
  // 4. import.meta.resolve consults the map (M135 seam).
  check("4 import.meta.resolve('my-lib') is the mapped URL",
    o.resolved?.ok === true && o.resolved.value === origin + '/lib.js',
    fail1());
  // 5. null mapping blocks with a TypeError.
  check("5 null mapping throws TypeError 'blocked by import map'",
    o.blocked?.ok === false && o.blocked.name === 'TypeError' && String(o.blocked.message).includes('blocked by import map'),
    fail1());
  // 6. Unmapped bare specifier throws with the map-registered message.
  check("6 unmapped bare throws TypeError 'not in import map'",
    o.unmapped?.ok === false && o.unmapped.name === 'TypeError' && String(o.unmapped.message).includes('not in import map'),
    fail1());
  // 8. Relative mapped value resolves against the document URL.
  check("8 relative mapped value './vendor/rel.js' loads",
    o.rel?.ok === true && o.rel.value === 'rel-ok',
    fail1());

  await page.goto(page2Url);
  const o2 = await waitOut(['lib2']);
  const fail2 = (detail) => `out=${JSON.stringify(o2).slice(0, 400)}${detail ? ' ' + detail : ''}`;

  // 7. Second importmap is ignored — the first map's mapping wins.
  check('7 second importmap ignored, first map wins',
    o2.lib2?.ok === true && o2.lib2.value === 'lib-ok',
    fail2());

  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
process.exit(code === 0 && passed === results.length ? 0 : 1);
