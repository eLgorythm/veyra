// Gate 2 (M25): raw-WebSocket CDP smoke for `Page.getLayoutMetrics`.
// Spawns `veyra devtools --port 0`, navigates the blank tab to a
// local 800x600 fixture, calls `Page.getLayoutMetrics`, and asserts
// all six fields + the fixture values. Also calls it once with NO
// `params` key at all (the method takes no parameters).
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-layout-metrics.mjs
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
  '<!doctype html><title>Veyra CDP Fixture</title>' +
  '<body style="margin:0"><div style="width:800px;height:600px;background:#5B8CFF">' +
  '<div style="width:100px;height:100px;background:#FF4136"></div>' +
  '</div></body>';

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

  const reply = await send('Page.getLayoutMetrics', {});
  assert(reply.result !== undefined, `getLayoutMetrics returns a result: ${JSON.stringify(reply)}`);
  const m = reply.result;
  for (const field of [
    'layoutViewport',
    'visualViewport',
    'contentSize',
    'cssLayoutViewport',
    'cssVisualViewport',
    'cssContentSize',
  ]) {
    assert(m[field] !== undefined, `field ${field} is present`);
  }
  assert(
    m.layoutViewport.clientWidth === 800 && m.layoutViewport.clientHeight === 600,
    `layoutViewport is 800x600: ${JSON.stringify(m.layoutViewport)}`,
  );
  assert(
    m.layoutViewport.pageX === 0 && m.layoutViewport.pageY === 0,
    `layoutViewport offsets are 0: ${JSON.stringify(m.layoutViewport)}`,
  );
  assert(
    m.contentSize.x === 0 &&
      m.contentSize.y === 0 &&
      m.contentSize.width === 800 &&
      m.contentSize.height === 600,
    `contentSize is {0,0,800,600}: ${JSON.stringify(m.contentSize)}`,
  );
  assert(
    m.visualViewport.scale === 1 && m.visualViewport.zoom === 1,
    `visualViewport scale/zoom are 1: ${JSON.stringify(m.visualViewport)}`,
  );
  assert(
    JSON.stringify(m.cssLayoutViewport) === JSON.stringify(m.layoutViewport),
    'cssLayoutViewport equals layoutViewport',
  );
  assert(
    JSON.stringify(m.cssVisualViewport) === JSON.stringify(m.visualViewport),
    'cssVisualViewport equals visualViewport',
  );
  assert(
    JSON.stringify(m.cssContentSize) === JSON.stringify(m.contentSize),
    'cssContentSize equals contentSize',
  );

  // No `params` key at all: still succeeds.
  const noParams = await send('Page.getLayoutMetrics');
  assert(
    noParams.result !== undefined,
    `no-params call succeeds: ${JSON.stringify(noParams)}`,
  );

  ws.close();
  console.log(
    JSON.stringify({
      ok: true,
      layoutViewport: m.layoutViewport,
      contentSize: m.contentSize,
      scale: m.visualViewport.scale,
    }),
  );
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
