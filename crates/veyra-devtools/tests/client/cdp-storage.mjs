// Gate 2 (M49): raw-WebSocket CDP smoke for `localStorage` +
// `sessionStorage`. Spawns `veyra devtools --port 0`, checks the
// opaque-origin throw on the blank tab first, then navigates to a
// local fixture and reads the same exact strings as Gate 1 via
// `Runtime.evaluate` (returnByValue) — the same calls a real
// automation client makes. It also empirically pins the second
// blocker on Playwright's restore path: the StorageScript.restore
// IndexedDB prologue throws because Veyra has no `indexedDB`
// global (a separate missing API, not storage).
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-storage.mjs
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

const fixtureHtml = '<html><body>storage fixture</body></html>';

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
      "(() => { try { void window.localStorage; return 'no-throw'; } catch (e) { return e.name + ': ' + e.message; } })()",
    )) === 'SecurityError: localStorage is not available for opaque origins',
    'opaque localStorage throws SecurityError',
  );
  assert(
    (await evalValue(
      "(() => { try { void window.sessionStorage; return 'no-throw'; } catch (e) { return e.name + ': ' + e.message; } })()",
    )) === 'SecurityError: sessionStorage is not available for opaque origins',
    'opaque sessionStorage throws SecurityError',
  );

  // 2. The StorageScript.restore IndexedDB prologue, verbatim from
  // playwright-core 1.65.0 (only `this._global` -> `globalThis`):
  // it throws because Veyra has no `indexedDB` global. This is the
  // second blocker on Playwright's restore path, after the
  // Network.setCacheDisabled / Fetch.enable -32601 (see Gate 1).
  // The proof is exact, not just "it threw": the prologue's
  // message must EQUAL a direct undefined-property read's message
  // (Boa's wording for it is "cannot convert 'null' or
  // 'undefined' to object", not V8's "Cannot read properties
  // of undefined").
  const direct = await evalValue(
    "(() => { try { void globalThis.indexedDB.foo; return 'no-throw'; } catch (e) { return 'threw: ' + e.message; } })()",
  );
  const prologue = await evalAsync(
    "(async () => { var _a, _b; try { for (const db of await ((_b = (_a = globalThis.indexedDB).databases) == null ? void 0 : _b.call(_a)) || []) {} return 'no-throw'; } catch (e) { return 'threw: ' + e.message; } })()",
  );
  assert(
    typeof prologue === 'string' &&
      prologue.startsWith('threw:') &&
      prologue === direct,
    `restore IndexedDB prologue throws like a direct undefined-property read, got prologue=${JSON.stringify(prologue)} direct=${JSON.stringify(direct)}`,
  );
  console.error(`[cdp-storage] restore prologue: ${prologue}`);

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 3. Full API, exact strings.
  assert(
    (await evalValue(
      "(() => { localStorage.setItem('k1', 'v1'); localStorage.setItem('k2', 'v2'); return localStorage.getItem('k1'); })()",
    )) === 'v1',
    'setItem/getItem',
  );
  assert((await evalValue('localStorage.length')) === 2, 'length 2');
  assert((await evalValue("localStorage.key(0)")) === 'k1', 'key(0)');
  assert((await evalValue("localStorage.key(1)")) === 'k2', 'key(1)');
  assert((await evalValue('localStorage.key(2)')) === null, 'key(2) null');
  assert((await evalValue("localStorage.getItem('missing')")) === null, 'getItem missing null');
  assert(
    (await evalValue(
      "(() => { localStorage.removeItem('k2'); return localStorage.length; })()",
    )) === 1,
    'removeItem',
  );
  assert(
    (await evalValue(
      "(() => { localStorage.clear(); return localStorage.length; })()",
    )) === 0,
    'clear',
  );

  // 4. Object.keys enumeration (insertion order).
  assert(
    (await evalValue(
      "(() => { localStorage.setItem('a', '1'); localStorage.setItem('b', '2'); return JSON.stringify(Object.keys(localStorage)); })()",
    )) === '["a","b"]',
    'Object.keys',
  );

  // 5. Indexed assignment + indexed read.
  assert(
    (await evalValue(
      "(() => { localStorage.c = '3'; return localStorage.getItem('c') + '/' + localStorage.c + '/' + localStorage.length; })()",
    )) === '3/3/3',
    'indexed assignment',
  );

  // 6. Quota throw, exact message.
  assert(
    (await evalValue(
      "(() => { try { localStorage.setItem('big', 'x'.repeat(5 * 1024 * 1024 + 1)); return 'no-throw'; } catch (e) { return e.name + ': ' + e.message; } })()",
    )) === 'QuotaExceededError: localStorage quota exceeded',
    'quota throw message',
  );

  // 7. sessionStorage basic.
  assert(
    (await evalValue(
      "(() => { sessionStorage.setItem('s1', 'sv1'); return sessionStorage.getItem('s1') + '/' + sessionStorage.length; })()",
    )) === 'sv1/1',
    'sessionStorage set/get',
  );

  // 8. Persistence across a second navigation to the same URL
  // (new realm, same origin store).
  const nav2 = await send('Page.navigate', { url: fixtureUrl });
  assert(nav2.result !== undefined, `second Page.navigate succeeds: ${JSON.stringify(nav2)}`);
  assert(
    (await evalValue("localStorage.getItem('a')")) === '1',
    'localStorage survives re-navigation',
  );
  assert(
    (await evalValue("JSON.stringify(Object.keys(localStorage))")) === '["a","b","c"]',
    'Object.keys after re-navigation',
  );
  assert(
    (await evalValue("sessionStorage.getItem('s1')")) === 'sv1',
    'sessionStorage survives re-navigation',
  );

  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  console.log(JSON.stringify({ ok: true, prologue }));
} catch (e) {
  fail(`unexpected error: ${e && e.stack ? e.stack : e}`);
}
