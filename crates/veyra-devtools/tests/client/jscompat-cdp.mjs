// JS Standard Compatibility Tests (testing #3, §§3.2, 3.3) — Playwright CDP path.
// Playwright over CDP (chromium.connectOverCDP) against `veyra devtools` (debug build).
// Fixtures: tests/jscompat-fixtures/ served from a local HTTP server.
// Every check reads a DOM marker back (execution inside Veyra's runtime,
// not the client's Node runtime). DEFERRED is a recorded outcome, never
// a failure. Exit 0 = all non-deferred checks passed, exit 1 otherwise
// (summary JSON on stdout). One SendRequest retry per goto (testing #2
// Finding 2: stale keep-alive after idle); both attempts are logged.
// Usage: node jscompat-cdp.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { WebSocketServer } from 'ws';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const FIXTURES = new URL(
  '../../../../tests/jscompat-fixtures/',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const MIME = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.json': 'application/json',
};
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const file = path.join(FIXTURES, decodeURIComponent(url.pathname));
  if (!file.startsWith(FIXTURES) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    res.writeHead(404, { 'content-type': 'text/plain' });
    res.end('not found');
    return;
  }
  res.writeHead(200, { 'content-type': MIME[path.extname(file)] ?? 'application/octet-stream' });
  res.end(fs.readFileSync(file));
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixturePort = fixture.address().port;
const furl = (name) => `http://127.0.0.1:${fixturePort}/${name}`;
// M137: a second fixture server on another random port — a different
// port IS a different origin per `same_origin` — serving the same
// fixture dir, so `cross-origin-lib.mjs` loads cross-origin.
const xorigin = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const file = path.join(FIXTURES, decodeURIComponent(url.pathname));
  if (!file.startsWith(FIXTURES) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    res.writeHead(404, { 'content-type': 'text/plain' });
    res.end('not found');
    return;
  }
  // M138: the xorigin server allows CORS ONLY for /data.json
  // (Access-Control-Allow-Origin: *); every other path serves
  // no ACAO header, so it is the deny side of the (F) checks.
  // M142: EXCEPT /cross-origin-lib.mjs — the (B) check imports
  // it cross-origin, and under CORS Tier 2 a no-ACAO module
  // response is correctly refused, so the (B) check failed
  // with a TypeError. ACAO `*` restores it: the check pins
  // that cross-origin modules LOAD when CORS allows.
  const headers = { 'content-type': MIME[path.extname(file)] ?? 'application/octet-stream' };
  if (url.pathname === '/data.json' || url.pathname === '/cross-origin-lib.mjs') headers['access-control-allow-origin'] = '*';
  res.writeHead(200, headers);
  res.end(fs.readFileSync(file));
});
await new Promise((resolve) => xorigin.listen(0, '127.0.0.1', resolve));
const xurl = (name) => `http://127.0.0.1:${xorigin.address().port}/${name}`;

// WS echo server for the browser-apis section (different port = cross-origin by design).
const wss = new WebSocketServer({ port: 0 });
wss.on('connection', (ws) => {
  ws.on('message', (data, isBinary) => { ws.send(isBinary ? data : data.toString()); });
});
await new Promise((resolve) => wss.on('listening', resolve));
const wsUrl = `ws://127.0.0.1:${wss.address().port}/`;

const results = [];
const deferreds = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[jscompat-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};
const deferred = (name, reason) => {
  deferreds.push({ name, reason });
  console.error(`[jscompat-cdp] DEFERRED ${name}: ${reason}`);
};

