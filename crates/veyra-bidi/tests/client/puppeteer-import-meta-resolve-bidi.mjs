// M135 gate — import.meta.resolve(specifier), permanent regression.
// Finding: Testing #3 JS-compat DEFERRED `import.meta.resolve` —
// `import.meta.url` exists since M10 but `resolve` was deliberately
// left absent (loader.rs:30-32: "stays absent, never faked"). M135
// binds it on the import.meta object in `init_import_meta`: one
// native fn per module, closing over that module's URL, calling the
// loader's own `resolve_specifier` — relative (`./`, `../`),
// root-relative (`/`), and absolute `http(s)` URLs resolve to the
// absolute URL string; bare specifiers, non-http(s) schemes, and
// empty specifiers throw TypeError with the resolver's message.
// Resolution is syntactic only (WHATWG HTML Standard): it does NOT
// fetch and does NOT enforce same-origin — the cross-origin absolute
// URL in check 4 resolves fine; IMPORTING it still fails at fetch
// time (M137's gate, not this milestone's).
// Fixture: loopback `http` server only (no live network). The page's
// inline module script writes every probe result into #out as JSON
// (each resolve call in its own try/catch, so one throw cannot hide
// the others); the driver reads #out and asserts the 8 checks.
// Exit 0 = all 8 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node puppeteer-import-meta-resolve-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!DOCTYPE html><html><head><title>ImportMetaResolve Page</title></head><body>' +
  '<div id="out">unset</div>' +
  '<script type="module">' +
  'const out = {};' +
  'const tryResolve = (key, spec) => {' +
  '  try { out[key] = { ok: true, value: import.meta.resolve(spec) }; }' +
  '  catch (e) { out[key] = { ok: false, name: e.name, message: e.message }; }' +
  '};' +
  "tryResolve('rel', './x.js');" +
  "tryResolve('parent', '../up.js');" +
  "tryResolve('root', '/root.js');" +
  "tryResolve('abs', 'https://example.com/abs.js');" +
  "tryResolve('bare', 'lodash');" +
  "tryResolve('scheme', 'data:text/javascript,export{}');" +
  "tryResolve('empty', '');" +
  'out.typeofResolve = typeof import.meta.resolve;' +
  'out.url = import.meta.url;' +
  "document.getElementById('out').textContent = JSON.stringify(out);" +
  '</script>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;
const origin = `http://127.0.0.1:${fixture.address().port}`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[import-meta-resolve-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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
  // On the unmodified tree `import.meta.resolve` is `undefined`; a
  // throwing evaluate must fail its check, not abort the script — the
  // negative control needs per-check results. Every evaluate races
  // a 10 s watchdog so a hung engine fails the check instead of
  // hanging the gate. NOTE (negctl): checks 5/6/7 must fail on the
  // unmodified tree BECAUSE the throw is the wrong one — calling
  // `undefined` throws TypeError "not a function"-ish, which would
  // PASS a naive "throws TypeError" assertion. Each check therefore
  // also asserts the error message carries the resolver's own
  // wording ("no import maps" / "unsupported module scheme" /
  // "empty module specifier"). Checks 1-4 fail there because no
  // value is produced; check 8 fails because typeof is 'undefined'.
  const evalSafe = async (fn) => {
    try {
      const value = await Promise.race([
        page.evaluate(fn),
        new Promise((_, rej) => setTimeout(() => rej(new Error('evaluate watchdog 10s')), 10_000)),
      ]);
      return { ok: true, value };
    } catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  await page.goto(fixtureUrl);
  // The inline module runs after parse; poll #out until it is JSON.
  let out = null;
  for (let i = 0; i < 50 && out === null; i++) {
    const r = await evalSafe(() => document.getElementById('out').textContent);
    if (r.ok && typeof r.value === 'string' && r.value.startsWith('{')) {
      try { out = JSON.parse(r.value); } catch { out = null; }
    }
    if (out === null) await new Promise((res) => setTimeout(res, 100));
  }
  const o = out || {};
  const fail = (detail) => `out=${JSON.stringify(o).slice(0, 300)}${detail ? ' ' + detail : ''}`;

  // 1. Relative specifier resolves against the module URL.
  check("1 resolve('./x.js') exact",
    o.rel?.ok === true && o.rel.value === fixtureUrl + 'x.js',
    fail());
  // 2. Parent traversal resolves.
  check("2 resolve('../up.js') exact",
    o.parent?.ok === true && o.parent.value === origin + '/up.js',
    fail());
  // 3. Root-relative resolves.
  check("3 resolve('/root.js') exact",
    o.root?.ok === true && o.root.value === origin + '/root.js',
    fail());
  // 4. Absolute URL resolves as-is (syntactic only — cross-origin
  // is fine here; the import itself would still fail at fetch time).
  check("4 resolve('https://example.com/abs.js') exact",
    o.abs?.ok === true && o.abs.value === 'https://example.com/abs.js',
    fail());
  // 5. Bare specifier throws TypeError with the resolver's message.
  check("5 bare specifier throws TypeError 'no import maps'",
    o.bare?.ok === false && o.bare.name === 'TypeError' && String(o.bare.message).includes('no import maps'),
    fail());
  // 6. Non-http scheme throws TypeError with the scheme message.
  check("6 data: scheme throws TypeError 'unsupported module scheme'",
    o.scheme?.ok === false && o.scheme.name === 'TypeError' && String(o.scheme.message).includes('unsupported module scheme'),
    fail());
  // 7. Empty specifier throws TypeError with the empty message.
  check("7 empty specifier throws TypeError 'empty module specifier'",
    o.empty?.ok === false && o.empty.name === 'TypeError' && String(o.empty.message).includes('empty module specifier'),
    fail());
  // 8. resolve is a function and import.meta.url is unchanged.
  check('8 typeof resolve === function, url unchanged',
    o.typeofResolve === 'function' && o.url === fixtureUrl,
    fail());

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
if (passed !== results.length) code = 1;
process.exit(code);
