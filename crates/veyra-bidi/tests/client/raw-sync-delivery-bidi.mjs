// Gate 1 (M121): raw-WS BiDi — synchronous cross-realm delivery,
// proven WITHOUT a Puppeteer client: one raw-WS session drives the
// page (main realm) and the named sandbox "iso" directly over the
// protocol. Mirrors `puppeteer-sync-delivery-bidi.mjs` assertion
// for assertion, so a driver-level difference between the two
// gates would itself be visible.
//
// Assertions (9): (sync-idl), (sync-fire), (stop), (prevent),
// (default-1), (window), (order), (once), (iso) — same semantics
// as the Puppeteer gate; see its header for the per-assertion
// meaning. Every assertion is measured INSIDE the same sandbox
// evaluate (shared-DOM observable), never by a later read.
//
// Strict: any step failing exits non-zero with the error on
// stderr. The server is spawned here (debug `veyra bidi
// --port 0`) and killed in `finally`.
//
// Usage: node raw-sync-delivery-bidi.mjs
// Exit code 0 = every assertion passed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const WebSocket = require('ws');

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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

const results = [];
function check(name, cond, detail = '') {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[raw-sync-delivery-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
}

function fail(message) {
  throw new Error(message);
}

async function main() {
  const fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  });
  await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
  const port = fixture.address().port;
  const pageUrl = `http://127.0.0.1:${port}/page`;

  const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (chunk) => {
    serverErr += chunk.toString();
  });
  const wsUrl = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error('server did not print its ws URL in 10s')), 10000);
    server.stdout.on('data', (chunk) => {
      const match = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (match) {
        clearTimeout(timeout);
        resolve(match[1]);
      }
    });
    server.on('exit', (code) => {
      clearTimeout(timeout);
      reject(new Error(`server exited early with code ${code}: ${serverErr}`));
    });
  });
  console.error(`[raw-sync-delivery-bidi] bidi server at ${wsUrl}, fixture at ${pageUrl}`);

  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.onmessage = (msg) => {
    let value;
    try {
      value = JSON.parse(msg.data);
    } catch {
      return;
    }
    if (value.type === 'event') {
      events.push(value);
      return;
    }
    const entry = pending.get(value.id);
    if (entry) {
      pending.delete(value.id);
      entry(value);
    }
  };
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error('WebSocket connect failed'));
    setTimeout(() => reject(new Error('WebSocket open timeout 10s')), 10000);
  });
  function call(method, params = {}) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`${method} timed out after 10s`)), 10000);
      pending.set(id, (reply) => {
        clearTimeout(timeout);
        resolve(reply);
      });
      ws.send(JSON.stringify({ id, method, params }));
    });
  }
  function expectSuccess(reply, method) {
    if (reply.type !== 'success') {
      fail(`${method} failed: ${JSON.stringify(reply)}`);
    }
    return reply.result;
  }

  try {
    expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
    const ctx = expectSuccess(
      await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
      'browsingContext.create',
    ).context;
    expectSuccess(
      await call('browsingContext.navigate', { context: ctx, url: pageUrl, wait: 'complete' }),
      'browsingContext.navigate',
    );

    const MAIN = { context: ctx };
    const ISO = { context: ctx, sandbox: 'iso' };
    async function evalValue(expression, target) {
      const r = expectSuccess(
        await call('script.evaluate', { expression, target, awaitPromise: false }),
        `script.evaluate ${JSON.stringify(target)}`,
      );
      return r.result?.value;
    }

    // Main-realm setup: every assertion's main handler.
    await evalValue(
      `window.__idl = 0;
       window.__stopRan = 0;
       window.__prevRan = 0;
       window.__syncN = 0;
       window.__wmsg = 0;
       window.__won = 0;
       window.__onceN = 0;
       document.getElementById('btn1').onclick = () => {
         window.__idl += 1;
         document.title = 'idl-fired';
       };
       document.getElementById('outer2').addEventListener('click', (e) => {
         window.__stopRan += 1;
         document.title = 'stopped';
         e.stopPropagation();
       }, false);
       document.getElementById('cb').addEventListener('click', (e) => {
         window.__prevRan += 1;
         document.title = 'prevented';
         e.preventDefault();
       }, false);
       document.getElementById('mid4').addEventListener('click', () => {
         window.__syncN += 1;
         document.title = 'sync-fired';
       }, false);
       window.addEventListener('message', () => {
         window.__wmsg += 1;
         document.title = 'wmsg-fired';
       });
       window.onmessage = () => { window.__won += 1; };
       document.getElementById('ord').addEventListener('click', () => {
         document.title += '|main';
       });
       document.getElementById('once').addEventListener('click', () => {
         window.__onceN += 1;
       }, { once: true });
       true`,
      MAIN,
    );

    // (sync-idl)
    const idlInside = await evalValue(
      "document.getElementById('btn1').click(); document.title",
      ISO,
    );
    check('(sync-idl) IDL onclick fires INSIDE sandbox evaluate',
      idlInside === 'idl-fired', `inside: ${JSON.stringify(idlInside)}`);
    const idlAfter = await evalValue('window.__idl', MAIN);
    check('(sync-idl) IDL handler ran exactly once',
      idlAfter === 1, `__idl: ${JSON.stringify(idlAfter)}`);

    // (stop)
    const stopInside = await evalValue(
      "document.body.addEventListener('click', () => { document.getElementById('p2flag').textContent = 'body-ran'; }, false);" +
      "document.getElementById('btn2').click(); document.getElementById('p2flag').textContent",
      ISO,
    );
    check('(stop) sandbox higher-ancestor listener does NOT run',
      stopInside === '', `inside: ${JSON.stringify(stopInside)}`);
    const stopAfter = await evalValue("document.title + '|' + window.__stopRan", MAIN);
    check('(stop) main stop listener ran, exactly once',
      stopAfter === 'stopped|1', `after: ${JSON.stringify(stopAfter)}`);

    // (prevent)
    const prevInside = await evalValue(
      "document.title = 'Sync Probe';" +
      "const cb = document.getElementById('cb');" +
      "const r = cb.dispatchEvent(new Event('click', {cancelable: true}));" +
      "r + '|' + cb.checked + '|' + document.title",
      ISO,
    );
    check('(prevent) dispatchEvent returns false, no toggle',
      prevInside === 'false|false|prevented', `inside: ${JSON.stringify(prevInside)}`);
    const prevAfter = await evalValue('window.__prevRan', MAIN);
    check('(prevent) main preventDefault ran, exactly once',
      prevAfter === 1, `__prevRan: ${JSON.stringify(prevAfter)}`);

    // (default-1)
    const defInside = await evalValue(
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

    // (sync-fire)
    const syncInside = await evalValue(
      "document.title = 'Sync Probe';" +
      "document.getElementById('btn4').click(); document.title",
      ISO,
    );
    check('(sync-fire) main handler fires INSIDE sandbox evaluate',
      syncInside === 'sync-fired', `inside: ${JSON.stringify(syncInside)}`);
    const syncAfter = await evalValue('window.__syncN', MAIN);
    check('(sync-fire) main handler ran exactly once',
      syncAfter === 1, `__syncN: ${JSON.stringify(syncAfter)}`);

    // (window)
    const winInside = await evalValue(
      "document.title = 'Sync Probe';" +
      "window.dispatchEvent(new Event('message')); document.title",
      ISO,
    );
    check('(window) main window listeners fire INSIDE sandbox evaluate',
      winInside === 'wmsg-fired', `inside: ${JSON.stringify(winInside)}`);
    const winAfter = await evalValue("window.__wmsg + '|' + window.__won", MAIN);
    check('(window) main window listeners ran exactly once each',
      winAfter === '1|1', `after: ${JSON.stringify(winAfter)}`);

    // (order)
    const orderInside = await evalValue(
      "document.title = 't';" +
      "document.getElementById('ord').addEventListener('click', () => { document.title += '|sb'; });" +
      "document.getElementById('ord').click(); document.title",
      ISO,
    );
    check('(order) sandbox listener runs before main listener',
      orderInside === 't|sb|main', `inside: ${JSON.stringify(orderInside)}`);

    // (once)
    await evalValue(
      "document.getElementById('once').click(); document.getElementById('once').click(); 'done'",
      ISO,
    );
    const onceAfter = await evalValue('window.__onceN', MAIN);
    check('(once) once main listener fires exactly once',
      onceAfter === 1, `__onceN: ${JSON.stringify(onceAfter)}`);

    // (iso)
    const sandboxSeesOnce = await evalValue('typeof window.__onceN === "undefined"', ISO);
    check('(iso) sandbox sees no __onceN',
      sandboxSeesOnce === true, `typeof __onceN in sandbox: ${JSON.stringify(sandboxSeesOnce)}`);
  } finally {
    try { ws.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
}

try {
  await main();
} catch (err) {
  console.error(`[raw-sync-delivery-bidi] HARNESS ERROR: ${err.message}`);
  check('(harness) script completed without harness error', false, err.message);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }));
process.exit(failed.length === 0 ? 0 : 1);
