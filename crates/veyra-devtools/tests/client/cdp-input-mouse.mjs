// Gate 2 (M37): raw-WebSocket CDP smoke for
// `Input.dispatchMouseEvent`. Spawns `veyra devtools
// --port 0`, navigates the blank tab to a local fixture
// (`#btn` 200x100 at (0,0)), then proves over raw CDP:
//   1. move -> press -> release dispatches `mousemove` +
//      `click` on the hit target, with the point, the left
//      button and `detail` 1.
//   2. `clickCount: 2` on the release adds `dblclick` after
//      `click`.
//   3. A point with no hit target dispatches nothing and
//      still succeeds.
//   4. `mouseWheel` (M88) is real: it succeeds even when
//      nothing scrolls (this fixture has no scrollable
//      container and a short document), and the document
//      does not move. The actual wheel scroll is proven by
//      Gate 1 `cdp-scroll.mjs` group 6.
//   5. An unknown `type` errors with "unknown mouse event
//      type".
//   6. `DOM.scrollIntoViewIfNeeded` on a laid-out node
//      succeeds (the M27 method, proven — not rebuilt).
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-input-mouse.mjs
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
  '<!doctype html><title>Veyra Input Fixture</title>' +
  '<body style="margin:0">' +
  '<button id="btn" style="display:block;width:200px;height:100px">Click me</button>' +
  '<script>' +
  'window.__clicks = 0; window.__dbl = 0; window.__moves = 0; window.__last = null;' +
  "const btn = document.getElementById('btn');" +
  "btn.addEventListener('click', (e) => { window.__clicks += 1; window.__last = { x: e.clientX, y: e.clientY, button: e.button, detail: e.detail }; });" +
  "btn.addEventListener('dblclick', () => { window.__dbl += 1; });" +
  "btn.addEventListener('mousemove', () => { window.__moves += 1; });" +
  '</script>' +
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
  const evalValue = async (expression, extra = {}) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, ...extra });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      fail(`evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result?.result?.value;
  };
  const dispatchMouse = async (params) => send('Input.dispatchMouseEvent', params);

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 1. move -> press -> release at the centre of #btn (100, 50).
  const moved = await dispatchMouse({ type: 'mouseMoved', x: 100, y: 50 });
  assert(moved.result !== undefined, `mouseMoved succeeds: ${JSON.stringify(moved)}`);
  const pressed = await dispatchMouse({ type: 'mousePressed', x: 100, y: 50, button: 'left', buttons: 1, clickCount: 1 });
  assert(pressed.result !== undefined, `mousePressed succeeds: ${JSON.stringify(pressed)}`);
  const released = await dispatchMouse({ type: 'mouseReleased', x: 100, y: 50, button: 'left', buttons: 0, clickCount: 1 });
  assert(released.result !== undefined, `mouseReleased succeeds: ${JSON.stringify(released)}`);
  assert((await evalValue('window.__moves')) === 1, `one mousemove, got ${await evalValue('window.__moves')}`);
  assert((await evalValue('window.__clicks')) === 1, `one click, got ${await evalValue('window.__clicks')}`);
  const last = await evalValue('window.__last');
  assert(
    last && last.x === 100 && last.y === 50 && last.button === 0 && last.detail === 1,
    `the listener saw the point, the left button and detail 1, got ${JSON.stringify(last)}`,
  );

  // 2. clickCount 2: click + dblclick.
  await dispatchMouse({ type: 'mousePressed', x: 100, y: 50, button: 'left', buttons: 1, clickCount: 2 });
  await dispatchMouse({ type: 'mouseReleased', x: 100, y: 50, button: 'left', buttons: 0, clickCount: 2 });
  assert((await evalValue('window.__clicks')) === 2, `two clicks after the second release, got ${await evalValue('window.__clicks')}`);
  assert((await evalValue('window.__dbl')) === 1, `one dblclick, got ${await evalValue('window.__dbl')}`);

  // 3. A point with no hit target (outside the viewport)
  // dispatches nothing and still succeeds.
  const empty = await dispatchMouse({ type: 'mouseReleased', x: 900, y: 50, button: 'left', buttons: 0, clickCount: 1 });
  assert(empty.result !== undefined, `empty point succeeds: ${JSON.stringify(empty)}`);
  assert((await evalValue('window.__clicks')) === 2, `still two clicks, got ${await evalValue('window.__clicks')}`);

  // 4. mouseWheel (M88) is real: it succeeds, and on this
  // short page with no scrollable container nothing moves.
  const wheel = await dispatchMouse({ type: 'mouseWheel', x: 100, y: 50, deltaY: 120 });
  assert(wheel.result !== undefined, `mouseWheel succeeds: ${JSON.stringify(wheel)}`);
  assert((await evalValue('window.scrollY')) === 0, `nothing scrolls on a short page, got ${await evalValue('window.scrollY')}`);

  // 5. An unknown type is an honest error.
  const unknown = await dispatchMouse({ type: 'mouseTeleport', x: 100, y: 50 });
  assert(
    unknown.error && unknown.error.message.startsWith('unknown mouse event type'),
    `unknown type errors, got ${JSON.stringify(unknown)}`,
  );

  // 6. DOM.scrollIntoViewIfNeeded on the laid-out #btn succeeds.
  // The nodeId comes from DOM.getDocument (the M27 path the
  // integration tests use) — NOT from DOM.resolveNode with an
  // objectId: that call is broken in Veyra (the server arm
  // discards the objectId, server.rs resolveNode arm), a
  // pre-existing M27 bug found by this gate and recorded in
  // CLICK_EVALUATION.md §6, out of M37 scope.
  const doc = await send('DOM.getDocument', { depth: -1 });
  const findBtn = (node) => {
    if (node.nodeName === 'BUTTON' && Array.isArray(node.attributes)) {
      for (let i = 0; i + 1 < node.attributes.length; i += 2) {
        if (node.attributes[i] === 'id' && node.attributes[i + 1] === 'btn') return node;
      }
    }
    for (const child of node.children ?? []) {
      const found = findBtn(child);
      if (found) return found;
    }
    return null;
  };
  const btnNode = findBtn(doc.result?.root);
  assert(btnNode && btnNode.backendNodeId !== undefined, `getDocument finds #btn: ${JSON.stringify(doc).slice(0, 400)}`);
  const scrolled = await send('DOM.scrollIntoViewIfNeeded', { backendNodeId: btnNode.backendNodeId });
  assert(scrolled.result !== undefined, `scrollIntoViewIfNeeded succeeds: ${JSON.stringify(scrolled)}`);

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
