// Gate 2 (M28): raw-WebSocket CDP smoke for `Node.prototype.dispatchEvent`.
// Spawns `veyra devtools --port 0`, navigates the blank tab to a
// local fixture, then dispatches already-constructed events from
// `Runtime.evaluate` and checks the propagation order, the
// cancelable return value, and `document.dispatchEvent` — the same
// calls a real automation client makes.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-node-dispatch.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';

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

const fixtureHtml =
  '<!doctype html><title>Veyra Node Dispatch Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="app"><div id="target">Target text</div><div id="sibling">sib</div></div>' +
  '</body>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => {
  serverOut += d;
});
server.stderr.on('data', (d) => {
  serverErr += d;
});
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () =>
      reject(
        new Error(
          `server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`,
        ),
      ),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) {
      clearTimeout(timer);
      resolve(Number(m[1]));
    }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

const fail = (message) => {
  console.error(`FAIL: ${message}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

const assert = (cond, message) => {
  if (!cond) fail(message);
};

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  assert(page, 'a page target exists in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
    }
    // Events are ignored here.
  });
  const send = (method, params) =>
    new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      const msg = { id: mid, method };
      if (params !== undefined) msg.params = params;
      ws.send(JSON.stringify(msg));
    });

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // Evaluate `expression` and return its JSON-stringified value.
  const evaluate = async (expression) => {
    const reply = await send('Runtime.evaluate', {
      expression: `JSON.stringify((() => { ${expression} })())`,
      returnByValue: true,
    });
    assert(
      reply.result?.result?.value !== undefined,
      `evaluate succeeds: ${JSON.stringify(reply)}`,
    );
    return JSON.parse(reply.result.result.value);
  };

  // 1. Full bubble order + return value true.
  const order = await evaluate(`
    window.__order = [];
    window.addEventListener('t', () => __order.push('window-capture'), true);
    window.addEventListener('t', () => __order.push('window-bubble'), false);
    document.addEventListener('t', () => __order.push('doc-capture'), true);
    document.addEventListener('t', () => __order.push('doc-bubble'), false);
    document.getElementById('app').addEventListener('t', () => __order.push('app-capture'), true);
    document.getElementById('app').addEventListener('t', () => __order.push('app-bubble'), false);
    document.getElementById('target').addEventListener('t', () => __order.push('target'));
    const returned = document.getElementById('target').dispatchEvent(new CustomEvent('t', {bubbles: true, cancelable: true}));
    return {order: window.__order, returned};
  `);
  assert(
    JSON.stringify(order.order) ===
      JSON.stringify([
        'window-capture',
        'doc-capture',
        'app-capture',
        'target',
        'app-bubble',
        'doc-bubble',
        'window-bubble',
      ]),
    `bubble order is exact: ${JSON.stringify(order)}`,
  );
  assert(order.returned === true, `dispatchEvent returns true: ${JSON.stringify(order)}`);

  // 2. cancelable + preventDefault -> false.
  const cancelled = await evaluate(`
    const t = document.getElementById('target');
    t.addEventListener('c', (e) => { e.preventDefault(); });
    return t.dispatchEvent(new CustomEvent('c', {bubbles: true, cancelable: true}));
  `);
  assert(cancelled === false, `preventDefault makes dispatchEvent return false: ${cancelled}`);

  // 3. document.dispatchEvent runs the document listener.
  const docDispatch = await evaluate(`
    window.__docRan = false;
    window.__docTargetIsDoc = false;
    document.addEventListener('d', (e) => {
      window.__docRan = true;
      window.__docTargetIsDoc = (e.target === document);
    });
    const returned = document.dispatchEvent(new CustomEvent('d', {bubbles: true}));
    return {ran: window.__docRan, targetIsDoc: window.__docTargetIsDoc, returned};
  `);
  assert(docDispatch.ran === true, `document listener runs: ${JSON.stringify(docDispatch)}`);
  assert(
    docDispatch.targetIsDoc === true,
    `event target is the document: ${JSON.stringify(docDispatch)}`,
  );
  assert(docDispatch.returned === true, `document dispatchEvent returns true: ${JSON.stringify(docDispatch)}`);

  ws.close();
  console.log(
    JSON.stringify({
      ok: true,
      order: order.order,
      returned: order.returned,
      cancelled,
      docDispatch,
    }),
  );
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
