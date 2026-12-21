// Gate 2 (M35): raw-WebSocket CDP smoke for `requestAnimationFrame`,
// `performance.now()` / `timeOrigin` and `Element.getBoundingClientRect()`.
// Spawns `veyra devtools --port 0`, navigates the blank tab to a local
// fixture (`#target` 200x100 with NO padding/border/margin, `#hidden`
// display:none), then proves over raw CDP:
//   1. `getBoundingClientRect()` returns the border box
//      {x:0,y:0,width:200,height:100} (+ top/left/right/bottom).
//   2. `#hidden` (display:none) returns all zeros.
//   3. `performance.now()` is a number and increases across reads.
//   4. `performance.timeOrigin` is a number.
//   5. A promise awaiting one `requestAnimationFrame` settles INSIDE a
//      single `Runtime.evaluate` with `awaitPromise: true` (the M35
//      tick-pump in `await_promise_value`) and resolves with a numeric
//      timestamp.
//   6. `cancelAnimationFrame` before the tick: the callback never runs.
//
// `ws` is NOT in this directory's node_modules (only playwright-core is)
// — it lives in the bidi client's node_modules, so it is loaded via
// createRequire with a path relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-raf-rect.mjs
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
  '<!doctype html><title>Veyra rAF/Rect Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="target" style="width:200px;height:100px">Target</div>' +
  '<div id="hidden" style="display:none">Hidden</div>' +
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

  // 1. #target border box: no padding/border/margin, so exactly
  // (0, 0, 200, 100).
  const rect = await evalValue("document.getElementById('target').getBoundingClientRect()");
  assert(
    rect &&
      rect.x === 0 &&
      rect.y === 0 &&
      rect.width === 200 &&
      rect.height === 100 &&
      rect.top === 0 &&
      rect.left === 0 &&
      rect.right === 200 &&
      rect.bottom === 100,
    `#target rect is (0,0,200,100), got ${JSON.stringify(rect)}`,
  );

  // 2. #hidden (display:none) is all zeros.
  const hidden = await evalValue("document.getElementById('hidden').getBoundingClientRect()");
  assert(
    hidden &&
      hidden.x === 0 &&
      hidden.y === 0 &&
      hidden.width === 0 &&
      hidden.height === 0 &&
      hidden.top === 0 &&
      hidden.left === 0 &&
      hidden.right === 0 &&
      hidden.bottom === 0,
    `#hidden rect is all zeros, got ${JSON.stringify(hidden)}`,
  );

  // 3. performance.now() is a number and increases.
  const now1 = await evalValue('performance.now()');
  assert(typeof now1 === 'number', `performance.now() is a number, got ${now1}`);
  await new Promise((r) => setTimeout(r, 100));
  const now2 = await evalValue('performance.now()');
  assert(
    typeof now2 === 'number' && now2 > now1,
    `performance.now() increases (now1=${now1}, now2=${now2})`,
  );

  // 4. timeOrigin is a number.
  const origin = await evalValue('performance.timeOrigin');
  assert(typeof origin === 'number', `performance.timeOrigin is a number, got ${origin}`);

  // 5. A promise awaiting one rAF settles INSIDE a single
  // evaluate with awaitPromise (M35 tick-pump) and resolves
  // with a numeric timestamp.
  const ts = await evalValue(
    'new Promise((res) => requestAnimationFrame(res))',
    { awaitPromise: true },
  );
  assert(typeof ts === 'number', `rAF promise resolves with a numeric timestamp, got ${ts}`);

  // 6. cancelAnimationFrame before the tick: the callback never
  // runs (poll-style: register, wait 100 ms, read the flag).
  await evalValue(
    "window.__rafRan = false; var __id = requestAnimationFrame(function(){ window.__rafRan = true; }); cancelAnimationFrame(__id);",
  );
  await new Promise((r) => setTimeout(r, 100));
  const ran = await evalValue('window.__rafRan');
  assert(ran === false, `cancelled rAF never runs (ran=${ran})`);

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