let code = 0;
const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const pageErrors = [];
try {
  const cdpPort = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`server did not print its port in 10s: ${serverErr}`)), 10_000);
    const check = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    };
    server.stdout.on('data', check);
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited early with code ${c}: ${serverErr}`)); });
    check();
  });
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  page.setDefaultTimeout(30_000);
  page.on('pageerror', (e) => pageErrors.push(String(e?.message ?? e)));

  const text = (id) => page.evaluate((i) => document.getElementById(i)?.textContent ?? '<missing>', id);
  const waitText = async (id, timeoutMs = 8000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const t = await text(id);
      if (t !== 'unset' && t !== '<missing>') return t;
      await sleep(100);
    }
    return text(id);
  };
  const waitValue = async (id, want, timeoutMs = 8000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const t = await text(id);
      if (t === want) return t;
      await sleep(100);
    }
    return text(id);
  };
  const goto = async (name) => {
    // One retry on the known stale keep-alive SendRequest failure.
    try {
      await page.goto(furl(name), { timeout: 30_000 });
    } catch (e) {
      const msg = String(e?.message ?? e);
      if (msg.includes('SendRequest')) {
        console.error(`[jscompat-cdp] NOTE goto ${name} hit stale keep-alive SendRequest, retrying once`);
        await page.goto(furl(name), { timeout: 30_000 });
      } else throw e;
    }
  };

  // ---- A. Script loading & execution -------------------------------------
  await goto('basic-script.html');
  check('(A) inline script runs', (await text('out')) === 'arith:42,str:foobar', await text('out'));
  check('(A) external script runs in document order',
    (await text('order')) === 's1,s2,s3', await text('order'));
  check('(A) global scope shared across scripts',
    (await text('g1')) === 'g1:number:42,ext:ext-ok', await text('g1'));
  check('(A) function declaration hoisting',
    (await text('hoist')) === 'hoist:hoisted-ok', await text('hoist'));
  check('(A) script after a throwing script still runs',
    (await text('after-error')) === 'ran', await text('after-error'));
  const errs = await text('errs');
  check('(A) window.onerror records the thrown error',
    errs.includes('boom-1'), errs);
  await sleep(300);
  // Note: only basic-script.html has run so far, so any pageerror here
  // is the boom-1 throw. CDP preserves the message (testing #2 §5),
  // so the strict message check applies on this path.
  check('(A) pageerror surfaces the script error (automation-level)',
    pageErrors.some((m) => m.includes('boom-1')),
    `pageErrors=${JSON.stringify(pageErrors)}`);

  // ---- A2. Variables & functions ------------------------------------------
  await goto('variables-functions.html');
  check('(A) var/let/const + redeclaration',
    (await text('vars')) === 'var:1,let:2,const:3,redecl:b,counter:0', await text('vars'));
  check('(A) functions, arrows, defaults, rest',
    (await text('funcs')) === 'add:5,arrow:8,arrowBlock:50,outer:inner,default:6,rest:3', await text('funcs'));
  check('(A) strict mode: undeclared assignment throws ReferenceError',
    (await text('strict')) === 'strict:throws:ReferenceError', await text('strict'));
  check('(A) var on window, let/const not on window',
    (await text('scope')) === 'window.v1:true,window.l1:true,window.add:function', await text('scope'));

  // ---- B. ECMAScript: arrays / objects / modern ---------------------------
  await goto('arrays-objects.html');
  check('(B) arrays: map/filter/reduce/indexOf/includes',
    (await text('arrays')) === 'len:6,map:2,4,6,8,10,12,filter:2,4,6,reduce:21,idx:2,includes:true', await text('arrays'));
  check('(B) objects, destructuring, spread, template literals',
    (await text('objects')) === 'prop:1,two,method:5,destr:1,two,3,1,2,3,4,5,6,spread:1,2,99,5,tpl:hello world 2', await text('objects'));
  check('(B) classes, Map/Set, Symbol, optional chaining, nullish',
    (await text('modern')) === 'class:rex speaks woof,instanceof:true,map:10,3,set:3,true,symbol:symbol,desc,optchain:fallback,1,nullish:n,0,,false', await text('modern'));

  // ---- C. DOM integration --------------------------------------------------
  await goto('dom-manipulation.html');
  const domOut = await text('out');
  check('(C) document/body/title/getElementById/querySelector(All)',
    domOut.includes('document:object') && domOut.includes('body:BODY') && domOut.includes('title:DOM Manipulation')
    && domOut.includes('byId:alpha') && domOut.includes('qs:beta') && domOut.includes('qsa:2')
    && domOut.includes('qsAllText:one,two'),
    domOut);
  check('(C) createElement/appendChild/setAttribute/getAttribute',
    domOut.includes('created:made') && domOut.includes('getAttr:7') && domOut.includes('setAttr:42'),
    domOut);
  check('(C) innerHTML write + textContent + removeChild',
    domOut.includes('innerHTML:<span>inner</span>') && domOut.includes('innerText:alpha')
    && domOut.includes('removeChild:2->1'),
    domOut);
  const probes = await text('probes');
  check('(C) outerHTML + XMLSerializer + classList + firstElementChild present (M133)',
    probes === 'classList:object,outerHTML:string,XMLSerializer:function,firstElementChild:object', probes);

  // ---- D. Events ------------------------------------------------------------
  await goto('event-handling.html');
  await waitText('lifecycle');
  check('(D) DOMContentLoaded fires before load',
    (await text('lifecycle')) === 'dcl,load', await text('lifecycle'));
  await page.click('#btn');
  check('(D) click via automation dispatches to addEventListener',
    (await text('click')) === '1', await text('click'));
  await page.evaluate(() => document.getElementById('btn').click());
  check('(D) JS .click() dispatches to addEventListener',
    (await text('click')) === '2', await text('click'));
  await sleep(300);
  check('(D) removeEventListener: removed handler never fires',
    (await text('removed')) === '0', await text('removed'));
  await page.click('#child');
  check('(D) bubbling: child listener runs before parent',
    (await text('bubble')) === 'child,parent', await text('bubble'));
  await page.click('#child2');
  check('(D) stopPropagation: parent listener does not fire',
    (await text('stopped')) === 'child2', await text('stopped'));
  await page.evaluate(() => {
    const inp = document.getElementById('inp');
    inp.value = 'typed';
    inp.dispatchEvent(new Event('input', { bubbles: true }));
  });
  check('(D) input event carries the new value',
    (await text('inputlog')) === 'input:typed', await text('inputlog'));
  await page.click('#inp');
  const focusedAfterClick = await page.evaluate(() => document.activeElement?.id ?? '<none>');
  check('(D) mouse click moves focus to the clicked input',
    focusedAfterClick === 'inp', focusedAfterClick);
  // Focus from JS first (redundant since M126 — the click above now
  // focuses; kept as a belt-and-braces step, not a workaround).
  await page.evaluate(() => { document.getElementById('inp').focus(); });
  await page.keyboard.type('b');
  check('(D) keyboard event: keydown handler records e.key',
    (await text('keylog')) === 'key:b', await text('keylog'));
  await page.evaluate(() => {
    document.getElementById('btn').dispatchEvent(new CustomEvent('cust', { detail: 42 }));
  });
  check('(D) CustomEvent with detail',
    (await text('custom')) === 'detail:42', await text('custom'));
  check('(D) MouseEvent constructor + dispatchEvent',
    (await text('mouseev')) === 'bubbles:true,type:mousedown', await text('mouseev'));

  // ---- E. Async --------------------------------------------------------------
  await goto('async-execution.html');
  const order = await waitText('order', 8000);
  check('(E) microtask runs before macrotask (event-loop order)',
    order === 'sync,promise,queue,timeout', order);
  const timeoutMs = Number((await waitText('timeout')).replace('fired:', ''));
  check('(E) setTimeout fires at ~real time (M114)',
    timeoutMs >= 40 && timeoutMs <= 400, `ms=${timeoutMs}`);
  check('(E) setInterval fires repeatedly, clearInterval stops it',
    (await waitValue('interval', '3', 8000)) === '3', await text('interval'));
  const promiseText = await waitText('promise');
  check('(E) Promise resolution value + rejection caught',
    promiseText === 'resolved:42|rejected:rej-x', promiseText);
  check('(E) async/await result',
    (await waitText('awaited')) === 'awaited:42', await text('awaited'));
  check('(E) requestAnimationFrame fires',
    (await waitText('raf')) === 'raf-fired', await text('raf'));

  // ---- E2. Promise / microtask detail ----------------------------------------
  await goto('promise-microtask.html');
  check('(E) promise chain order',
    (await waitText('chain')) === 'a1,b2,c3', await text('chain'));
  check('(E) Promise.all preserves order',
    (await waitText('all')) === 'x,y,z', await text('all'));
  check('(E) Promise.race: first settled wins',
    (await waitText('race')) === 'fast', await text('race'));
  check('(E) rejection: catch + rethrow caught again',
    (await waitText('reject')) === 'caught:boom-rej|caught2:boom-2', await text('reject'));
  check('(E) async/await sequencing with a timer',
    (await waitText('awaitorder')) === 'start,one,two,end', await text('awaitorder'));
  check('(E) Promise.finally runs',
    (await waitText('finally')) === 'finally-ran', await text('finally'));

  // ---- B2. ES modules ---------------------------------------------------------
  await goto('module-loading.html');
  check('(B) ES module static import (named exports)',
    (await waitText('mod')) === 'answer:42,greet:hi veyra', await text('mod'));
  check('(B) ES module dynamic import() default export',
    (await waitText('dyn')) === 'default:default-ok', await text('dyn'));
  const metaText = await waitText('meta');
  check('(B) import.meta.url is the module URL',
    metaText.startsWith('meta-url:http://127.0.0.1:') && metaText.endsWith('/module-loading.html'), metaText);
  check('(B) top-level await in a module',
    (await waitText('tla')) === 'tla-ok', await text('tla'));
  const resolveText = await waitText('resolve');
  check('(B) import.meta.resolve',
    resolveText === `resolve:http://127.0.0.1:${fixturePort}/sibling.js`, resolveText);
  const mapsText = await waitText('maps');
  check('(B) import maps',
    mapsText === 'maps:lib-ok', mapsText);
  await page.evaluate((u) => {
    import(u).then((m) => { document.getElementById('xorigin').textContent = 'xorigin:' + m.v; })
      .catch((e) => { document.getElementById('xorigin').textContent = 'xorigin-error:' + e.name; });
  }, xurl('cross-origin-lib.mjs'));
  const xoriginText = await waitText('xorigin');
  check('(B) cross-origin modules',
    xoriginText === 'xorigin:x-origin-ok', xoriginText);

  // ---- F. Browser APIs --------------------------------------------------------
  await goto('browser-apis.html');
  await page.evaluate((u) => { window.__wsUrl = u; }, wsUrl);
  await waitText('ws', 10000);
  check('(F) console methods callable',
    (await text('console')) === 'console-ok', await text('console'));
  const urlText = await text('url');
  check('(F) URL parsing (host/port/path/search/hash/proto) + URLSearchParams',
    urlText === 'href:https://example.com:8080/p/a/th?q=1&r=2,host:example.com,port:8080,path:/p/a/th,search:?q=1&r=2,hash:#frag,proto:https:,sp:1,true,a=1&b=2&c=3'
    || urlText === 'href:https://example.com:8080/p/a/th?q=1&r=2#frag,host:example.com,port:8080,path:/p/a/th,search:?q=1&r=2,hash:#frag,proto:https:,sp:1,true,a=1&b=2&c=3',
    urlText);
  const hrefFrag = await page.evaluate(() => new URL('https://example.com:8080/p/a/th?q=1&r=2#frag').href);
  check('(F) URL.href includes the fragment (WHATWG)',
    hrefFrag === 'https://example.com:8080/p/a/th?q=1&r=2#frag', hrefFrag);
  check('(F) fetch same-origin',
    (await waitText('fetch')) === 'status:200,body:{"hello":"world","n":42}', await text('fetch'));
  // M138: the two (F) cross-origin checks replace the old
  // same-origin-only-policy check. The driver injects the
  // xorigin URLs via evaluate (same pattern as the M137
  // `xorigin` module check) — the fixture HTML cannot know the
  // random xorigin port.
  await page.evaluate((u) => {
    fetch(u).then((r) => r.text().then((t) => { document.getElementById('fetchx-allow').textContent = 'cross-ok:' + r.status + ':' + r.type + ':' + t; }))
      .catch((e) => { document.getElementById('fetchx-allow').textContent = 'cross-rejected:' + e.name; });
  }, xurl('data.json'));
  await page.evaluate((u) => {
    fetch(u).then(() => { document.getElementById('fetchx-deny').textContent = 'cross-ok-unexpected'; })
      .catch((e) => { document.getElementById('fetchx-deny').textContent = 'cross-rejected:' + e.name; });
  }, xurl('data-deny.json'));
  check('(F) fetch cross-origin with CORS allow succeeds',
    (await waitText('fetchx-allow')) === 'cross-ok:200:cors:{"hello":"world","n":42}', await text('fetchx-allow'));
  check('(F) fetch cross-origin without CORS allow rejects',
    (await waitText('fetchx-deny')).startsWith('cross-rejected:'), await text('fetchx-deny'));
  // M151 (re-run 4): two (F) no-cors checks — fetch() mode 'no-cors'
  // resolves cross-origin to opaque (type opaque, status 0, ok false,
  // url '', empty headers, null body) and same-origin to basic with
  // body + headers intact. Same evaluate-injection pattern as the
  // M138 cross-origin checks above (the fixture cannot know the
  // random xorigin port). Count: 78 -> 80 (see §I reconciliation).
  await page.evaluate((u) => {
    fetch(u, { mode: 'no-cors' }).then((r) => r.text().then((t) => { document.getElementById('fetchx-nocors-x').textContent = 'nocors-x:' + r.type + ':' + r.status + ':' + r.ok + ':' + r.url + ':' + (r.headers.get('content-type') ?? 'null') + ':' + t; }))
      .catch((e) => { document.getElementById('fetchx-nocors-x').textContent = 'nocors-x-rejected:' + e.name; });
  }, xurl('data.json'));
  await page.evaluate((u) => {
    fetch(u, { mode: 'no-cors' }).then((r) => r.text().then((t) => { document.getElementById('fetchx-nocors-same').textContent = 'nocors-same:' + r.type + ':' + r.status + ':' + r.ok + ':' + (r.headers.get('content-type') ?? 'null') + ':' + t; }))
      .catch((e) => { document.getElementById('fetchx-nocors-same').textContent = 'nocors-same-rejected:' + e.name; });
  }, furl('data.json'));
  check('(F) fetch no-cors cross-origin resolves opaque',
    (await waitText('fetchx-nocors-x')) === 'nocors-x:opaque:0:false::null:', await text('fetchx-nocors-x'));
  check('(F) fetch no-cors same-origin resolves basic with body + headers',
    (await waitText('fetchx-nocors-same')) === 'nocors-same:basic:200:true:application/json:{"hello":"world","n":42}', await text('fetchx-nocors-same'));
  // M139: userAgentData (item 6) + outerHTML setter (item 5).
  check('(F) navigator.userAgentData low-entropy values',
    (await waitText('navigator-ua')) === 'brand:Veyra,mobile:false,platform:Linux', await text('navigator-ua'));
  check('(F) outerHTML setter replaces the node',
    (await waitText('outerhtml-set')) === 'src:true,dst:P,text:new', await text('outerhtml-set'));
  check('(F) XHR async',
    (await waitText('xhr')) === 'status:200,body:{"hello":"world","n":42}', await text('xhr'));
  check('(F) XHR sync throws (async-only)',
    (await text('xhrsync')).startsWith('sync-throws:'), await text('xhrsync'));
  const storageText = await text('storage');
  check('(F) localStorage/sessionStorage set/get/remove',
    storageText === 'ls:ls-v,ss:ss-v,lsLen:1,lsAfterRemove:null', storageText);
  check('(F) MutationObserver delivers childList records',
    (await waitText('mo')) === 'records:1:childList', await text('mo'));
  check('(F) WebSocket echo (Tier 1)',
    (await text('ws')) === 'echo:hello-ws', await text('ws'));
  const navText = await text('navigator');
  check('(F) navigator: userAgent + platform present (M134)',
    navText === 'maxTouch:0,ua:Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id),platform:Linux x86_64', navText);
  // history: pushState/back/forward driven from here (the fixture only
  // registers the popstate listener). back() reloads the document, so
  // the popstate marker is read via window.__pop BEFORE any reload can
  // wipe it — in practice it is absent (see finding).
  await page.evaluate(() => { history.pushState({}, '', '/page2'); });
  await sleep(300);
  check('(F) history.pushState changes the tab URL',
    page.url() === furl('page2'), page.url());
  const pushedPath = await page.evaluate(() => location.pathname);
  check('(F) location.pathname reflects the pushed URL',
    pushedPath === '/page2', pushedPath);
  await page.evaluate(() => { history.back(); });
  await sleep(1500);
  check('(F) history.back returns the tab URL',
    page.url() === furl('browser-apis.html'), page.url());
  const popMark = await page.evaluate(() => window.__pop);
  check('(F) popstate fires on history.back',
    typeof popMark === 'string' && popMark.startsWith('popstate:'), String(popMark));
  await page.evaluate(() => { history.forward(); });
  await sleep(1500);
  check('(F) history.forward returns to the pushed URL',
    page.url() === furl('page2'), page.url());
  // storage persistence across navigations (set after the history
  // sequence so the back() document reload cannot interfere).
  await page.evaluate(() => { localStorage.setItem('persist-k', 'persist-v'); });
  await page.evaluate((u) => { location.href = u; }, furl('basic-script.html'));
  const navDeadline = Date.now() + 10_000;
  while (!page.url().includes('basic-script.html') && Date.now() < navDeadline) await sleep(100);
  check('(F) location.href assignment navigates',
    page.url().includes('basic-script.html'), page.url());
  check('(F) localStorage persists across same-origin navigations',
    (await page.evaluate(() => localStorage.getItem('persist-k'))) === 'persist-v');
  check('(F) sessionStorage persists in the same tab',
    (await page.evaluate(() => sessionStorage.getItem('ss-k'))) === 'ss-v');


  // ---- H. Modern surface M161-M182 (re-run 7 T-06) ---------------------------
  // Added 2026-12-10: the suite was frozen at 80 checks since run 4;
  // section H covers the M161-M182 surface in the cross-driver net.
  await goto('modern-surface.html');
  const scopeText = await waitText('scope-out');
  check('(H) import maps resolve bare specifier', scopeText === 'lib:lib-ok', scopeText);
  const workerText = await waitText('worker-out');
  check('(H) worker navigator + Headers in worker',
    workerText.startsWith('worker-nav:string:') && workerText.endsWith(':function'), workerText);
  const hEval = async (src) => page.evaluate(src).catch((e) => 'driver-threw:' + e.message);
  check('(H) Headers ctor/append/get/iteration',
    (await hEval(`(() => { const h = new Headers([['X-B','2'],['X-A','1']]); h.append('X-A','3');
      return h.get('x-a') + '|' + [...h.keys()].join(','); })()`)) === '1, 3|x-a,x-b');
  check('(H) fetch bodyUsed flips after read',
    (await hEval(`(async () => { const r = await fetch('data.json');
      const before = r.bodyUsed; await r.text(); return before + '->' + r.bodyUsed; })()`)) === 'false->true');
  check('(H) Request ctor + clone + headers',
    (await hEval(`(() => { const r = new Request('http://127.0.0.1/x', { method: 'POST', headers: { 'X-A': '1' }, body: 'b' });
      const c = r.clone(); return [r.method, c.headers.get('x-a'), r.url.endsWith('/x')].join('|'); })()`)) === 'POST|1|true');
  check('(H) Response ctor + json()',
    (await hEval(`(async () => { const r = new Response('{"a":1}', { status: 201, headers: { 'content-type': 'application/json' } });
      const j = await r.json(); return [r.status, j.a, r.ok].join('|'); })()`)) === '201|1|true');
  check('(H) TextEncoder/TextDecoder round-trip',
    (await hEval(`(() => { const bytes = new TextEncoder().encode('héllo');
      return new TextDecoder().decode(bytes) + '|' + bytes.length; })()`)) === 'héllo|6');
  check('(H) sibling family',
    (await hEval(`(() => { const host = document.createElement('div');
      host.innerHTML = '<p>a</p>text<b>b</b>';
      const p = host.querySelector('p'); const b = host.querySelector('b');
      return [p.nextElementSibling === b, b.previousElementSibling === p,
        p.nextSibling.nodeType, host.firstElementChild === p, host.lastElementChild === b].join('|'); })()`)) === 'true|true|3|true|true');
  check('(H) ErrorEvent + DOMException constructors',
    (await hEval(`(() => { const e = new ErrorEvent('error', { message: 'm', filename: 'f', lineno: 2 });
      const d = new DOMException('x', 'AbortError');
      return [e.message, e.filename, e.lineno, d.name, d.code].join('|'); })()`)) === 'm|f|2|AbortError|20');
  check('(H) reportError fires error event with identity',
    (await hEval(`(() => { let got = null;
      const h = (e) => { got = e; };
      window.addEventListener('error', h);
      const err = new Error('reported-h');
      reportError(err);
      window.removeEventListener('error', h);
      return got ? (got.message + '|' + (got.error === err)) : 'none'; })()`)) === 'reported-h|true');
  check('(H) timer throw reaches window.onerror',
    (await hEval(`(async () => { let got = 'none';
      const h = (e) => { got = e.message; };
      window.addEventListener('error', h);
      setTimeout(() => { throw new Error('timer-h'); }, 0);
      await new Promise((r) => setTimeout(r, 500));
      window.removeEventListener('error', h);
      return got; })()`)) === 'timer-h');
  check('(H) location.hash set/get after settle',
    (await hEval(`(async () => { location.hash = 'h-section';
      await new Promise((r) => setTimeout(r, 400));
      return location.hash; })()`)) === '#h-section');
  check('(H) createDocumentFragment moves children',
    (await hEval(`(() => { const host = document.createElement('div');
      const f = document.createDocumentFragment();
      const s = document.createElement('span'); s.textContent = 'frag';
      f.appendChild(s); host.appendChild(f);
      return [host.textContent, f.childNodes.length, s.parentNode === host].join('|'); })()`)) === 'frag|0|true');
  await page.evaluate((u) => { window.__wsUrl = u; }, wsUrl);
  check('(H) WebSocket binary frame echo',
    (await hEval(`(async () => {
      const ws = new WebSocket(window.__wsUrl);
      ws.binaryType = 'arraybuffer';
      const opened = await new Promise((resolve) => {
        ws.onopen = () => resolve(true);
        ws.onerror = () => resolve(false);
        setTimeout(() => resolve(false), 5000);
      });
      if (!opened) return 'not-open';
      const reply = new Promise((resolve) => {
        ws.onmessage = (m) => resolve(m.data);
        setTimeout(() => resolve('timeout'), 5000);
      });
      ws.send(new Uint8Array([1, 2, 3, 250]).buffer);
      const data = await reply;
      ws.close();
      if (data instanceof ArrayBuffer) return 'binary:' + Array.from(new Uint8Array(data)).join(',');
      return 'other:' + typeof data + ':' + String(data).slice(0, 30);
    })()`)) === 'binary:1,2,3,250');
  check('(H) fetch(Request) round-trip',
    (await hEval(`(async () => { const r = await fetch(new Request('data.json'));
      return r.status + ':' + (await r.text()); })()`)) === '200:{"hello":"world","n":42}');
  check('(H) XHR upload object + ProgressEvent ctor',
    (await hEval(`(() => { const x = new XMLHttpRequest();
      const pe = new ProgressEvent('progress', { loaded: 3, total: 10, lengthComputable: true });
      return [typeof x.upload, pe.loaded, pe.total, pe.lengthComputable].join('|'); })()`)) === 'object|3|10|true');

  // ---- I. Surface M183-M189 + @supports/innerText (re-run 8 T8-01/T8-07) ----
  // Added 2026-12-12: section H stopped at M182; section I covers
  // encode_fragment (M183), cloneNode/append/prepend (M186), event
  // deviations (M187), isSecureContext + document.timeline (M188),
  // Range mutation + Selection.setBaseAndExtent (M189), plus the
  // older @supports (M147) / innerText hidden (M48) coverage hole.
  // Count: 96 -> 121 (18 + 6 + 1 dynamic PIN). One labeled PIN: URL constructor
  // fragment space is not percent-encoded (location.hash is).
  check('(I) location.hash fragment percent-encode after settle',
    (await hEval(`(async () => { location.hash = 'a b#c';
      await new Promise((r) => setTimeout(r, 500));
      return location.hash; })()`)) === '#a%20b#c');
  check('(I) URL ctor fragment space percent-encode (M200 A200-H35)',
    (await hEval(`new URL('http://127.0.0.1/p#a b').hash`)) === '#a%20b');
  check('(I) cloneNode deep clones subtree',
    (await hEval(`(() => { const o = document.createElement('div');
      o.innerHTML = '<span>a<b>b</b></span>';
      const c = o.cloneNode(true);
      return [c.innerHTML, c.querySelector('span') !== o.querySelector('span')].join('|'); })()`)) === '<span>a<b>b</b></span>|true');
  check('(I) cloneNode shallow has no children',
    (await hEval(`(() => { const o = document.createElement('div');
      o.innerHTML = '<span>a</span>';
      return o.cloneNode(false).childNodes.length; })()`)) === 0);
  check('(I) append multi-arg nodes + strings',
    (await hEval(`(() => { const host = document.createElement('div');
      const s = document.createElement('span'); s.textContent = 'x';
      host.append(s, 'tail');
      return host.innerHTML; })()`)) === '<span>x</span>tail');
  check('(I) prepend multi-arg order',
    (await hEval(`(() => { const host = document.createElement('div');
      host.innerHTML = '<i>mid</i>';
      const s = document.createElement('span'); s.textContent = 'x';
      host.prepend('head', s);
      return host.innerHTML; })()`)) === 'head<span>x</span><i>mid</i>');
  check('(I) eventPhase capture/target/bubble',
    (await hEval(`(() => { const host = document.createElement('div');
      const kid = document.createElement('span');
      host.appendChild(kid); document.body.appendChild(host);
      const phases = [];
      host.addEventListener('p', (e) => phases.push('cap:' + e.eventPhase), true);
      kid.addEventListener('p', (e) => phases.push('tgt:' + e.eventPhase));
      host.addEventListener('p', (e) => phases.push('bub:' + e.eventPhase));
      kid.dispatchEvent(new Event('p', { bubbles: true }));
      host.remove();
      return phases.join(','); })()`)) === 'cap:1,tgt:2,bub:3');
  check('(I) stopImmediatePropagation blocks sibling listeners',
    (await hEval(`(() => { const el = document.createElement('div');
      let n = 0;
      el.addEventListener('s', (e) => { n++; e.stopImmediatePropagation(); });
      el.addEventListener('s', () => { n += 10; });
      el.dispatchEvent(new Event('s'));
      return n; })()`)) === 1);
  check('(I) passive preventDefault is a no-op',
    (await hEval(`(() => { const el = document.createElement('div');
      let prevented = 'unset';
      el.addEventListener('t', (e) => { e.preventDefault(); prevented = e.defaultPrevented; }, { passive: true });
      el.dispatchEvent(new Event('t', { cancelable: true }));
      return prevented; })()`)) === false);
  check('(I) composedPath window + target chain',
    (await hEval(`(() => { const host = document.createElement('div');
      const kid = document.createElement('span');
      host.appendChild(kid); document.body.appendChild(host);
      let path = [];
      kid.addEventListener('c', (e) => { path = e.composedPath().map((n) => n === window ? 'window' : (n.tagName || n.nodeName)); });
      kid.dispatchEvent(new Event('c', { bubbles: true, composed: true }));
      host.remove();
      return path.join(','); })()`)) === 'SPAN,DIV,BODY,HTML,#document,window');
  check('(I) isTrusted false for synthetic events',
    (await hEval(`(() => { const el = document.createElement('div');
      let trusted = 'unset';
      el.addEventListener('u', (e) => { trusted = e.isTrusted; });
      el.dispatchEvent(new Event('u'));
      return trusted; })()`)) === false);
  check('(I) isSecureContext loopback true',
    (await hEval(`[typeof isSecureContext, isSecureContext].join('|')`)) === 'boolean|true');
  check('(I) document.timeline.currentTime monotonic',
    (await hEval(`(async () => { const a = document.timeline.currentTime;
      await new Promise((r) => setTimeout(r, 50));
      const b = document.timeline.currentTime;
      return [typeof a, b >= a].join('|'); })()`)) === 'number|true');
  check('(I) Range extractContents moves fragment',
    (await hEval(`(() => { const host = document.createElement('div');
      host.innerHTML = 'a<span>b</span>c';
      const r = document.createRange();
      r.setStart(host, 0); r.setEnd(host, 2);
      const frag = r.extractContents();
      const holder = document.createElement('div');
      holder.appendChild(frag);
      return [holder.innerHTML, host.innerHTML].join('|'); })()`)) === 'a<span>b</span>|c');
  check('(I) Range cloneContents copies without removing',
    (await hEval(`(() => { const host = document.createElement('div');
      host.innerHTML = 'a<span>b</span>c';
      const r = document.createRange();
      r.setStart(host, 0); r.setEnd(host, 2);
      const holder = document.createElement('div');
      holder.appendChild(r.cloneContents());
      return [holder.innerHTML, host.innerHTML].join('|'); })()`)) === 'a<span>b</span>|a<span>b</span>c');
  check('(I) Range deleteContents removes span',
    (await hEval(`(() => { const t = document.createTextNode('0123456789');
      const host = document.createElement('div');
      host.appendChild(t); document.body.appendChild(host);
      const r = document.createRange();
      r.setStart(t, 2); r.setEnd(t, 8);
      r.deleteContents();
      const out = t.data;
      host.remove();
      return out; })()`)) === '0189');
  check('(I) Range surroundContents wraps',
    (await hEval(`(() => { const host = document.createElement('div');
      host.innerHTML = 'a<span>b</span>c';
      document.body.appendChild(host);
      const r = document.createRange();
      r.selectNode(host.querySelector('span'));
      r.surroundContents(document.createElement('em'));
      const out = host.innerHTML;
      host.remove();
      return out; })()`)) === 'a<em><span>b</span></em>c');
  check('(I) Selection.setBaseAndExtent',
    (await hEval(`(() => { const host = document.createElement('div');
      host.textContent = 'hello world';
      document.body.appendChild(host);
      const sel = getSelection();
      sel.setBaseAndExtent(host.firstChild, 0, host.firstChild, 5);
      const out = [sel.toString(), sel.rangeCount].join('|');
      sel.removeAllRanges();
      host.remove();
      return out; })()`)) === 'hello|1');
  check('(I) CSS.supports true conditions + logic',
    (await hEval(`[CSS.supports('(display: grid)'), CSS.supports('(display: grid) and (color: red)'), CSS.supports('not (display: grid)')].join('|')`)) === 'true|true|false');
  check('(I) CSS.supports false property + selector()',
    (await hEval(`[CSS.supports('(nope-prop: x)'), CSS.supports('(nope-prop: x) or (display: flex)'), CSS.supports('selector(div > p)')].join('|')`)) === 'false|true|true');
  check('(I) @supports true rule applied (static fixture)',
    (await hEval(`getComputedStyle(document.getElementById('sup-a')).getPropertyValue('color')`)) === '#010203');
  check('(I) @supports false rule skipped (static fixture)',
    (await hEval(`getComputedStyle(document.getElementById('sup-b')).getPropertyValue('color')`)) === '#090909');
  check('(I) innerText excludes display:none (static fixture)',
    (await hEval(`document.getElementById('inner-display').innerText.replace(/\\n/g, '/')`)) === 'vis1/vis2');
  check('(I) innerText excludes visibility:hidden (static fixture)',
    (await hEval(`document.getElementById('inner-vis').innerText.replace(/\\n/g, '/')`)) === 'vis1/vis2');
  check('(I) dynamic style/innerText recalculated (M219)',
    (await hEval(`(() => { const style = document.createElement('style');
      style.textContent = '@supports (display: grid) { #sup-dyn { color: rgb(1,2,3) } }';
      document.head.appendChild(style);
      const el = document.createElement('div'); el.id = 'sup-dyn';
      document.body.appendChild(el);
      const host = document.createElement('div');
      host.innerHTML = '<p>vis1</p><p style="display:none">hid1</p><p>vis2</p>';
      document.body.appendChild(host);
      const out = [getComputedStyle(el).getPropertyValue('color'), host.innerText].join('|');
      style.remove(); el.remove(); host.remove();
      return out; })()`)) === '#010203|vis1\nvis2');

  // ---- J. Surface M190-M194 (re-run 9 T9-01) -------------------------------
  // Added 2026-12-13: section I stopped at M189; section J covers
  // postMessage (M191), visibilityState (M192), structuredClone +
  // MessageChannel (M193), CSS.escape + unhandledrejection +
  // toStringTag sweep + reportError filename (M194).
  // Count: 121 -> 141 (20 checks).
  check('(J) postMessage self data/origin/source async',
    (await hEval(`(async () => {
      const order = [];
      const p = new Promise((res) => {
        const h = (e) => { if (e.data === 'j-self') { order.push('handler');
          removeEventListener('message', h);
          res([e.origin === location.origin, e.source === window, e.isTrusted,
            e instanceof MessageEvent].join('|')); } };
        addEventListener('message', h);
      });
      window.postMessage('j-self', '*');
      order.push('sync');
      const shape = await p;
      return order.join(',') + '|' + shape; })()`)) === 'sync,handler|true|true|true|true');
  check('(J) postMessage targetOrigin mismatch drop, slash deliver',
    (await hEval(`(async () => {
      const got = [];
      const h = (e) => { if (typeof e.data === 'string' && e.data.startsWith('j-')) got.push(e.data); };
      addEventListener('message', h);
      window.postMessage('j-wrong', 'http://127.0.0.1:9');
      window.postMessage('j-slash', '/');
      await new Promise((r) => setTimeout(r, 400));
      removeEventListener('message', h);
      return got.join(','); })()`)) === 'j-slash');
  check('(J) MessageEvent ctor defaults',
    (await hEval(`(() => { const e = new MessageEvent('message', { data: 42, origin: 'https://example.com' });
      return [e.data, e.origin, e.source, e.lastEventId, e.ports.length].join('|'); })()`)) === '42|https://example.com|||0');
  check('(J) visibilityState foreground visible + hidden false',
    (await hEval(`[document.visibilityState, document.hidden].join('|')`)) === 'visible|false');
  check('(J) document.hasFocus foreground true',
    (await hEval(`document.hasFocus()`)) === true);
  check('(J) structuredClone fidelity + isolation',
    (await hEval(`(() => { const src = { u: undefined, nan: NaN, nested: { a: [1, { b: 2 }] }, when: new Date(99) };
      const c = structuredClone(src);
      src.nested.a[1].b = 77;
      return ['u' in c, Number.isNaN(c.nan), c.nested.a[1].b, c.when instanceof Date, c.when.getTime()].join('|'); })()`)) === 'true|true|2|true|99');
  check('(J) structuredClone DataCloneError function/symbol',
    (await hEval(`(() => { const t = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };
      return [t(() => structuredClone(() => {})), t(() => structuredClone(Symbol('s')))].join('|'); })()`)) === 'DataCloneError|DataCloneError');
  check('(J) structuredClone transfer ArrayBuffer neuters sender',
    (await hEval(`(() => { const ab = new Uint8Array([4, 5]).buffer;
      const c = structuredClone(ab, { transfer: [ab] });
      return [ab.byteLength, [...new Uint8Array(c)].join(',')].join('|'); })()`)) === '0|4,5');
  check('(J) MessageChannel async delivery',
    (await hEval(`(async () => { const ch = new MessageChannel();
      const order = [];
      const p = new Promise((res) => { ch.port2.onmessage = (e) => { order.push('handler'); res(e.data); }; });
      ch.port1.postMessage('j-port');
      order.push('sync');
      const data = await p;
      return order.join(',') + '|' + data; })()`)) === 'sync,handler|j-port');
  check('(J) MessageChannel queue-before-start flush',
    (await hEval(`(async () => { const ch = new MessageChannel();
      ch.port1.postMessage('q1'); ch.port1.postMessage('q2');
      await new Promise((r) => setTimeout(r, 150));
      const got = [];
      ch.port2.addEventListener('message', (e) => got.push(e.data));
      const before = got.length;
      ch.port2.start();
      await new Promise((r) => setTimeout(r, 250));
      return before + '|' + got.join(','); })()`)) === '0|q1,q2');
  check('(J) MessagePort close drops later posts',
    (await hEval(`(async () => { const ch = new MessageChannel();
      const got = [];
      ch.port2.onmessage = (e) => got.push(e.data);
      ch.port1.postMessage('before');
      await new Promise((r) => setTimeout(r, 200));
      ch.port2.close();
      ch.port1.postMessage('after');
      await new Promise((r) => setTimeout(r, 200));
      return got.join(','); })()`)) === 'before');
  check('(J) postMessage transfer port to self',
    (await hEval(`(async () => { const ch = new MessageChannel();
      const got = new Promise((res) => {
        const h = (e) => { if (e.data === 'j-portmsg') { removeEventListener('message', h);
          e.ports[0].onmessage = (ev) => res(ev.data); } };
        addEventListener('message', h);
        setTimeout(() => res('timeout'), 2500);
      });
      window.postMessage('j-portmsg', '*', [ch.port2]);
      await new Promise((r) => setTimeout(r, 250));
      ch.port1.postMessage('via-port');
      return got; })()`)) === 'via-port');
  check('(J) CSS.escape leading digit + ident',
    (await hEval(`[CSS.escape('1a'), CSS.escape('a-b_c')].join('|')`)) === '\\31 a|a-b_c');
  check('(J) CSS.escape lone dash + space + control',
    (await hEval(`[CSS.escape('-'), CSS.escape('a b'), CSS.escape('\\x01')].join('|')`)) === '\\-|a\\ b|\\1 ');
  check('(J) unhandledrejection fires cancelable',
    (await hEval(`(async () => { const seen = [];
      const h = (e) => seen.push([e.reason?.message, e.cancelable].join('|'));
      addEventListener('unhandledrejection', h);
      Promise.reject(new Error('j-unhandled'));
      await new Promise((r) => setTimeout(r, 350));
      removeEventListener('unhandledrejection', h);
      return seen.join(';'); })()`)) === 'j-unhandled|true');
  check('(J) rejectionhandled after late catch',
    (await hEval(`(async () => { const seen = [];
      const h1 = (e) => seen.push('unhandled:' + e.reason?.message);
      const h2 = (e) => seen.push('handled:' + e.reason?.message);
      addEventListener('unhandledrejection', h1);
      addEventListener('rejectionhandled', h2);
      const p = Promise.reject(new Error('j-late'));
      await new Promise((r) => setTimeout(r, 250));
      p.catch(() => {});
      await new Promise((r) => setTimeout(r, 250));
      removeEventListener('unhandledrejection', h1);
      removeEventListener('rejectionhandled', h2);
      return seen.join(','); })()`)) === 'unhandled:j-late,handled:j-late');
  check('(J) timely catch suppresses unhandledrejection',
    (await hEval(`(async () => { const seen = [];
      const h = (e) => seen.push(e.reason?.message);
      addEventListener('unhandledrejection', h);
      const p = Promise.reject(new Error('j-timely'));
      p.catch(() => {});
      await new Promise((r) => setTimeout(r, 350));
      removeEventListener('unhandledrejection', h);
      return seen.length; })()`)) === 0);
  check('(J) Symbol.toStringTag window/navigator',
    (await hEval(`[Object.prototype.toString.call(window), Object.prototype.toString.call(navigator)].join('|')`)) === '[object Window]|[object Navigator]');
  check('(J) Symbol.toStringTag element/IDBDatabase',
    (await hEval(`(async () => { const db = await new Promise((res) => {
        const rq = indexedDB.open('jtag', 1);
        rq.onupgradeneeded = () => rq.result.createObjectStore('s');
        rq.onsuccess = () => res(rq.result);
        rq.onerror = () => res(null);
      });
      const out = [Object.prototype.toString.call(document.body),
        db ? Object.prototype.toString.call(db) : 'no-db'].join('|');
      if (db) db.close();
      return out; })()`)) === '[object HTMLBodyElement]|[object IDBDatabase]');
  check('(J) reportError filename is page URL',
    (await hEval(`(async () => { const seen = [];
      const h = (e) => seen.push([e.message, e.filename === location.href].join('|'));
      addEventListener('error', h);
      reportError(new Error('j-report'));
      await new Promise((r) => setTimeout(r, 300));
      removeEventListener('error', h);
      return seen.join(';'); })()`)) === 'j-report|true');

  // ---- K. M195-M198 surfaces (re-run 10) --------------------------------------
  check('(K) ResizeObserver initial entry async',
    (await hEval(`(async () => { const d = document.createElement('div');
      d.style.cssText = 'width:60px;height:20px'; document.body.appendChild(d);
      const seen = [];
      const ro = new ResizeObserver((es) => seen.push(Math.round(es[0].contentRect.width)));
      ro.observe(d);
      const sync = seen.length;
      await new Promise((r) => setTimeout(r, 400));
      ro.disconnect(); d.remove();
      return sync + '|' + seen.join(','); })()`)) === '0|60');
  check('(K) blob URL fetch + revoke fails',
    (await hEval(`(async () => { const u = URL.createObjectURL(new Blob(['k-blob'], { type: 'text/plain' }));
      const t = await (await fetch(u)).text();
      URL.revokeObjectURL(u);
      let after = 'ok'; try { await fetch(u); } catch (e) { after = e.name; }
      return [u.startsWith('blob:'), t, after !== 'ok'].join('|'); })()`)) === 'true|k-blob|true');
  check('(K) structuredClone Error subclass + DOMException',
    (await hEval(`(() => { const a = structuredClone(new TypeError('k-type'));
      const b = structuredClone(new DOMException('k-dom', 'AbortError'));
      return [a instanceof TypeError, a.message, b instanceof DOMException, b.name, b.message].join('|'); })()`)) === 'true|k-type|true|AbortError|k-dom');
  check('(K) structuredClone Map/Set/bigint/circular identity',
    (await hEval(`(() => { const o = { n: 12345678901234567890n, m: new Map(), s: new Set([1, 2]) };
      o.self = o; o.m.set(o, 'self-key');
      const c = structuredClone(o);
      return [String(c.n), c.self === c, c.m.get(c), c.s.has(2)].join('|'); })()`)) === '12345678901234567890|true|self-key|true');
  check('(K) File + DataTransfer + atob/btoa surface',
    (await hEval(`(() => { const f = new File(['ab'], 'k.txt', { type: 'text/plain' });
      const dt = new DataTransfer(); dt.items.add(f);
      return [f instanceof Blob, f.name, dt.files.length, dt.files[0].name, atob(btoa('k'))].join('|'); })()`)) === 'true|k.txt|1|k.txt|k');
  check('(K) URL.createObjectURL type validation',
    (await hEval(`(() => { const t = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };
      return [t(() => URL.createObjectURL({})), typeof URL.revokeObjectURL].join('|'); })()`)) === 'TypeError|function');
  check('(K) ResizeObserver validation throws',
    (await hEval(`(() => { const t = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };
      return [t(() => new ResizeObserver()), t(() => new ResizeObserver(() => {}).observe(null))].join('|'); })()`)) === 'TypeError|TypeError');
  check('(K) structuredClone Blob/File bytes',
    (await hEval(`(async () => { const c = structuredClone(new Blob(['k-bytes'], { type: 'text/x' }));
      return [c instanceof Blob, c.type, await c.text()].join('|'); })()`)) === 'true|text/x|k-bytes');

  // ---- G. Execution through automation ----------------------------------------
  const sum = await page.evaluate(() => 1 + 1);
  check('(G) evaluate returns primitives', sum === 2, JSON.stringify(sum));
  const obj = await page.evaluate(() => ({ a: 1, b: [2, 3], c: { d: 'x' } }));
  check('(G) evaluate returns objects/arrays by value',
    JSON.stringify(obj) === '{"a":1,"b":[2,3],"c":{"d":"x"}}', JSON.stringify(obj));
  const undef = await page.evaluate(() => undefined);
  check('(G) evaluate returns undefined', undef === undefined, JSON.stringify(undef));
  const nul = await page.evaluate(() => null);
  check('(G) evaluate returns null', nul === null, JSON.stringify(nul));
  const titleAfter = await page.evaluate(() => { document.title = 'G-check'; return document.title; });
  check('(G) evaluate inspects + mutates the DOM', titleAfter === 'G-check', titleAfter);
  try {
    const h = await page.evaluateHandle(() => document.body);
    const el = h.asElement();
    const tag = el ? await h.evaluate((node) => node.tagName) : null;
    check('(G) evaluateHandle returns a live element handle',
      el !== null && tag === 'BODY', `tag=${tag}`);
  } catch (e) {
    check('(G) evaluateHandle returns a live element handle', false, String(e?.message ?? e));
  }
  try {
    await page.evaluate(() => { throw new Error('hello-msg'); });
    check('(G) evaluate exception propagates to the client', false, 'no throw');
  } catch (e) {
    // CDP preserves the message (testing #2 §5) — strict check.
    check('(G) evaluate exception propagates to the client',
      String(e?.message ?? '').includes('hello-msg'),
      `name=${JSON.stringify(e?.name)} message=${JSON.stringify(e?.message)}`);
  }
  try {
    await page.evaluate(() => nosuchfn());
    check('(G) ReferenceError propagates', false, 'no throw');
  } catch (e) {
    check('(G) ReferenceError propagates',
      String(e?.message ?? '').includes('nosuchfn'),
      `name=${JSON.stringify(e?.name)} message=${JSON.stringify(e?.message)}`);
  }

  await browser.close();
} catch (error) {
  console.error(`[jscompat-cdp] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
  xorigin.close();
  wss.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
  deferred: deferreds.map((d) => d.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
