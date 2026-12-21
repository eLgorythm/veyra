// Gate 2 (M31): raw-WebSocket CDP smoke for `enumerable` on
// `Runtime.getProperties`. Spawns `veyra devtools --port 0`,
// navigates the blank tab to a local fixture, then checks that
// every property carries an honest `enumerable` flag: array
// indices true, `length` absent (no own property — M158 §4.5),
// plain-object keys true, and a `defineProperty` non-enumerable
// property false — the same calls Playwright's `page.$$` makes
// (it drops every property without `enumerable: true`).
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-get-properties-enumerable.mjs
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
  '<!doctype html><title>Veyra GetProperties Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="target">Target text</div>' +
  '<ul><li>one</li><li>two</li><li>three</li></ul>' +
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

  const evalHandle = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: false });
    const objectId = r.result?.result?.objectId;
    assert(typeof objectId === 'string', `evaluate ${expression} returns a handle: ${JSON.stringify(r)}`);
    return objectId;
  };
  const getProps = async (objectId, ownProperties) => {
    const r = await send('Runtime.getProperties', { objectId, ownProperties });
    const props = r.result?.result;
    assert(Array.isArray(props), `getProperties returns an array: ${JSON.stringify(r)}`);
    return props;
  };
  const byName = (props, name) => props.find((p) => p.name === name);
  const enumerable = (props, name) => {
    const p = byName(props, name);
    assert(p !== undefined, `property ${name} present: ${JSON.stringify(props)}`);
    assert(typeof p.enumerable === 'boolean', `property ${name} carries enumerable: ${JSON.stringify(p)}`);
    return p.enumerable;
  };

  // 1. querySelectorAll array: indices enumerable; `length` has
  // no own property at all (M158 §4.5: a NodeList has no own
  // `length` descriptor — the M158 §4.5 adjudication, already
  // proven by the corrected integration test).
  const arrayId = await evalHandle("document.querySelectorAll('li')");
  const arrayProps = await getProps(arrayId, true);
  assert(arrayProps.length === 3, `qsa array has 3 own properties: ${JSON.stringify(arrayProps)}`);
  assert(enumerable(arrayProps, '0') === true, 'index 0 enumerable');
  assert(enumerable(arrayProps, '1') === true, 'index 1 enumerable');
  assert(enumerable(arrayProps, '2') === true, 'index 2 enumerable');
  assert(
    byName(arrayProps, 'length') === undefined,
    `length has NO own property (M158 §4.5): ${JSON.stringify(arrayProps)}`,
  );
  assert(
    byName(arrayProps, '0').value?.subtype === 'node',
    `index 0 still a node: ${JSON.stringify(byName(arrayProps, '0'))}`,
  );

  // 2. plain object: keys enumerable.
  const objId = await evalHandle('({a: 1})');
  const objProps = await getProps(objId, true);
  assert(enumerable(objProps, 'a') === true, 'plain object key enumerable');

  // 3. defineProperty non-enumerable: false (proof: not blanket-true).
  const hiddenId = await evalHandle(
    "(() => { const o = {visible: 1}; Object.defineProperty(o, 'hidden', {value: 2, enumerable: false}); return o; })()",
  );
  const hiddenProps = await getProps(hiddenId, true);
  assert(enumerable(hiddenProps, 'visible') === true, 'visible enumerable');
  assert(enumerable(hiddenProps, 'hidden') === false, 'hidden NOT enumerable');

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
