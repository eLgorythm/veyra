// Gate 2 (M39): raw-WebSocket CDP smoke for the Network
// domain. Spawns `veyra devtools --port 0`, navigates the
// blank tab to a local fixture (HTML + stylesheet + script),
// then proves over raw CDP:
//   1. `Network.enable` replies `{}`.
//   2. The document triplet arrives (`requestWillBeSent` ->
//      `responseReceived` -> `loadingFinished`), document
//      first, with requestId == the navigate reply's
//      loaderId, and the response carries the REAL headers
//      (never `{}`).
//   3. The stylesheet + script triplets arrive with types
//      `Stylesheet` / `Script` and their own fresh request ids.
//   4. `Network.getResponseBody` returns the document body
//      (marker text, `base64Encoded: false`) and the
//      stylesheet body.
//   5. `Network.getResponseBody` with an unknown requestId
//      errors honestly.
//   6. `Network.disable` replies `{}` (the stop-events
//      behaviour itself is covered by the Rust integration
//      test `network_disable_stops_events`).
//
// `ws` is NOT in this directory's node_modules (only
// playwright-core is) — it lives in the bidi client's
// node_modules, so it is loaded via createRequire with a path
// relative to this file. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-network.mjs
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
  '<!doctype html><title>Veyra Network Fixture</title>' +
  '<head><link rel="stylesheet" href="/style.css"><script src="/app.js"></script></head>' +
  '<body style="margin:0"><div id="t">NETWORK-CDP-MARKER</div></body>';
const fixtureCss = 'body { color: rgb(1, 2, 3); }';
const fixtureJs = "document.title = 'app-js-ran';";

const fixture = http.createServer((req, res) => {
  if (req.url === '/style.css') {
    res.writeHead(200, { 'content-type': 'text/css' });
    res.end(fixtureCss);
  } else if (req.url === '/app.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(fixtureJs);
  } else {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
  }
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
  // Every event (a message with no `id`) is collected here;
  // the navigate response arrives before the network events
  // (synchronous-burst ordering, M21), so the test polls
  // this array instead of expecting events inline.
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

  const pageEnable = await send('Page.enable', {});
  assert(pageEnable.result !== undefined, `Page.enable succeeds: ${JSON.stringify(pageEnable)}`);
  const netEnable = await send('Network.enable', {});
  assert(netEnable.result !== undefined, `Network.enable replies {{}}: ${JSON.stringify(netEnable)}`);

  const nav = await send('Page.navigate', { url: fixtureUrl });
  assert(nav.result !== undefined, `Page.navigate succeeds: ${JSON.stringify(nav)}`);
  const loaderId = nav.result.loaderId;
  assert(loaderId, `navigate returns a loaderId: ${JSON.stringify(nav)}`);

  // Wait for the three loadingFinished events (document +
  // stylesheet + script). The events arrive after the
  // navigate response; poll the collected array.
  const deadline = Date.now() + 10_000;
  const networkEvents = () => events.filter((e) => e.method?.startsWith('Network.'));
  let finished = [];
  while (Date.now() < deadline) {
    finished = networkEvents().filter((e) => e.method === 'Network.loadingFinished');
    if (finished.length >= 3) break;
    await new Promise((r) => setTimeout(r, 50));
  }
  assert(finished.length >= 3, `3 loadingFinished events arrive, got ${finished.length}: ${JSON.stringify(networkEvents())}`);

  const net = networkEvents();
  const rws = net.filter((e) => e.method === 'Network.requestWillBeSent');
  const rrs = net.filter((e) => e.method === 'Network.responseReceived');
  assert(rws.length === 3, `3 requestWillBeSent, got ${rws.length}: ${JSON.stringify(net)}`);
  assert(rrs.length === 3, `3 responseReceived, got ${rrs.length}: ${JSON.stringify(net)}`);

  // 2. Document triplet, first, requestId == loaderId.
  assert(rws[0].params.requestId === loaderId, `document requestId is the loaderId: ${JSON.stringify(rws[0])}`);
  assert(rws[0].params.loaderId === loaderId, 'document loaderId matches');
  assert(rws[0].params.type === 'Document', 'document type is Document');
  assert(rws[0].params.request.url === fixtureUrl, 'document url matches');
  assert(rrs[0].params.response.status === 200, 'document status 200');
  assert(
    typeof rrs[0].params.response.headers['content-type'] === 'string' &&
      rrs[0].params.response.headers['content-type'].includes('text/html'),
    `document carries real headers, not {{}}: ${JSON.stringify(rrs[0].params.response.headers)}`,
  );

  // 3. Subresource types + fresh request ids.
  assert(rws[1].params.type === 'Stylesheet', `stylesheet type: ${JSON.stringify(rws[1])}`);
  assert(rws[2].params.type === 'Script', `script type: ${JSON.stringify(rws[2])}`);
  assert(rws[1].params.requestId.startsWith('req-'), 'stylesheet has a fresh req- id');
  assert(rws[2].params.requestId.startsWith('req-'), 'script has a fresh req- id');
  assert(rws[1].params.requestId !== rws[2].params.requestId, 'subresource ids differ');

  // 4. getResponseBody: document + stylesheet.
  const docBody = await send('Network.getResponseBody', { requestId: loaderId });
  assert(docBody.result !== undefined, `getResponseBody(document) succeeds: ${JSON.stringify(docBody)}`);
  assert(docBody.result.body.includes('NETWORK-CDP-MARKER'), `document body has the marker: ${docBody.result.body}`);
  assert(docBody.result.base64Encoded === false, 'document body is text, not base64');
  const cssBody = await send('Network.getResponseBody', { requestId: rws[1].params.requestId });
  assert(cssBody.result !== undefined, `getResponseBody(stylesheet) succeeds: ${JSON.stringify(cssBody)}`);
  assert(cssBody.result.body.includes('rgb(1, 2, 3)'), `stylesheet body matches: ${cssBody.result.body}`);

  // 5. Unknown request id errors honestly.
  const unknown = await send('Network.getResponseBody', { requestId: 'req-999999' });
  assert(unknown.error !== undefined, `unknown requestId errors: ${JSON.stringify(unknown)}`);
  assert(unknown.error.message.includes('unknown request id'), `error names the problem: ${JSON.stringify(unknown)}`);

  // 6. Network.disable replies {}.
  const netDisable = await send('Network.disable', {});
  assert(netDisable.result !== undefined, `Network.disable replies {{}}: ${JSON.stringify(netDisable)}`);

  console.log(JSON.stringify({ ok: true }));
  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
