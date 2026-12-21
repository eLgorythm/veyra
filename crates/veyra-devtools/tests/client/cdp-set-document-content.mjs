// Gate (M161, CDP-only): `Page.setDocumentContent` over raw
// WebSocket. CDP-only: the check drives the CDP method
// directly — this is the ONLY script that exercises the
// `Page.setDocumentContent` arm itself (Playwright's
// `setContent` never calls it; Puppeteer-CDP does, but the
// driver gates use the `document.write` path).
//
// 1. Missing `html` param → error -32602 (INVALID_PARAMS).
//    The error is the EXPECTED outcome — on the old binary
//    the method is unknown, which is also an error, so this
//    step passes vacuously there and the negctl
//    discriminates on steps 2-4.
// 2. `setDocumentContent` with `{frameId, html}` succeeds
//    with result `{}` (empty object) and a
//    `Page.loadEventFired` follows (the navigation
//    lifecycle: new loader id, commit, load).
// 3. The new document is live: title/body/script marker
//    read back, URL + `history.length` unchanged.
// 4. A second `setDocumentContent` replaces the document
//    again (repeatable, no history push).
//
// `ws` lives in the bidi client's node_modules, loaded via
// createRequire. Run from anywhere:
//   node crates/veyra-devtools/tests/client/cdp-set-document-content.mjs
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
  '<!doctype html><html><head><title>Raw Fixture</title></head>' +
  '<body><p id="old">old</p></body></html>';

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
  console.error(`[cdp-set-document-content] ${step} OK`);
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

  const evalValue = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true });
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
  const L0 = await evalValue('history.length');

  const tree = await send('Page.getFrameTree', {});
  assert(tree.result !== undefined, `Page.getFrameTree succeeds: ${JSON.stringify(tree)}`);
  const frameId = tree.result.frameTree.frame.id;
  assert(typeof frameId === 'string' && frameId.length > 0, `frameId present: ${frameId}`);
  // The fixture load's events are spent; only post-
  // setDocumentContent events count from here on.
  events.length = 0;

  // 1. Missing `html` → -32602. (On the old binary the
  // method itself is unknown — also an error — so this
  // step passes vacuously there; the negctl discriminates
  // on steps 2-4.)
  const missing = await send('Page.setDocumentContent', { frameId });
  assert(
    missing.error !== undefined && missing.error.code === -32602,
    `missing html → -32602: ${JSON.stringify(missing)}`,
  );
  pass('1 missing html → -32602');

  // 2. setDocumentContent succeeds with `{}` and a load
  // event follows.
  const html1 =
    '<html><head><title>Raw</title><script>window.__raw = 5;</script></head>' +
    '<body><p id="r">raw-doc</p></body></html>';
  const set1 = await send('Page.setDocumentContent', { frameId, html: html1 });
  assert(set1.result !== undefined, `setDocumentContent succeeds: ${JSON.stringify(set1)}`);
  assert(
    typeof set1.result === 'object' && Object.keys(set1.result).length === 0,
    `result is {}: ${JSON.stringify(set1.result)}`,
  );
  await waitEvent((e) => e.method === 'Page.loadEventFired', '2 Page.loadEventFired after setDocumentContent');
  pass('2 setDocumentContent → {} + Page.loadEventFired');

  // 3. The new document is live; URL + length unchanged.
  const after1 = await evalValue(
    `[document.title, document.getElementById('r').textContent, String(window.__raw), location.href === '${fixtureUrl}', history.length - ${L0}].join('|')`,
  );
  assert(after1 === 'Raw|raw-doc|5|true|0', `new doc live, URL + length unchanged: got ${after1}`);
  pass('3 new document live, URL + history.length unchanged');

  // 4. A second setDocumentContent replaces again.
  const html2 =
    '<html><head><title>Raw2</title></head><body><p id="r">raw-doc-2</p></body></html>';
  const set2 = await send('Page.setDocumentContent', { frameId, html: html2 });
  assert(set2.result !== undefined, `second setDocumentContent succeeds: ${JSON.stringify(set2)}`);
  const after2 = await evalValue(
    `[document.title, document.getElementById('r').textContent, history.length - ${L0}].join('|')`,
  );
  assert(after2 === 'Raw2|raw-doc-2|0', `second replace landed: got ${after2}`);
  pass('4 second setDocumentContent replaces again');

  ws.close();
  console.log(JSON.stringify({ ok: true, passed }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail(String(error?.message ?? error));
}
