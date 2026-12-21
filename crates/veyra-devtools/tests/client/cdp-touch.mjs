// Gate 2 (M40): raw-WebSocket CDP smoke for
// `Input.dispatchTouchEvent` /
// `Emulation.setTouchEmulationEnabled`. Spawns `veyra
// devtools --port 0`, navigates the blank tab to a local
// fixture, then proves over raw CDP:
//   1. `Emulation.setTouchEmulationEnabled { enabled: true }`
//      succeeds (before M40 it errored) and
//      `navigator.maxTouchPoints` reads 1.
//   2. `touchStart` with touchPoints of ONLY `{x, y}` +
//      `touchEnd` with an EMPTY `touchPoints` (the exact
//      shape the driver sends) fire `touchstart` / `touchend`
//      with the right coords and id, then one compatibility
//      `click`.
//   3. `touchMove` on an active touch updates the point
//      (`changedTouches[0]` carries the new coords).
//   4. An unknown touch event `type` errors with "unknown
//      touch event type".
//   5. A `touchstart` preventDefault suppresses the
//      compatibility click.
//   6. `touchCancel` fires `touchcancel` and never triggers
//      a click.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-touch.mjs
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
  '<!doctype html><title>Veyra Touch Fixture</title>' +
  '<body style="margin:0">' +
  '<button id="btn" style="display:block;width:200px;height:100px">Tap me</button>' +
  '<script>' +
  'window.__ts = 0; window.__tm = 0; window.__te = 0; window.__tc = 0; window.__clicks = 0;' +
  'window.__last = null; window.__cancelStart = false;' +
  "const btn = document.getElementById('btn');" +
  "btn.addEventListener('touchstart', (e) => { window.__ts += 1; window.__last = { x: e.touches[0].clientX, y: e.touches[0].clientY, id: e.touches[0].identifier }; if (window.__cancelStart) e.preventDefault(); });" +
  "btn.addEventListener('touchmove', (e) => { window.__tm += 1; window.__last = { x: e.changedTouches[0].clientX, y: e.changedTouches[0].clientY, id: e.changedTouches[0].identifier }; });" +
  "btn.addEventListener('touchend', () => { window.__te += 1; });" +
  "btn.addEventListener('touchcancel', () => { window.__tc += 1; });" +
  "btn.addEventListener('click', () => { window.__clicks += 1; });" +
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

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 1. Touch emulation on: succeeds and maxTouchPoints reads 1.
  const emu = await send('Emulation.setTouchEmulationEnabled', { enabled: true });
  assert(emu.result !== undefined, `setTouchEmulationEnabled(true) succeeds: ${JSON.stringify(emu)}`);
  assert(
    (await evalValue('navigator.maxTouchPoints')) === 1,
    `maxTouchPoints is 1 after enable, got ${await evalValue('navigator.maxTouchPoints')}`,
  );

  // 2. The driver shape: touchStart {x,y} only, then touchEnd
  // with an empty touchPoints — fires touchstart + touchend +
  // one compatibility click, with the right coords and id 0.
  const start = await send('Input.dispatchTouchEvent', {
    type: 'touchStart', touchPoints: [{ x: 100, y: 50 }],
  });
  assert(start.result !== undefined, `touchStart succeeds: ${JSON.stringify(start)}`);
  const end = await send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  assert(end.result !== undefined, `touchEnd succeeds: ${JSON.stringify(end)}`);
  assert((await evalValue('window.__ts')) === 1, `one touchstart, got ${await evalValue('window.__ts')}`);
  assert((await evalValue('window.__te')) === 1, `one touchend, got ${await evalValue('window.__te')}`);
  assert((await evalValue('window.__clicks')) === 1, `one compatibility click, got ${await evalValue('window.__clicks')}`);
  const last = await evalValue('window.__last');
  assert(
    last && last.x === 100 && last.y === 50 && last.id === 0,
    `touches[0] is (100,50)#0, got ${JSON.stringify(last)}`,
  );

  // 3. touchMove updates the active point.
  await evalValue('window.__ts = 0; window.__tm = 0; window.__te = 0; window.__clicks = 0;');
  await send('Input.dispatchTouchEvent', {
    type: 'touchStart', touchPoints: [{ x: 100, y: 50 }],
  });
  const move = await send('Input.dispatchTouchEvent', {
    type: 'touchMove', touchPoints: [{ x: 110, y: 60 }],
  });
  assert(move.result !== undefined, `touchMove succeeds: ${JSON.stringify(move)}`);
  assert((await evalValue('window.__tm')) === 1, `one touchmove, got ${await evalValue('window.__tm')}`);
  const moved = await evalValue('window.__last');
  assert(
    moved && moved.x === 110 && moved.y === 60,
    `changedTouches[0] is the moved point (110,60), got ${JSON.stringify(moved)}`,
  );
  await send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  assert((await evalValue('window.__te')) === 1, `one touchend after move, got ${await evalValue('window.__te')}`);
  assert((await evalValue('window.__clicks')) === 1, `one click after move+end, got ${await evalValue('window.__clicks')}`);

  // 4. An unknown touch event type is an honest error.
  const unknown = await send('Input.dispatchTouchEvent', {
    type: 'touchHover', touchPoints: [{ x: 100, y: 50 }],
  });
  assert(
    unknown.error && unknown.error.message.startsWith('unknown touch event type'),
    `unknown type errors, got ${JSON.stringify(unknown)}`,
  );

  // 5. A cancelled touchstart suppresses the compatibility click.
  await evalValue('window.__ts = 0; window.__te = 0; window.__clicks = 0; window.__cancelStart = true;');
  await send('Input.dispatchTouchEvent', {
    type: 'touchStart', touchPoints: [{ x: 100, y: 50 }],
  });
  await send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  assert((await evalValue('window.__ts')) === 1, `touchstart still fires when cancelled, got ${await evalValue('window.__ts')}`);
  assert((await evalValue('window.__te')) === 1, `touchend still fires when cancelled, got ${await evalValue('window.__te')}`);
  assert((await evalValue('window.__clicks')) === 0, `no click when touchstart is cancelled, got ${await evalValue('window.__clicks')}`);
  await evalValue('window.__cancelStart = false;');

  // 6. touchCancel fires touchcancel and never triggers a click.
  await evalValue('window.__tc = 0; window.__clicks = 0;');
  await send('Input.dispatchTouchEvent', {
    type: 'touchStart', touchPoints: [{ x: 100, y: 50 }],
  });
  const cancel = await send('Input.dispatchTouchEvent', { type: 'touchCancel', touchPoints: [] });
  assert(cancel.result !== undefined, `touchCancel succeeds: ${JSON.stringify(cancel)}`);
  assert((await evalValue('window.__tc')) === 1, `one touchcancel, got ${await evalValue('window.__tc')}`);
  assert((await evalValue('window.__clicks')) === 0, `no click after touchCancel, got ${await evalValue('window.__clicks')}`);

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
