// M121 Gate 1 — BiDi: synchronous cross-realm delivery.
// A sandbox dispatch runs the main realm's listeners for the same
// (node, type, phase) INSIDE the same walk, against a main-realm
// wrapper of the shared EventState — the deferred drain (M111–M113)
// is deleted, so every assertion here is measured INSIDE the same
// sandbox evaluate (shared-DOM observable), never by a later read.
//
// Puppeteer drives the page (main realm); a raw-WS BiDi client
// performs the cross-realm operations (named sandbox "iso").
//
// Assertions (9):
//   (sync-idl)   IDL-set `onclick` (no content attribute, probe §2.1
//                CLOSED-BY-PROBE) fires INSIDE the sandbox evaluate.
//   (sync-fire)  main `addEventListener` fires INSIDE the sandbox
//                evaluate (probe §2.4).
//   (stop)       main `stopPropagation` on an ancestor stops the
//                sandbox walk mid-walk: a sandbox bubble listener
//                on a HIGHER ancestor never runs (probe §2.2).
//   (prevent)    main `preventDefault` flips the sandbox
//                `dispatchEvent` return to `false` AND suppresses
//                the click default action (probe §2.3).
//   (default-1)  without preventDefault the default action runs
//                exactly once per dispatch (checkbox toggles
//                true, then false over two dispatches).
//   (window)     main window listeners fire INSIDE the sandbox
//                evaluate (probe §2.5).
//   (order)      VEYRA-DEFINED order (a), sandbox-first per
//                node/phase: both realms' target listeners append
//                to the shared title; the sandbox entry comes
//                first even though the main listener was registered
//                FIRST (the spec's single-registry registration
//                order is unobservable without a shared listener
//                registry — named follow-up; see eval §3.2).
//   (once)       a `once` main listener fires exactly once over
//                two sandbox dispatches.
//   (iso)        the sandbox sees no main globals.
//
// All assertions run even if an earlier one fails; the script exits 1 if
// any failed (summary JSON on stdout, per-assertion lines on stderr).
// The server is spawned here (debug `veyra bidi --port 0`) and killed in
// `finally`. Usage: node puppeteer-sync-delivery-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Sync Probe</title></head>' +
  '<body style="margin:0">' +
  '<button id="btn1">one</button>' +
  '<div id="outer2"><div id="mid2"><button id="btn2">two</button></div></div>' +
  '<input type="checkbox" id="cb">' +
  '<input type="checkbox" id="cb2">' +
  '<div id="mid4"><button id="btn4">four</button></div>' +
  '<button id="ord">order</button>' +
  '<button id="once">once</button>' +
  '<div id="p2flag"></div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const pageUrl = `http://127.0.0.1:${port}/page`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[puppeteer-sync-delivery-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => { serverErr += d.toString(); });
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) { clearTimeout(timer); resolve(m[1]); }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });

  const browser = await puppeteer.connect({ browserWSEndpoint: wsUrl, protocol: 'webDriverBiDi' });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(pageUrl, { timeout: 30_000 });

    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    ws.onmessage = (msg) => {
      let value;
      try { value = JSON.parse(msg.data); } catch { return; }
      if (value.type === 'event') return;
      const entry = pending.get(value.id);
      if (entry) { pending.delete(value.id); entry(value); }
    };
    await new Promise((resolve, reject) => {
      ws.onopen = resolve;
      ws.onerror = () => reject(new Error('raw WebSocket connect failed'));
      setTimeout(() => reject(new Error('raw WebSocket open timeout 10s')), 10_000);
    });
    const call = (method, params = {}) => {
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10_000);
        pending.set(id, (reply) => { clearTimeout(timer); resolve(reply); });
        ws.send(JSON.stringify({ id, method, params }));
      });
    };
    const ok = (reply, method) => {
      if (reply.type !== 'success') throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
      return reply.result;
    };
    ok(await call('session.status'), 'session.status');
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
    const ctxEntry = (tree.contexts ?? []).find((c) => c.url === pageUrl);
    if (!ctxEntry) throw new Error(`no context with url ${pageUrl}`);
    const context = ctxEntry.context;
    const rawEval = async (expression, target, extra = {}) => {
      const r = await call('script.evaluate', { expression, target, ...extra });
      return ok(r, `script.evaluate ${JSON.stringify(target)}`);
    };
    const rawEvalStr = async (expression, target, extra = {}) => {
      const r = await rawEval(expression, target, extra);
      return r.result?.type === 'string' ? r.result.value : undefined;
    };
    const rawEvalBool = async (expression, target, extra = {}) => {
      const r = await rawEval(expression, target, extra);
      return r.result?.type === 'boolean' ? r.result.value : undefined;
    };
    const ISO = { context, sandbox: 'iso' };

    // Main-realm setup: every assertion's main handler.
    await page.evaluate(() => {
      window.__idl = 0;
      window.__stopRan = 0;
      window.__prevRan = 0;
      window.__syncN = 0;
      window.__wmsg = 0;
      window.__won = 0;
      window.__onceN = 0;
      // (sync-idl) IDL-set onclick, NO content attribute on #btn1.
      document.getElementById('btn1').onclick = () => {
        window.__idl += 1;
        document.title = 'idl-fired';
      };
      // (stop) bubble listener on #outer2 stops propagation.
      document.getElementById('outer2').addEventListener('click', (e) => {
        window.__stopRan += 1;
        document.title = 'stopped';
        e.stopPropagation();
      }, false);
      // (prevent) target listener on #cb prevents default.
      document.getElementById('cb').addEventListener('click', (e) => {
        window.__prevRan += 1;
        document.title = 'prevented';
        e.preventDefault();
      }, false);
      // (sync-fire) bubble listener on #mid4 sets the sync observable.
      document.getElementById('mid4').addEventListener('click', () => {
        window.__syncN += 1;
        document.title = 'sync-fired';
      }, false);
      // (window) window message listeners.
      window.addEventListener('message', () => {
        window.__wmsg += 1;
        document.title = 'wmsg-fired';
      });
      window.onmessage = () => { window.__won += 1; };
      // (order) main target listener on #ord — registered FIRST
      // (before the sandbox listener below), so registration order
      // would put it first; the merged walk runs it second.
      document.getElementById('ord').addEventListener('click', () => {
        document.title += '|main';
      });
      // (once) main once listener on #once.
      document.getElementById('once').addEventListener('click', () => {
        window.__onceN += 1;
      }, { once: true });
      return true;
    });

    // (sync-idl) IDL-set onclick fires INSIDE the sandbox evaluate.
    const idlInside = await rawEvalStr(
      "document.getElementById('btn1').click(); document.title",
      ISO,
    );
    check('(sync-idl) IDL onclick fires INSIDE sandbox evaluate',
      idlInside === 'idl-fired', `inside: ${JSON.stringify(idlInside)}`);
    const idlAfter = await page.evaluate(() => window.__idl);
    check('(sync-idl) IDL handler ran exactly once',
      idlAfter === 1, `__idl: ${JSON.stringify(idlAfter)}`);

    // (stop) Main stopPropagation stops the sandbox walk mid-walk:
    // the sandbox body listener (HIGHER than #outer2) never runs.
    const stopInside = await rawEvalStr(
      "document.body.addEventListener('click', () => { document.getElementById('p2flag').textContent = 'body-ran'; }, false);" +
      "document.getElementById('btn2').click(); document.getElementById('p2flag').textContent",
      ISO,
    );
    check('(stop) sandbox higher-ancestor listener does NOT run',
      stopInside === '', `inside: ${JSON.stringify(stopInside)}`);
    const stopAfter = await page.evaluate(() => document.title + '|' + window.__stopRan);
    check('(stop) main stop listener ran, exactly once',
      stopAfter === 'stopped|1', `after: ${JSON.stringify(stopAfter)}`);

    // (prevent) Main preventDefault flips the sandbox
    // dispatchEvent return to false AND suppresses the toggle.
    const prevInside = await rawEvalStr(
      "document.title = 'Sync Probe';" +
      "const cb = document.getElementById('cb');" +
      "const r = cb.dispatchEvent(new Event('click', {cancelable: true}));" +
      "r + '|' + cb.checked + '|' + document.title",
      ISO,
    );
    check('(prevent) dispatchEvent returns false, no toggle',
      prevInside === 'false|false|prevented', `inside: ${JSON.stringify(prevInside)}`);
    const prevAfter = await page.evaluate(() => window.__prevRan);
    check('(prevent) main preventDefault ran, exactly once',
      prevAfter === 1, `__prevRan: ${JSON.stringify(prevAfter)}`);

    // (default-1) Without preventDefault the default action runs
    // exactly once per dispatch (toggle true, then false).
    const defInside = await rawEvalStr(
      "const c = document.getElementById('cb2');" +
      "const a = c.dispatchEvent(new Event('click', {cancelable: true}));" +
      "const first = c.checked;" +
      "const b = c.dispatchEvent(new Event('click', {cancelable: true}));" +
      "const second = c.checked;" +
      "a + '|' + first + '|' + b + '|' + second",
      ISO,
    );
    check('(default-1) default action runs exactly once per dispatch',
      defInside === 'true|true|true|false', `inside: ${JSON.stringify(defInside)}`);

    // (sync-fire) Main handler observable INSIDE the sandbox evaluate.
    const syncInside = await rawEvalStr(
      "document.title = 'Sync Probe';" +
      "document.getElementById('btn4').click(); document.title",
      ISO,
    );
    check('(sync-fire) main handler fires INSIDE sandbox evaluate',
      syncInside === 'sync-fired', `inside: ${JSON.stringify(syncInside)}`);
    const syncAfter = await page.evaluate(() => window.__syncN);
    check('(sync-fire) main handler ran exactly once',
      syncAfter === 1, `__syncN: ${JSON.stringify(syncAfter)}`);

    // (window) Main window listeners fire INSIDE the sandbox evaluate.
    const winInside = await rawEvalStr(
      "document.title = 'Sync Probe';" +
      "window.dispatchEvent(new Event('message')); document.title",
      ISO,
    );
    check('(window) main window listeners fire INSIDE sandbox evaluate',
      winInside === 'wmsg-fired', `inside: ${JSON.stringify(winInside)}`);
    const winAfter = await page.evaluate(() => window.__wmsg + '|' + window.__won);
    check('(window) main window listeners ran exactly once each',
      winAfter === '1|1', `after: ${JSON.stringify(winAfter)}`);

    // (order) Sandbox-first per node/phase, even though the main
    // listener was registered first.
    const orderInside = await rawEvalStr(
      "document.title = 't';" +
      "document.getElementById('ord').addEventListener('click', () => { document.title += '|sb'; });" +
      "document.getElementById('ord').click(); document.title",
      ISO,
    );
    check('(order) sandbox listener runs before main listener',
      orderInside === 't|sb|main', `inside: ${JSON.stringify(orderInside)}`);

    // (once) A once main listener fires exactly once over two
    // sandbox dispatches.
    await rawEvalStr(
      "document.getElementById('once').click(); document.getElementById('once').click(); 'done'",
      ISO,
    );
    const onceAfter = await page.evaluate(() => window.__onceN);
    check('(once) once main listener fires exactly once',
      onceAfter === 1, `__onceN: ${JSON.stringify(onceAfter)}`);

    // (iso) Sanity: the sandbox cannot see main globals.
    const sandboxSeesOnce = await rawEvalBool('typeof window.__onceN === "undefined"', ISO);
    check('(iso) sandbox sees no __onceN',
      sandboxSeesOnce === true, `typeof __onceN in sandbox: ${JSON.stringify(sandboxSeesOnce)}`);

    try { ws.close(); } catch { /* already closed */ }
    await browser.close();
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[puppeteer-sync-delivery-bidi] HARNESS ERROR: ${err.message}`);
  check('(harness) script completed without harness error', false, err.message);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }));
process.exit(failed.length === 0 ? 0 : 1);
