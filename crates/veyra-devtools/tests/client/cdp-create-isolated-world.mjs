// Gate (testgaps T-14, CDP-only): `Page.createIsolatedWorld`.
// CDP-only: the check drives the CDP method directly and listens
// for `Runtime.executionContextCreated` events.
//
// M204 H13: isolation is REAL now (sandbox realm over the
// same document). This gate pins:
//   - the call succeeds and returns an `executionContextId`
//     (a number);
//   - `Runtime.executionContextCreated` fires with
//     `context.name === worldName` and
//     `auxData {isDefault: false, type: "isolated"}`;
//   - two differently-named worlds return DIFFERENT
//     `executionContextId`s;
//   - `Runtime.evaluate` with a world's contextId runs in
//     THAT realm: a variable set there is NOT visible from a
//     plain (main-world) evaluate, and the DOM is shared.
//
// `ws` lives in the bidi client's node_modules, loaded via
// createRequire. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-create-isolated-world.mjs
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
  '<!doctype html><html><head><title>Veyra Isolated World Fixture</title></head>' +
  '<body style="margin:0">iso fixture</body></html>';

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

let passed = 0;
const pass = (step) => {
  passed += 1;
  console.error(`[cdp-create-isolated-world] ${step} OK`);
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
  const events = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
    } else if (value.method) {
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

  const evalValue = async (expression, contextId) => {
    const params = { expression, returnByValue: true };
    if (contextId !== undefined) params.contextId = contextId;
    const r = await send('Runtime.evaluate', params);
    assert(r.result !== undefined, `Runtime.evaluate succeeds: ${JSON.stringify(r)}`);
    if (r.result.exceptionDetails) {
      fail(`evaluate threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result.result.value;
  };
  const waitEvent = async (predicate, label) => {
    const deadline = Date.now() + 5000;
    do {
      const hit = events.find(predicate);
      if (hit) return hit;
      await new Promise((r) => setTimeout(r, 50));
    } while (Date.now() < deadline);
    fail(`${label}: event never arrived; events seen: ${JSON.stringify(events)}`);
    return undefined;
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const rtEnable = await send('Runtime.enable', {});
  assert(rtEnable.result !== undefined, `Runtime.enable succeeds: ${JSON.stringify(rtEnable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);
  const loaded = await new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), 5000);
    const iv = setInterval(() => {
      if (events.some((e) => e.method === 'Page.loadEventFired')) {
        clearTimeout(timer);
        clearInterval(iv);
        resolve(true);
      }
    }, 50);
  });
  assert(loaded, 'Page.loadEventFired arrived');

  const tree = await send('Page.getFrameTree', {});
  assert(tree.result !== undefined, `Page.getFrameTree succeeds: ${JSON.stringify(tree)}`);
  const frameId = tree.result.frameTree.frame.id;
  assert(typeof frameId === 'string' && frameId.length > 0, `frameId present: ${frameId}`);

  // 1. createIsolatedWorld succeeds and returns a numeric id.
  const w1 = await send('Page.createIsolatedWorld', { frameId, worldName: 'iso1' });
  assert(w1.result !== undefined, `createIsolatedWorld iso1 succeeds: ${JSON.stringify(w1)}`);
  const id1 = w1.result.executionContextId;
  assert(typeof id1 === 'number', `executionContextId is a number: ${JSON.stringify(w1.result)}`);
  pass('1 createIsolatedWorld returns a numeric executionContextId');

  // 2. The creation event fires with the world name + auxData.
  const ev1 = await waitEvent(
    (e) =>
      e.method === 'Runtime.executionContextCreated' &&
      e.params?.context?.name === 'iso1',
    '2 executionContextCreated for iso1',
  );
  assert(
    ev1.params.context.auxData?.isDefault === false &&
      ev1.params.context.auxData?.type === 'isolated',
    `iso1 auxData is {isDefault:false, type:"isolated"}: ${JSON.stringify(ev1.params.context)}`,
  );
  pass('2 executionContextCreated fires with name iso1 + isolated auxData');

  // 3. A second, differently-named world returns a DIFFERENT
  // executionContextId (M204 H13: real isolation).
  const w2 = await send('Page.createIsolatedWorld', { frameId, worldName: 'iso2' });
  assert(w2.result !== undefined, `createIsolatedWorld iso2 succeeds: ${JSON.stringify(w2)}`);
  assert(
    w2.result.executionContextId !== id1,
    `iso2 id (${w2.result.executionContextId}) !== iso1 id (${id1}): distinct worlds`,
  );
  const ev2 = await waitEvent(
    (e) =>
      e.method === 'Runtime.executionContextCreated' &&
      e.params?.context?.name === 'iso2',
    '3 executionContextCreated for iso2',
  );
  assert(
    ev2.params.context.auxData?.isDefault === false &&
      ev2.params.context.auxData?.type === 'isolated',
    `iso2 auxData is {isDefault:false, type:"isolated"}: ${JSON.stringify(ev2.params.context)}`,
  );
  pass('3 second world returns a DIFFERENT executionContextId');

  // 4. Evaluate with the isolated world's contextId runs in
  // THAT realm: a variable set there is invisible from the
  // main world, while the DOM is shared.
  const set = await evalValue('window.__isoTest = 123', id1);
  assert(set === 123, `evaluate with contextId sets the var: got ${set}`);
  const read = await evalValue('typeof window.__isoTest');
  assert(read === 'undefined', `main world cannot see the utility global: got ${read}`);
  const dom = await evalValue(
    "document.body.textContent = 'from-iso'; document.body.textContent",
    id1,
  );
  assert(dom === 'from-iso', `utility world writes the shared DOM: got ${dom}`);
  const domMain = await evalValue('document.body.textContent');
  assert(domMain === 'from-iso', `main world sees the DOM write: got ${domMain}`);
  pass('4 utility global isolated, DOM shared');

  ws.close();
  console.log(JSON.stringify({ ok: true, passed }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
