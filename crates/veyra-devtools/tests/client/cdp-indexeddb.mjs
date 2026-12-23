// Gate 2 (M51): raw-WebSocket CDP smoke for `indexedDB`.
// Spawns `veyra devtools --port 0`, checks the opaque-origin
// throw on the blank tab first, then navigates to a local
// fixture and checks, via `Runtime.evaluate` (returnByValue):
// `databases()` shape, open + upgradeneeded + success event
// ordering (the request's `readyState` is "pending"
// synchronously after `open()` returns), `deleteDatabase`,
// and open with a LOWER version -> error event.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-indexeddb.mjs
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
  '../../../../target/release/veyra',
  import.meta.url,
).pathname;

const fixtureHtml = '<html><body>indexeddb fixture</body></html>';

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

  const evalValue = async (expression) => {
    const reply = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
    });
    assert(
      reply.result !== undefined && reply.result.exceptionDetails === undefined,
      `evaluate ${JSON.stringify(expression)} succeeds: ${JSON.stringify(reply)}`,
    );
    return reply.result.result.value;
  };

  const evalAsync = async (expression) => {
    const reply = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    assert(
      reply.result !== undefined && reply.result.exceptionDetails === undefined,
      `evaluate (async) ${JSON.stringify(expression)} succeeds: ${JSON.stringify(reply)}`,
    );
    return reply.result.result.value;
  };

  // 1. Opaque origin on the blank tab: access throws SecurityError.
  assert(
    (await evalValue(
      "(() => { try { void window.indexedDB; return 'no-throw'; } catch (e) { return e.name + ': ' + e.message; } })()",
    )) === 'SecurityError: indexedDB is not available for opaque origins',
    'opaque indexedDB throws SecurityError',
  );

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 2. databases() shape: a real Promise resolving to [].
  assert(
    (await evalAsync("indexedDB.databases().then((l) => JSON.stringify(l))")) === '[]',
    'databases() starts empty',
  );

  // 3. open + upgradeneeded + success ordering: the request is
  // "pending" synchronously after open() returns, `result` is
  // undefined until success, and `upgradeneeded` runs before
  // `success` (the driver attaches listeners after open()
  // returns, so a synchronously resolved request would break it).
  assert(
    (await evalAsync(
      `(async () => {
        function req(r){return new Promise((res,rej)=>{r.onsuccess=()=>res(r.result);r.onerror=()=>rej(new Error(String(r.error)));});}
        const order = [];
        const r = indexedDB.open('cdp1', 1);
        order.push('sync:' + r.readyState + ':' + (r.result === undefined));
        r.onupgradeneeded = () => { order.push('upgradeneeded'); r.result.createObjectStore('s1'); };
        // addEventListener, not the onsuccess property: the req()
        // helper below overwrites r.onsuccess with its resolver.
        r.addEventListener('success', () => { order.push('success:' + r.readyState); });
        const db = await req(r);
        window.__cdp1db = db;
        order.push('awaited:' + db.name + ':' + db.version);
        return order.join(',');
      })()`,
    )) === 'sync:pending:true,upgradeneeded,success:done,awaited:cdp1:1',
    'open event ordering',
  );

  // 4. databases() now lists the db with its version.
  assert(
    (await evalAsync("indexedDB.databases().then((l) => JSON.stringify(l))")) ===
      '[{"name":"cdp1","version":1}]',
    'databases() lists cdp1 v1',
  );

  // 5. deleteDatabase removes it (awaited here; the driver
  // fires it un-awaited, which the sync-mutation design also covers).
  // M231: close the check-3 connection first — a delete now
  // correctly blocks while it stays open.
  assert(
    (await evalAsync(
      `(async () => {
        function req(r){return new Promise((res,rej)=>{r.onsuccess=()=>res(r.result);r.onerror=()=>rej(new Error(String(r.error)));});}
        window.__cdp1db.close();
        await req(indexedDB.deleteDatabase('cdp1'));
        return JSON.stringify(await indexedDB.databases());
      })()`,
    )) === '[]',
    'deleteDatabase removes cdp1',
  );

  // 6. Open with a LOWER version -> error event (VersionError),
  // after first opening at v3.
  assert(
    (await evalAsync(
      `(async () => {
        function req(r){return new Promise((res,rej)=>{r.onsuccess=()=>res(r.result);r.onerror=()=>rej(new Error(String(r.error)));});}
        const o1 = indexedDB.open('cdp2', 3);
        o1.onupgradeneeded = () => { o1.result.createObjectStore('s1'); };
        (await req(o1)).close();
        const r = indexedDB.open('cdp2', 2);
        const outcome = await new Promise((res) => {
          r.onsuccess = () => res('success');
          r.onerror = () => res('error:' + r.error.name + ': ' + r.error.message);
        });
        return outcome;
      })()`,
    )).startsWith('error:VersionError:'),
    'lower version errors',
  );

  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  console.log(JSON.stringify({ ok: true, steps: 6 }));
} catch (e) {
  fail(`unexpected error: ${e && e.stack ? e.stack : e}`);
}
