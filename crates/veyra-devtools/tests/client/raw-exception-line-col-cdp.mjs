// Gate 1 (M131): raw-WebSocket CDP — `exceptionDetails`
// lineNumber/columnNumber are REAL, from `JsError.line`/`column`
// (M128), not (0, 0) as M96 proved live. Spawns `veyra devtools
// --port 0` against a loopback fixture; for each throw shape
// asserts BOTH the evaluate-result `exceptionDetails` AND the
// `Runtime.exceptionThrown` event (both go through the same
// helper — the gate pins both):
//   1. `throw new Error('boom-1')` — (0, 6)
//   2. multiline throw on line 3 — (2, 6)
//   3. native TypeError (`null.x`) — (0, 5)
//   4. page-script throw (inline script, throw on script line 2)
//      — event (1, 6)
//   5. module throw of a primitive reason (dynamic import) —
//      (0, 0) PINNED honestly: no `.stack` → no position (the
//      known M128 limitation, not a failure)
//   6. SyntaxError (`eval('{{{')`) — (0, 4)
// Expected numbers were DERIVED live at build time from the
// actual Boa messages (first stack frame, frame-first — see
// derive-probe-cdp.log): e.g. check 1's description is
// `Error: boom-1 (<devtools>:1:7)` + `at <main>
// (<devtools>:1:7)` → 1-based (1, 7) → 0-based (0, 6).
// They were NOT copied from the M96 probe log (whose
// expressions differed: `(1:39)`/`(1:16)` there).
// PLAN CORRECTION: check 6 surfaces via the FIRST-FRAME shape
// `(1:5)`, not the `at line 1, col 7 (native)` shape the plan
// anticipated — a direct parse error (`{{{` as the expression)
// yields `SyntaxError: abrupt end (native)` with NO position
// at all, i.e. (0, 0); see derive-probe-bidi.log C6b.
// Every evaluate races a 10 s watchdog (a hang is a recorded
// failure, not a stuck script).
//
// Run from anywhere:
//   node crates/veyra-devtools/tests/client/raw-exception-line-col-cdp.mjs
// Exit 0 = all 6 checks passed; exit 1 = failure.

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

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// The inline script throws on its line 2 (`throw` is the first
// statement after the newline following `<script>`); Boa reports
// the `new Error` call site, script line 2 col 7.
const pageHtml =
  '<!doctype html><html><head><title>p</title></head>' +
  '<body style="margin:0"><div id="t">ok</div>' +
  '<script>\nthrow new Error(\'page-boom\');\n</script>' +
  '</body></html>';
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/page') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(pageHtml);
  } else if (url.pathname === '/prim.mjs') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end("throw 'prim-reason';\n");
  } else {
    res.writeHead(404);
    res.end();
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const server = spawn(veyraBin, ['devtools', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const port = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); }
  };
  server.stdout.on('data', check);
  server.on('exit', (code) => {
    clearTimeout(timer);
    reject(new Error(`server exited early with code ${code}; stderr=${serverErr}`));
  });
  check();
});

