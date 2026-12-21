// Gate 2 (M41): raw-WebSocket CDP smoke for runtime JS per
// tab. Spawns `veyra devtools --port 0`, opens two page
// targets over raw CDP, and proves:
//   1. `Runtime.evaluate` reads each target's own globals
//      (`window.__marker` 'tab-A' vs 'tab-B') — and A still
//      reads 'tab-A' after B navigates elsewhere.
//   2. `Input.dispatchTouchEvent` sent to target 1 AFTER
//      target 2 navigated fires target 1's touchstart +
//      touchend + compatibility click (the exact M40 probe
//      that silently no-op'd: the dispatch hit-tested the
//      default tab's DOM but ran in the hasTouch tab's
//      runtime, where the default button's listeners do not
//      exist) — and target 2's counters stay at 0.
//   3. A background tab's `setTimeout` fires while the other
//      tab is active (the actor tick ticks every runtime).
//   4. `Network.getResponseBody` is per target: each session
//      returns its own document body, and a cross-target
//      requestId errors honestly.
//   5. `Target.closeTarget` drops the tab: it leaves
//      `/json/list`, and a fresh target created afterwards
//      sees none of the closed tab's globals.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-multitab.mjs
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

// #btn is the first child of body (margin:0), 200x100.
// `display:block` is explicit (the M37 UA-sheet note).
// The setTimeout + setInterval prove the actor ticks
// background runtimes; the touch listeners prove a dispatch
// lands in the target's own runtime.
const markerPage = (marker) =>
  '<!doctype html><title>Marker ' + marker + '</title>' +
  '<body style="margin:0">' +
  `<button id="btn" style="display:block;width:200px;height:100px">${marker}</button>` +
  '<script>' +
  `window.__marker = '${marker}'; window.__clicks = 0; window.__ts = 0; window.__te = 0; window.__fired = false; window.__n = 0;` +
  'setTimeout(() => { window.__fired = true; }, 100);' +
  'setInterval(() => { window.__n += 1; }, 50);' +
  "const btn = document.getElementById('btn');" +
  "btn.addEventListener('touchstart', () => { window.__ts += 1; });" +
  "btn.addEventListener('touchend', () => { window.__te += 1; });" +
  "btn.addEventListener('click', () => { window.__clicks += 1; });" +
  '</script>' +
  '</body>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/doc-a') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><title>Doc A</title><body>BODY-A-MARKER</body>');
  } else if (req.url === '/doc-b') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><title>Doc B</title><body>BODY-B-MARKER</body>');
  } else if (req.url === '/b') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(markerPage('tab-B'));
  } else if (req.url === '/c') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(markerPage('tab-C'));
  } else {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(markerPage('tab-A'));
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}`;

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

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function connect(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    ws.on('open', () => resolve(ws));
    ws.on('error', reject);
  });
}

// One CDP session: `send` resolves with the reply, events
// are collected (and ignored) in `events`.
function session(ws) {
  let id = 0;
  const pending = new Map();
  const events = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
    } else if (value.id === undefined) {
      events.push(value);
    }
  });
  const send = (method, params) =>
    new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      const msg = { id: mid, method };
      if (params !== undefined) msg.params = params;
      ws.send(JSON.stringify(msg));
    });
  return { send, events };
}

async function evalValue(s, expr) {
  const r = await s.send('Runtime.evaluate', { expression: expr, returnByValue: true });
  assert(r.result !== undefined, `Runtime.evaluate(${expr}) succeeds: ${JSON.stringify(r)}`);
  return r.result.result.value;
}

try {
  const list0 = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page1 = list0.find((e) => e.type === 'page');
  assert(page1, 'a page target exists in /json/list');
  const browserEntry = list0.find((e) => e.type === 'browser');
  assert(browserEntry, 'a browser entry exists in /json/list');
  const ws1 = await connect(page1.webSocketDebuggerUrl);
  const s1 = session(ws1);
  const wsBrowser = await connect(browserEntry.webSocketDebuggerUrl);
  const sBrowser = session(wsBrowser);

  // Second target via Target.createTarget.
  const created = await sBrowser.send('Target.createTarget', { url: 'about:blank' });
  assert(created.result !== undefined, `Target.createTarget succeeds: ${JSON.stringify(created)}`);
  const target2 = created.result.targetId;
  const list1 = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page2 = list1.find((e) => e.id === target2);
  assert(page2, `the created target ${target2} lists in /json/list`);
  const ws2 = await connect(page2.webSocketDebuggerUrl);
  const s2 = session(ws2);

  // Navigate each target to its own marker page.
  const nav1 = await s1.send('Page.navigate', { url: `${fixtureUrl}/a` });
  assert(nav1.result !== undefined, `Page.navigate target 1 succeeds: ${JSON.stringify(nav1)}`);
  const nav2 = await s2.send('Page.navigate', { url: `${fixtureUrl}/b` });
  assert(nav2.result !== undefined, `Page.navigate target 2 succeeds: ${JSON.stringify(nav2)}`);

  // 1. Evaluate isolation.
  assert((await evalValue(s1, 'window.__marker')) === 'tab-A', 'target 1 reads tab-A');
  assert((await evalValue(s2, 'window.__marker')) === 'tab-B', 'target 2 reads tab-B');
  console.error('[cdp-multitab] evaluate isolation OK: 1=tab-A 2=tab-B');

  // Navigate target 2 elsewhere; target 1 must be untouched.
  const nav2c = await s2.send('Page.navigate', { url: `${fixtureUrl}/c` });
  assert(nav2c.result !== undefined, `Page.navigate target 2 to /c succeeds: ${JSON.stringify(nav2c)}`);
  assert((await evalValue(s1, 'window.__marker')) === 'tab-A', 'target 1 still tab-A after target 2 navigated');
  assert((await evalValue(s2, 'window.__marker')) === 'tab-C', 'target 2 now reads tab-C');
  console.error('[cdp-multitab] evaluate isolation after re-navigate OK');

  // 2. dispatchTouchEvent to target 1 AFTER target 2
  // navigated — the exact M40 probe that silently no-op'd.
  const ts1 = await s1.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: 100, y: 50 }] });
  assert(ts1.result !== undefined, `dispatchTouchEvent touchStart succeeds: ${JSON.stringify(ts1)}`);
  const te1 = await s1.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  assert(te1.result !== undefined, `dispatchTouchEvent touchEnd succeeds: ${JSON.stringify(te1)}`);
  assert((await evalValue(s1, 'window.__ts')) === 1, 'target 1 saw one touchstart');
  assert((await evalValue(s1, 'window.__te')) === 1, 'target 1 saw one touchend');
  assert((await evalValue(s1, 'window.__clicks')) === 1, 'target 1 saw one compatibility click');
  assert((await evalValue(s2, 'window.__ts')) === 0, 'target 2 saw no touchstart');
  assert((await evalValue(s2, 'window.__clicks')) === 0, 'target 2 saw no click');
  console.error('[cdp-multitab] dispatchTouchEvent isolation OK: 1=(1,1,1) 2=(0,0,0)');

  // 3. Background-tab timer: target 1's setTimeout(100ms)
  // fires while target 2 is the last-navigated tab.
  await sleep(400);
  assert((await evalValue(s1, 'window.__fired')) === true, 'target 1 setTimeout fired in the background');
  const n1 = await evalValue(s1, 'window.__n');
  assert(n1 > 0, `target 1 interval fired in the background: __n=${n1}`);
  console.error(`[cdp-multitab] background timer OK: target 1 __fired=true __n=${n1}`);

  // 4. getResponseBody per target.
  const net1 = await s1.send('Network.enable', {});
  assert(net1.result !== undefined, `Network.enable target 1 replies {{}}: ${JSON.stringify(net1)}`);
  const net2 = await s2.send('Network.enable', {});
  assert(net2.result !== undefined, `Network.enable target 2 replies {{}}: ${JSON.stringify(net2)}`);
  const navA = await s1.send('Page.navigate', { url: `${fixtureUrl}/doc-a` });
  assert(navA.result !== undefined, `Page.navigate target 1 to /doc-a succeeds: ${JSON.stringify(navA)}`);
  const navB = await s2.send('Page.navigate', { url: `${fixtureUrl}/doc-b` });
  assert(navB.result !== undefined, `Page.navigate target 2 to /doc-b succeeds: ${JSON.stringify(navB)}`);
  const bodyA = await s1.send('Network.getResponseBody', { requestId: navA.result.loaderId });
  assert(bodyA.result !== undefined, `getResponseBody target 1 succeeds: ${JSON.stringify(bodyA)}`);
  assert(bodyA.result.body.includes('BODY-A-MARKER'), `target 1 body is doc A: ${bodyA.result.body}`);
  const bodyB = await s2.send('Network.getResponseBody', { requestId: navB.result.loaderId });
  assert(bodyB.result !== undefined, `getResponseBody target 2 succeeds: ${JSON.stringify(bodyB)}`);
  assert(bodyB.result.body.includes('BODY-B-MARKER'), `target 2 body is doc B: ${bodyB.result.body}`);
  const cross = await s1.send('Network.getResponseBody', { requestId: navB.result.loaderId });
  assert(cross.error !== undefined, `cross-target requestId errors: ${JSON.stringify(cross)}`);
  console.error('[cdp-multitab] getResponseBody per-target OK');

  // 5. closeTarget drops the tab: it leaves /json/list,
  // and a fresh target sees none of its globals.
  const closed = await sBrowser.send('Target.closeTarget', { targetId: target2 });
  assert(
    closed.result !== undefined && closed.result.success === true,
    `Target.closeTarget succeeds: ${JSON.stringify(closed)}`,
  );
  const list2 = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  assert(!list2.some((e) => e.id === target2), `closed target ${target2} leaves /json/list`);
  const created3 = await sBrowser.send('Target.createTarget', { url: 'about:blank' });
  assert(created3.result !== undefined, `Target.createTarget (fresh) succeeds: ${JSON.stringify(created3)}`);
  const target3 = created3.result.targetId;
  const list3 = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page3 = list3.find((e) => e.id === target3);
  assert(page3, `the fresh target ${target3} lists in /json/list`);
  const ws3 = await connect(page3.webSocketDebuggerUrl);
  const s3 = session(ws3);
  assert((await evalValue(s3, 'typeof window.__marker')) === 'undefined', 'fresh target sees no leaked marker');
  assert((await evalValue(s3, 'typeof window.__fired')) === 'undefined', 'fresh target sees no leaked timer flag');
  console.error('[cdp-multitab] closeTarget drops the tab OK');

  console.log(JSON.stringify({ ok: true }));
  ws1.close();
  ws2.close();
  ws3.close();
  wsBrowser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
