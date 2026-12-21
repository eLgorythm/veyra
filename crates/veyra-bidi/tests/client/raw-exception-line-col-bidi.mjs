// Gate 2 (M131): raw-WebSocket BiDi — `exceptionDetails`
// lineNumber/columnNumber are REAL, from `JsError.line`/`column`
// (M128), not (0, 0) as M96 proved live. Spawns `veyra bidi
// --port 0` against a loopback fixture; each throw shape is ONE
// check on the `script.evaluate` result `exceptionDetails`:
//   1. `throw new Error('boom-1')` — (0, 6)
//   2. multiline throw on line 3 — (2, 6)
//   3. native TypeError (`null.x`) — (0, 5)
//   4. page-script throw — BiDi has NO exceptionDetails on its
//      event path: page-script throws surface as `log.entryAdded`
//      `type: "javascript"` (see `errors_to_log_events`), which
//      carries only `text`. The honest observable here is
//      exactly one such event whose text contains the throw
//      message AND its position substring `(script:0:2:7)`.
//   5. module throw of a primitive reason (dynamic import) —
//      (0, 0) PINNED honestly: no `.stack` → no position (the
//      known M128 limitation, not a failure)
//   6. SyntaxError (`eval('{{{')`) — (0, 4)
// Expected numbers were DERIVED live at build time from the
// actual Boa messages (first stack frame, frame-first — see
// derive-probe-bidi.log): identical to the CDP gate's numbers,
// as both adapters read the same `JsError` fields.
// PLAN CORRECTION (same as CDP): check 6 surfaces via the
// FIRST-FRAME shape `(1:5)`, not the `at line 1, col 7
// (native)` shape the plan anticipated — a direct parse error
// yields `SyntaxError: abrupt end (native)` with NO position
// at all; see derive-probe-bidi.log C6b.
// Every evaluate races a 10 s watchdog (a hang is a recorded
// failure, not a stuck script).
//
// Run from anywhere:
//   node crates/veyra-bidi/tests/client/raw-exception-line-col-bidi.mjs
// Exit 0 = all 6 checks passed; exit 1 = failure.

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const WebSocket = require('ws');

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');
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

const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const wsUrl = await new Promise((resolve, reject) => {
  const timer = setTimeout(
    () => reject(new Error(`server did not print its ws URL in 10s; stdout=${serverOut} stderr=${serverErr}`)),
    10_000,
  );
  const check = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); }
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
  console.error(`[raw-exception-line-col-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
}

const fail = (message) => {
  console.error(`FAIL: ${message}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

try {
  const ws = new WebSocket(wsUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  let id = 0;
  const pending = new Map();
  const logEvents = [];
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
      return;
    }
    if (value.method === 'log.entryAdded') logEvents.push(value.params);
  });
  const call = (method, params) =>
    new Promise((resolve, reject) => {
      const mid = ++id;
      pending.set(mid, resolve);
      ws.send(JSON.stringify({ id: mid, method, params }));
      setTimeout(() => reject(new Error(`TIMEOUT ${method} after 10s`)), 10_000);
    });
  const expectSuccess = (reply, method) => {
    if (reply.type !== 'success') fail(`${method} failed: ${JSON.stringify(reply)}`);
    return reply.result;
  };
  const evalThrow = async (expression, awaitPromise = false) => {
    const r = expectSuccess(
      await call('script.evaluate', { expression, target: { context: ctx }, awaitPromise }),
      `script.evaluate ${expression}`,
    );
    if (r.type !== 'exception') fail(`script.evaluate ${expression} did not throw: ${JSON.stringify(r)}`);
    return r.exceptionDetails;
  };
  const pos = (d) => (d ? `(${d.lineNumber}, ${d.columnNumber})` : '<none>');

  expectSuccess(await call('session.new', { capabilities: {} }), 'session.new');
  const ctx = expectSuccess(
    await call('browsingContext.create', { type: 'tab', userContext: 'default' }),
    'browsingContext.create',
  ).context;
  expectSuccess(await call('session.subscribe', { events: ['log.entryAdded'] }), 'session.subscribe');

  // 1. throw new Error — first frame (1:7) → (0, 6).
  let d = await evalThrow("throw new Error('boom-1')");
  check('1 throw-new-Error (0, 6)',
    d?.lineNumber === 0 && d?.columnNumber === 6,
    `exceptionDetails ${pos(d)} raw=${JSON.stringify(d)}`);

  // 2. multiline throw on line 3 — first frame (3:7) → (2, 6).
  d = await evalThrow("0;\n0;\nthrow new Error('boom-3')");
  check('2 multiline-throw (2, 6)',
    d?.lineNumber === 2 && d?.columnNumber === 6,
    `exceptionDetails ${pos(d)} raw=${JSON.stringify(d)}`);

  // 3. native TypeError — first frame (1:6) → (0, 5).
  d = await evalThrow('null.x');
  check('3 native-TypeError (0, 5)',
    d?.lineNumber === 0 && d?.columnNumber === 5,
    `exceptionDetails ${pos(d)} raw=${JSON.stringify(d)}`);

  // 4. page-script throw — the honest BiDi observable is the
  // `log.entryAdded` javascript event (no exceptionDetails on
  // this path by design). Exactly one, carrying the message
  // and its position substring.
  const beforePage = logEvents.length;
  expectSuccess(
    await call('browsingContext.navigate', { context: ctx, url: `${fixtureUrl}page`, wait: 'complete' }),
    'browsingContext.navigate /page',
  );
  await sleep(600);
  const pageEvents = logEvents
    .slice(beforePage)
    .filter((p) => p.type === 'javascript' && (p.text ?? '').includes('page-boom'));
  check('4 page-script throw log.entryAdded javascript event',
    pageEvents.length === 1 && pageEvents[0].text.includes('(script:0:2:7)'),
    `events=${pageEvents.length} first=${JSON.stringify(pageEvents[0])}`);

  // 5. module throw of a primitive reason — (0, 0) PINNED.
  d = await evalThrow(`import('${fixtureUrl}prim.mjs')`, true);
  check('5 module-primitive (0, 0) pinned',
    d?.lineNumber === 0 && d?.columnNumber === 0,
    `exceptionDetails ${pos(d)} raw=${JSON.stringify(d)}`);

  // 6. SyntaxError via eval — first frame (1:5) → (0, 4).
  d = await evalThrow("eval('{{{')");
  check('6 SyntaxError (0, 4)',
    d?.lineNumber === 0 && d?.columnNumber === 4,
    `exceptionDetails ${pos(d)} raw=${JSON.stringify(d)}`);

  const failed = results.filter((r) => !r.ok);
  console.error(`[raw-exception-line-col-bidi] ${results.length - failed.length}/${results.length} checks passed`);
  server.kill('SIGTERM');
  fixture.close();
  ws.close();
  process.exit(failed.length ? 1 : 0);
} catch (e) {
  fail(`unexpected error: ${e?.stack ?? e}`);
}
