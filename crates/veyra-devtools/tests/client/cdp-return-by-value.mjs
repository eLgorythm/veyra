// Gate 2 (M30): raw-WebSocket CDP smoke for `returnByValue: true`
// on object results. Spawns `veyra devtools --port 0`, navigates
// the blank tab to a local fixture, then checks that
// `Runtime.evaluate` and `Runtime.callFunctionOn` with
// `returnByValue: true` carry a serialized JSON `value` for
// plain objects/arrays, stay handle-only (no `value`) for
// nodes/functions, and leave primitives unchanged — the same
// calls a real automation client makes.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-return-by-value.mjs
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
  '<!doctype html><title>Veyra ReturnByValue Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="target">Target text</div>' +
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

const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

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

  const resultOf = (reply) => reply.result?.result;

  // 1. evaluate object with returnByValue:true -> value + objectId.
  let r = resultOf(await send('Runtime.evaluate', {
    expression: '({a: 1})',
    returnByValue: true,
  }));
  assert(eq(r?.value, { a: 1 }), `evaluate object value: ${JSON.stringify(r)}`);
  assert(typeof r?.objectId === 'string' && r.objectId.length > 0, `objectId stays: ${JSON.stringify(r)}`);

  // 2. evaluate array -> value + subtype array.
  r = resultOf(await send('Runtime.evaluate', {
    expression: '([1, 2])',
    returnByValue: true,
  }));
  assert(eq(r?.value, [1, 2]), `evaluate array value: ${JSON.stringify(r)}`);
  assert(r?.subtype === 'array', `array subtype: ${JSON.stringify(r)}`);

  // 3. evaluate node -> NO value + subtype node.
  r = resultOf(await send('Runtime.evaluate', {
    expression: 'document.body',
    returnByValue: true,
  }));
  assert(r?.value === undefined, `node has no value: ${JSON.stringify(r)}`);
  assert(r?.subtype === 'node', `node subtype: ${JSON.stringify(r)}`);

  // 4. evaluate function -> NO value.
  r = resultOf(await send('Runtime.evaluate', {
    expression: '(function(){})',
    returnByValue: true,
  }));
  assert(r?.value === undefined, `function has no value: ${JSON.stringify(r)}`);
  assert(typeof r?.objectId === 'string', `function keeps handle: ${JSON.stringify(r)}`);

  // 5. evaluate primitive -> value unchanged.
  r = resultOf(await send('Runtime.evaluate', {
    expression: '1+1',
    returnByValue: true,
  }));
  assert(r?.value === 2, `1+1 value: ${JSON.stringify(r)}`);

  // 6. evaluate object with returnByValue:false -> NO value.
  r = resultOf(await send('Runtime.evaluate', {
    expression: '({a: 1})',
    returnByValue: false,
  }));
  assert(r?.value === undefined, `object without returnByValue has no value: ${JSON.stringify(r)}`);
  assert(typeof r?.objectId === 'string', `object without returnByValue keeps handle: ${JSON.stringify(r)}`);

  // 7. callFunctionOn, the exact Playwright textContent shape.
  r = resultOf(await send('Runtime.callFunctionOn', {
    functionDeclaration: 'function() { return {log: "hi", success: true, value: 42}; }',
    returnByValue: true,
  }));
  assert(
    eq(r?.value, { log: 'hi', success: true, value: 42 }),
    `callFunctionOn object value: ${JSON.stringify(r)}`,
  );

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
