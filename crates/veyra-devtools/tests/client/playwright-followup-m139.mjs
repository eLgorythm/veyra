// M142 gate corrections: (a) `/lib/util.js` now serves ACAO `*`
// — check 4's cross-origin import is correctly refused without
// it under Tier 2 (the M139 fixture predates CORS enforcement);
// (b) the raw section selects the /parse page target by URL,
// not the first page target — the browser's initial about:blank
// tab (opaque origin) correctly refuses the no-ACAO imports,
// so check 7 reported (0, 0) on it. In M139–M141 the same
// wrong-target evaluate passed silently (modules loaded
// without CORS).
// M139 gate — the 6-item CORS follow-up bundle, permanent regression
// (CDP driver). Same fixture and checks as the BiDi twin
// (puppeteer-followup-m139-bidi.mjs); see its header for the gate
// corrections (M112 precedent) and the expected negative control
// (5/12 pass: checks 4, 5, 6, 8, 10 are controls/pins by design).
// The CDP differences: the driver is Playwright over CDP, and the
// raw section for checks 7/8 connects a raw WebSocket to the page
// target's `webSocketDebuggerUrl` (the raw-exception-line-col
// pattern) and asserts BOTH the `Runtime.evaluate` result
// exceptionDetails AND the `Runtime.exceptionThrown` event — both
// go through the same helper. Exit 0 = all 12 pass; exit 1 =
// failure (summary JSON).
// Usage: node playwright-followup-m139.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { createRequire } from 'node:module';
import { chromium } from 'playwright-core';

const require = createRequire(
  new URL(
    '../../../../crates/veyra-bidi/tests/client/node_modules/ws/package.json',
    import.meta.url,
  ),
);
const WebSocket = require('ws');

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const main = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml);
    return;
  }
  if (url.pathname === '/parse') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(parseHtml);
    return;
  }
  if (url.pathname === '/err.mjs') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("throw new Error('dyn-boom');\n");
    return;
  }
  if (url.pathname === '/prim.mjs') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("throw 'prim-reason';\n");
    return;
  }
  if (url.pathname === '/w.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end('self.__mark = 1;\n');
    return;
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});
await new Promise((r) => main.listen(0, '127.0.0.1', r));
const mainOrigin = `http://127.0.0.1:${main.address().port}`;

let pageHtml = '';
const xorigin = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const path = url.pathname;
  const method = req.method;
  if (method === 'OPTIONS') {
    if (path === '/put-noacao.json') {
      res.writeHead(204, { 'access-control-allow-methods': 'PUT' });
      res.end();
      return;
    }
    if (path === '/put-star-cred.json') {
      res.writeHead(204, {
        'access-control-allow-origin': '*',
        'access-control-allow-methods': 'PUT',
      });
      res.end();
      return;
    }
    res.writeHead(204, { 'access-control-allow-origin': '*' });
    res.end();
    return;
  }
  switch (path) {
    case '/put-noacao.json':
    case '/put-star-cred.json':
      res.writeHead(200, {
        'content-type': 'application/json',
        'access-control-allow-origin': '*',
      });
      res.end('{"put":1}');
      return;
    case '/lib/util.js':
      // M142: the import in check 4 is cross-origin, so under
      // CORS Tier 2 it resolves ONLY with an ACAO on the
      // response — the M139 fixture served none, and the
      // [control] import was correctly refused. ACAO `*`
      // restores the control (a `same-origin` import from any
      // origin passes on `*`).
      res.writeHead(200, {
        'content-type': 'text/javascript',
        'access-control-allow-origin': '*',
      });
      res.end('export const v = 42;\n');
      return;
    default:
      res.writeHead(404, { 'content-type': 'text/plain' });
      res.end('not found');
  }
});
await new Promise((r) => xorigin.listen(0, '127.0.0.1', r));
const xOrigin = `http://127.0.0.1:${xorigin.address().port}`;

const parseHtml =
  '<!DOCTYPE html><html><head><title>parse</title></head><body><div id="after">unset</div>' +
  '<script>\n\nconst x = ;\n</script>' +
  '<script>document.getElementById("after").textContent = "second-ran";</script>' +
  '</body></html>';

