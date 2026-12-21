// Gate 2 (M32): raw-WebSocket CDP smoke for the engine-thread
// timer tick. Spawns `veyra devtools --port 0`, navigates the
// blank tab to a local fixture, then proves — WITHOUT sending any
// evaluate that could itself drive time — that a setTimeout(300)
// fires and a setInterval(100) keeps firing while the client just
// waits. Step 3 used to record that `requestAnimationFrame` was
// still undefined (the next gap at M32); M35 implemented rAF, so
// since M35 it asserts the function exists instead.
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-timer-tick.mjs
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
  '<!doctype html><title>Veyra Timer Fixture</title>' +
  '<body style="margin:0">' +
  '<script>window.__n = 0; ' +
  'setTimeout(function(){ var d = document.createElement("div"); d.id = "late"; d.textContent = "Late text"; document.body.appendChild(d); }, 300); ' +
  'setInterval(function(){ window.__n++; }, 100);</script>' +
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
  const evalValue = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true });
    return r.result?.result?.value;
  };

  const enable = await send('Page.enable', {});
  assert(enable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(enable)}`);
  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);

  // 1. setTimeout(300) fires while the client only waits: poll
  // until #late exists (2 s bound, loose on purpose).
  let late = false;
  for (let i = 0; i < 20 && !late; i++) {
    late = (await evalValue("!!document.getElementById('late')")) === true;
    if (!late) await new Promise((r) => setTimeout(r, 100));
  }
  assert(late, '#late appears within 2 s of wall-clock waiting');

  // 2. setInterval(100) keeps firing: read the counter twice
  // ~300 ms apart; it must rise.
  const n1 = await evalValue('window.__n');
  assert(typeof n1 === 'number' && n1 >= 1, `interval fired at least once (n1=${n1})`);
  await new Promise((r) => setTimeout(r, 300));
  const n2 = await evalValue('window.__n');
  assert(typeof n2 === 'number' && n2 > n1, `interval keeps firing (n1=${n1}, n2=${n2})`);

  // 3. requestAnimationFrame exists since M35 (this step
  // recorded its absence at M32 — the gap is closed).
  const raf = await evalValue('typeof requestAnimationFrame');
  assert(raf === 'function', `requestAnimationFrame exists since M35, got ${raf}`);

  ws.close();
  console.log(JSON.stringify({ ok: true }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
