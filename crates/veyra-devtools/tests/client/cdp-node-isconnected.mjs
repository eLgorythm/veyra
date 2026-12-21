// Gate 2 (M33): raw-WebSocket CDP smoke for `Node.isConnected`.
// Spawns `veyra devtools --port 0`, navigates the blank tab to a
// local fixture, then checks `isConnected` for the document, a
// static element, the `#late` element added by a setTimeout (M32
// timer tick), a detached element, and a detached subtree child —
// the same calls a real automation client makes.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-node-isconnected.mjs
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
  '<!doctype html><title>Veyra isConnected Fixture</title>' +
  '<body style="margin:0">' +
  '<div id="app"><div id="target">Target text</div></div>' +
  '<script>setTimeout(function(){ var d = document.createElement("div"); d.id = "late"; d.textContent = "Late text"; document.body.appendChild(d); }, 300);</script>' +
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

  // 1. The document itself is connected.
  assert(
    (await evaluate('return document.isConnected;')) === true,
    'document.isConnected === true',
  );

  // 2. A static element inside the document is connected.
  assert(
    (await evaluate("return document.getElementById('target').isConnected;")) === true,
    '#target isConnected === true',
  );

  // 3. `#late`, added by setTimeout(300) (M32 timer tick), is
  // connected once it exists — poll until it appears.
  let lateConnected = null;
  for (let i = 0; i < 20; i++) {
    lateConnected = await evaluate(
      "var el = document.getElementById('late'); return el ? el.isConnected : null;",
    );
    if (lateConnected !== null) break;
    await new Promise((r) => setTimeout(r, 100));
  }
  assert(lateConnected === true, `#late isConnected === true, got ${lateConnected}`);

  // 4. A detached element is NOT connected (anti-blanket-true).
  assert(
    (await evaluate("return document.createElement('div').isConnected;")) === false,
    'detached createElement isConnected === false',
  );

  // 5. A child appended to a detached parent is NOT connected.
  assert(
    (await evaluate(
      "var d = document.createElement('div'); \
       var c = document.createElement('span'); \
       d.appendChild(c); return c.isConnected;",
    )) === false,
    'detached subtree child isConnected === false',
  );

  console.log(JSON.stringify({ ok: true }));
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (err) {
  fail(String(err && err.stack ? err.stack : err));
}