const results = [];
function check(name, cond, detail = '') {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[raw-exception-line-col-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
}

const fail = (message) => {
  console.error(`FAIL: ${message}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

try {
  const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  if (!page) fail('a page target exists in /json/list');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  const exceptionEvents = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
      return;
    }
    if (value.method === 'Runtime.exceptionThrown') {
      exceptionEvents.push(value.params);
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
  const withWatchdog = (promise, ms, label) =>
    Promise.race([
      promise,
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error(`TIMEOUT ${label} after ${ms}ms`)), ms),
      ),
    ]);
  const drain = async (ms = 300) => {
    await sleep(ms);
    return exceptionEvents.slice();
  };
  const eventsWith = (events, needle) =>
    events.filter((p) => (p.exceptionDetails?.exception?.description ?? '').includes(needle));
  // Evaluate that throws: returns the result exceptionDetails
  // plus the count of NEW exceptionThrown events it produced.
  const evalThrow = async (expression, awaitPromise = false) => {
    const before = exceptionEvents.length;
    const r = await withWatchdog(
      send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise }),
      10_000,
      `evaluate ${expression}`,
    );
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    const events = await drain();
    return { details: r.result?.exceptionDetails, newEvents: events.slice(before) };
  };
  const pos = (d) => (d ? `(${d.lineNumber}, ${d.columnNumber})` : '<none>');

  const enable = await send('Runtime.enable', {});
  if (enable.result === undefined) fail(`Runtime.enable succeeds: ${JSON.stringify(enable)}`);
  const pageEnable = await send('Page.enable', {});
  if (pageEnable.result === undefined) fail(`Page.enable succeeds: ${JSON.stringify(pageEnable)}`);

  // 1. throw new Error — first frame (1:7) → (0, 6).
  // Each shape is ONE check: result AND event must agree.
  let t = await evalThrow("throw new Error('boom-1')");
  check('1 throw-new-Error (0, 6) result + event',
    t.details?.lineNumber === 0 && t.details?.columnNumber === 6 &&
      t.newEvents.length === 1 && t.newEvents[0].exceptionDetails?.lineNumber === 0 &&
      t.newEvents[0].exceptionDetails?.columnNumber === 6,
    `result ${pos(t.details)} events=${t.newEvents.length} event ${pos(t.newEvents[0]?.exceptionDetails)} desc=${JSON.stringify(t.details?.exception?.description)}`);

  // 2. multiline throw on line 3 — first frame (3:7) → (2, 6).
  t = await evalThrow("0;\n0;\nthrow new Error('boom-3')");
  check('2 multiline-throw (2, 6) result + event',
    t.details?.lineNumber === 2 && t.details?.columnNumber === 6 &&
      t.newEvents.length === 1 && t.newEvents[0].exceptionDetails?.lineNumber === 2 &&
      t.newEvents[0].exceptionDetails?.columnNumber === 6,
    `result ${pos(t.details)} events=${t.newEvents.length} event ${pos(t.newEvents[0]?.exceptionDetails)} desc=${JSON.stringify(t.details?.exception?.description)}`);

  // 3. native TypeError — first frame (1:6) → (0, 5).
  t = await evalThrow('null.x');
  check('3 native-TypeError (0, 5) result + event',
    t.details?.lineNumber === 0 && t.details?.columnNumber === 5 &&
      t.newEvents.length === 1 && t.newEvents[0].exceptionDetails?.lineNumber === 0 &&
      t.newEvents[0].exceptionDetails?.columnNumber === 5,
    `result ${pos(t.details)} events=${t.newEvents.length} event ${pos(t.newEvents[0]?.exceptionDetails)} desc=${JSON.stringify(t.details?.exception?.description)}`);

  // 4. page-script throw — the event is the observable (the
  // throw happens at load, not via an evaluate result).
  const beforePage = exceptionEvents.length;
  const nav = await withWatchdog(send('Page.navigate', { url: `${fixtureUrl}page` }), 10_000, 'Page.navigate /page');
  if (nav.result === undefined) fail(`Page.navigate /page failed: ${JSON.stringify(nav)}`);
  const afterNav = await drain(600);
  const pageEvents = eventsWith(afterNav.slice(beforePage), 'page-boom');
  check('4 page-script throw event (1, 6)',
    pageEvents.length === 1 && pageEvents[0].exceptionDetails?.lineNumber === 1 &&
      pageEvents[0].exceptionDetails?.columnNumber === 6,
    `events=${pageEvents.length} event ${pos(pageEvents[0]?.exceptionDetails)} desc=${JSON.stringify(pageEvents[0]?.exceptionDetails?.exception?.description)}`);

  // 5. module throw of a primitive reason — (0, 0) PINNED.
  // The reason has no `.stack`, so the engine honestly reports
  // no position (M128 limitation, unchanged by M131).
  t = await evalThrow(`import('${fixtureUrl}prim.mjs')`, true);
  check('5 module-primitive (0, 0) pinned result + event',
    t.details?.lineNumber === 0 && t.details?.columnNumber === 0 &&
      t.details?.exception?.description === 'prim-reason' &&
      t.newEvents.length === 1 && t.newEvents[0].exceptionDetails?.lineNumber === 0 &&
      t.newEvents[0].exceptionDetails?.columnNumber === 0,
    `result ${pos(t.details)} events=${t.newEvents.length} event ${pos(t.newEvents[0]?.exceptionDetails)} desc=${JSON.stringify(t.details?.exception?.description)}`);

  // 6. SyntaxError via eval — first frame (1:5) → (0, 4).
  t = await evalThrow("eval('{{{')");
  check('6 SyntaxError (0, 4) result + event',
    t.details?.lineNumber === 0 && t.details?.columnNumber === 4 &&
      t.newEvents.length === 1 && t.newEvents[0].exceptionDetails?.lineNumber === 0 &&
      t.newEvents[0].exceptionDetails?.columnNumber === 4,
    `result ${pos(t.details)} events=${t.newEvents.length} event ${pos(t.newEvents[0]?.exceptionDetails)} desc=${JSON.stringify(t.details?.exception?.description)}`);

  const failed = results.filter((r) => !r.ok);
  console.error(`[raw-exception-line-col-cdp] ${results.length - failed.length}/${results.length} checks passed`);
  server.kill('SIGTERM');
  fixture.close();
  ws.close();
  process.exit(failed.length ? 1 : 0);
} catch (e) {
  fail(`unexpected error: ${e?.stack ?? e}`);
}