pageHtml =
  '<!DOCTYPE html><html><head><title>M139 Page</title></head><body>' +
  '<div id="out">unset</div><div id="resolve">unset</div>' +
  '<script type="importmap">' +
  JSON.stringify({ imports: { 'app/': null, 'app/lib/': `${xOrigin}/lib/` } }) +
  '</script>' +
  '<script type="module">' +
  'const o = {};' +
  'try { o.zero = { ok: false, value: import.meta.resolve() }; }' +
  'catch (e) { o.zero = { ok: true, name: e.name, message: e.message }; }' +
  'try { o.one = { ok: true, url: import.meta.resolve("./x.js") }; }' +
  'catch (e) { o.one = { ok: false, name: e.name, message: e.message }; }' +
  'document.getElementById("resolve").textContent = JSON.stringify(o);' +
  '</script>' +
  '<script>' +
  'const X = ' + JSON.stringify(xOrigin) + ';' +
  'const out = window.__out = {};' +
  'const write = () => { document.getElementById("out").textContent = JSON.stringify(out); };' +
  'const run = async () => {' +
  'try { await fetch(X + "/put-noacao.json", { method: "PUT" }); out.pre1 = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.pre1 = { ok: true, name: e.name, message: e.message }; } write();' +
  'try { await fetch(X + "/put-star-cred.json", { method: "PUT", credentials: "include" }); out.pre2 = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.pre2 = { ok: true, name: e.name, message: e.message }; } write();' +
  'try { await import("app/blocked.js"); out.map3 = { ok: false, note: "resolved unexpectedly" }; }' +
  'catch (e) { out.map3 = { ok: true, name: e.name, message: e.message }; } write();' +
  'try { const m = await import("app/lib/util.js"); out.map4 = { ok: true, v: m.v }; }' +
  'catch (e) { out.map4 = { ok: false, name: e.name, message: e.message }; } write();' +
  '}; run();' +
  '</script>' +
  '</body></html>';

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[followup-m139-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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
  const pageErrors = [];
  page.on('pageerror', (e) => pageErrors.push(e?.message ?? String(e)));
  const evalSafe = async (fn, ...args) => {
    try {
      const value = await Promise.race([
        page.evaluate(fn, ...args),
        new Promise((_, rej) => setTimeout(() => rej(new Error('evaluate watchdog 10s')), 10_000)),
      ]);
      return { ok: true, value };
    } catch (e) { return { ok: false, error: e?.message ?? String(e) }; }
  };
  const waitOut = async () => {
    let out = null;
    let resolve = null;
    for (let i = 0; i < 100 && (out === null || resolve === null); i++) {
      const r = await evalSafe(() => document.getElementById('out').textContent);
      if (r.ok && typeof r.value === 'string' && r.value.startsWith('{')) {
        try {
          const parsed = JSON.parse(r.value);
          if (['pre1', 'pre2', 'map3', 'map4'].every((k) => Object.prototype.hasOwnProperty.call(parsed, k))) out = parsed;
        } catch { out = null; }
      }
      const rr = await evalSafe(() => document.getElementById('resolve').textContent);
      if (rr.ok && typeof rr.value === 'string' && rr.value.startsWith('{')) {
        try { resolve = JSON.parse(rr.value); } catch { resolve = null; }
      }
      if (out === null || resolve === null) await new Promise((res) => setTimeout(res, 100));
    }
    return { out: out || {}, resolve: resolve || {} };
  };

  await page.goto(`${mainOrigin}/page`);
  const { out: o, resolve: rv } = await waitOut();
  const fail = (detail) => `out=${JSON.stringify(o).slice(0, 400)} resolve=${JSON.stringify(rv).slice(0, 300)}${detail ? ' ' + detail : ''}`;

  check('1 preflight without ACAO rejects, CORS preflight failed',
    o.pre1?.ok === true && o.pre1.name === 'TypeError'
      && String(o.pre1.message).includes('CORS preflight failed'),
    fail());
  check('2 preflight ACAO * + include rejects, CORS preflight failed',
    o.pre2?.ok === true && o.pre2.name === 'TypeError'
      && String(o.pre2.message).includes('CORS preflight failed'),
    fail());
  check('3 null prefix blocks import, blocked by import map',
    o.map3?.ok === true && o.map3.name === 'TypeError'
      && String(o.map3.message).includes('blocked by import map'),
    fail());
  check('4 longer URL prefix beats shorter null prefix, import resolves [control]',
    o.map4?.ok === true && o.map4.v === 42,
    fail());
  check('5 resolve() 0-arg TypeError names "undefined", no arity wording [pin]',
    rv.zero?.ok === true && rv.zero.name === 'TypeError'
      && String(rv.zero.message).includes('undefined')
      && !String(rv.zero.message).includes('1 argument required'),
    fail());
  check('6 resolve("./x.js") still resolves to an absolute URL [control]',
    rv.one?.ok === true && rv.one.url === `${mainOrigin}/x.js`,
    fail());

  const oh9 = await evalSafe(() => {
    const d = document.createElement('div');
    d.id = 'x'; d.textContent = 'old';
    const p = document.createElement('div');
    p.id = 'parent'; p.appendChild(d);
    document.body.appendChild(p);
    d.outerHTML = '<p id="y">new</p>';
    return JSON.stringify({ xGone: document.getElementById('x') === null, inner: document.getElementById('parent').innerHTML });
  });
  let oh9v = {};
  try { oh9v = JSON.parse(oh9.value ?? '{}'); } catch { oh9v = {}; }
  check('9 outerHTML setter replaces node, #x gone, #y in parent',
    oh9.ok === true && oh9v.xGone === true && oh9v.inner === '<p id="y">new</p>',
    `eval=${JSON.stringify(oh9).slice(0, 300)}`);
  const oh10 = await evalSafe(() => {
    const d = document.createElement('div');
    d.textContent = 'x';
    let threw = 'no';
    try { d.outerHTML = '<p>y</p>'; } catch (e) { threw = e.name; }
    return JSON.stringify({ threw, outer: d.outerHTML });
  });
  let oh10v = {};
  try { oh10v = JSON.parse(oh10.value ?? '{}'); } catch { oh10v = {}; }
  check('10 outerHTML setter on parentless node is a no-op [control]',
    oh10.ok === true && oh10v.threw === 'no' && oh10v.outer === '<div>x</div>',
    `eval=${JSON.stringify(oh10).slice(0, 300)}`);

  const ua12 = await evalSafe(async () => {
    const u = navigator.userAgentData;
    const he = await u.getHighEntropyValues(['platform', 'uaFullVersion']);
    return JSON.stringify({
      brand: u.brands[0].brand, mobile: u.mobile, platform: u.platform,
      hePlatform: he.platform, heUaFull: he.uaFullVersion,
    });
  });
  let ua12v = {};
  try { ua12v = JSON.parse(ua12.value ?? '{}'); } catch { ua12v = {}; }
  check('12 userAgentData brands/mobile/platform + getHighEntropyValues',
    ua12.ok === true && ua12v.brand === 'Veyra' && ua12v.mobile === false
      && ua12v.platform === 'Linux' && ua12v.hePlatform === 'Linux'
      && ua12v.heUaFull === '0.1',
    `eval=${JSON.stringify(ua12).slice(0, 300)}`);

  let w11 = { t: null, c: null, s: null };
  let w11err = '';
  try {
    await page.evaluate((u) => { window.__w = new Worker(u); }, `${mainOrigin}/w.js`);
    let workers = null;
    for (let i = 0; i < 100 && workers === null; i++) {
      const list = page.workers();
      if (list.length === 1) workers = list;
      else await new Promise((res) => setTimeout(res, 100));
    }
    if (workers) {
      const w = workers[0];
      w11.t = await w.evaluate(() => typeof XMLSerializer);
      w11.c = await w.evaluate(() => {
        try { return new XMLSerializer() instanceof XMLSerializer ? 'instance' : 'not-instance'; }
        catch (e) { return 'throw:' + e.name; }
      });
      w11.s = await w.evaluate(() => {
        try { new XMLSerializer().serializeToString({}); return 'no-throw'; }
        catch (e) { return e.name; }
      });
      await page.evaluate(() => window.__w.terminate());
    } else {
      w11err = `no worker listed after 10s (workers=${page.workers().length})`;
    }
  } catch (e) { w11err = e?.message ?? String(e); }
  check('11 worker XMLSerializer present, constructs, serializeToString({}) TypeError',
    w11.t === 'function' && w11.c === 'instance' && w11.s === 'TypeError',
    `w11=${JSON.stringify(w11)} err=${w11err}`);

  // 8 (parse half, PIN): the page parse error carries its real
  // position in the driver-visible message. The single check-8
  // verdict (parse half + numeric half) is recorded AFTER the raw
  // section below.
  await page.goto(`${mainOrigin}/parse`);
  await new Promise((res) => setTimeout(res, 1200));
  const afterParse = await evalSafe(() => document.getElementById('after').textContent);
  const parseErr = pageErrors.find((m) => m.includes('at line 3, col 11'));
  const parse8ok = parseErr !== undefined && afterParse.value === 'second-ran';
  const parse8detail = `pageErrors=${JSON.stringify(pageErrors).slice(0, 400)} after=${JSON.stringify(afterParse)}`;

  // 7 + 8 (numeric half): RAW CDP section. The numeric
  // exceptionDetails are invisible to the driver (Playwright's
  // evaluate error carries only the description), so this section
  // opens a raw WebSocket to the page target and reads
  // `Runtime.evaluate` exceptionDetails + the
  // `Runtime.exceptionThrown` event directly.
  let raw7 = null;
  let raw7ev = null;
  let raw8 = null;
  let raw8ev = null;
  let rawErr = '';
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    // M142: the page under test is /parse — NOT the first page
    // target. The browser always has an initial about:blank tab
    // (id 1); `find(type === 'page')` grabbed it, and an
    // opaque-origin document's no-ACAO module import is
    // CORRECTLY refused under Tier 2, so check 7 reported
    // (0, 0). In M139–M141 the same wrong-target evaluate
    // passed silently (modules loaded without CORS). Select
    // the target by URL.
    const target = list.find((e) => e.type === 'page' && e.url === `${mainOrigin}/parse`);
    if (!target) throw new Error('no /parse page target in /json/list');
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      ws.on('open', resolve);
      ws.on('error', reject);
    });
    let id = 0;
    const pending = new Map();
    const exceptionEvents = [];
    ws.on('message', (data) => {
      const value = JSON.parse(data.toString());
      if (value.id !== undefined && pending.has(value.id)) {
        pending.get(value.id)(value);
        pending.delete(value.id);
        return;
      }
      if (value.method === 'Runtime.exceptionThrown') exceptionEvents.push(value.params);
    });
    const send = (method, params) => new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      const msg = { id: mid, method };
      if (params !== undefined) msg.params = params;
      ws.send(JSON.stringify(msg));
    });
    const withWatchdog = (promise, ms, label) => Promise.race([
      promise,
      new Promise((_, reject) => setTimeout(() => reject(new Error(`TIMEOUT ${label} after ${ms}ms`)), ms)),
    ]);
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const evalThrow = async (expression) => {
      const before = exceptionEvents.length;
      const r = await withWatchdog(
        send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }),
        10_000,
        `evaluate ${expression}`,
      );
      if (r.error) throw new Error(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
      await sleep(300);
      return { details: r.result?.exceptionDetails, newEvents: exceptionEvents.slice(before) };
    };
    const enable = await send('Runtime.enable', {});
    if (enable.result === undefined) throw new Error(`Runtime.enable failed: ${JSON.stringify(enable)}`);
    const pageEnable = await send('Page.enable', {});
    if (pageEnable.result === undefined) throw new Error(`Page.enable failed: ${JSON.stringify(pageEnable)}`);
    const t7 = await evalThrow(`import('${mainOrigin}/err.mjs')`);
    raw7 = t7.details;
    raw7ev = t7.newEvents[0]?.exceptionDetails ?? null;
    const t8 = await evalThrow(`import('${mainOrigin}/prim.mjs')`);
    raw8 = t8.details;
    raw8ev = t8.newEvents[0]?.exceptionDetails ?? null;
    ws.close();
  } catch (e) { rawErr = e?.message ?? String(e); }
  const pos = (d) => (d ? `(${d.lineNumber}, ${d.columnNumber})` : '<none>');
  check('7 dynamic import of module throwing Error reports (0, 6), result + event',
    raw7?.lineNumber === 0 && raw7?.columnNumber === 6
      && raw7ev?.lineNumber === 0 && raw7ev?.columnNumber === 6,
    `result ${pos(raw7)} event ${pos(raw7ev)} err=${rawErr}`);
  const prim8ok = raw8?.lineNumber === 0 && raw8?.columnNumber === 0
    && raw8ev?.lineNumber === 0 && raw8ev?.columnNumber === 0;
  check('8 page parse error real position + module-primitive (0, 0), result + event [pin]',
    parse8ok && prim8ok,
    `parse: ${parse8detail} | prim result ${pos(raw8)} event ${pos(raw8ev)} err=${rawErr}`);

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
