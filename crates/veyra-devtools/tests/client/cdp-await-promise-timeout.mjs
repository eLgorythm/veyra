// Gate 1 (M105, CDP guard — CORRECTED by M127, M112 precedent):
// the CDP await path now waits in REAL TIME like BiDi.
// Before M127 this gate asserted the CDP fast-error path:
// `Runtime.callFunctionOn` / `Runtime.evaluate` with
// `awaitPromise: true` on a promise waiting on a FUTURE timer
// errored FAST ("promise did not settle…") in well under 1 s.
// That fast error was the G2 defect (Testing #3): any Promise
// still pending right after `goto` threw, and Playwright
// rewrote the -32602 into "Execution context was destroyed".
// M127 gives CDP awaited evaluates the same 30 s real-time
// wait BiDi has had since M105 (`CDP_AWAIT_WAIT`,
// `crates/veyra-devtools/src/server.rs`), so the old
// assertions (1)–(2) are the BUG, not the contract — the gate
// was wrong, not the engine. See `docs/G2_RACE_EVALUATION.md`
// §5.1. The fast-error contract itself is unchanged at engine
// level and is still pinned by the M105 engine tests
// (`crates/veyra-engine-api/tests/await_promise_wait.rs`,
// `none_path_still_errors_fast_on_a_future_timer_promise`);
// the CDP server simply no longer passes `None` for awaited
// calls (the one remaining `None` caller is the non-awaited
// `runImmediately` path, server.rs:4029).
//
// Raw WebSocket CDP (the `cdp-input-mouse.mjs` pattern —
// `page.context().newCDPSession(page)` needs
// `Target.attachToBrowserTarget`, which Veyra does not
// implement).
//
// Assertions:
//   (1) `Runtime.callFunctionOn` with `awaitPromise: true` on
//       a function returning a promise that resolves after a
//       5 s timer → RESOLVES to 42 in ~5 s (real-time wait,
//       well under the 30 s bound);
//   (2) same via `Runtime.evaluate` with `awaitPromise: true`
//       → resolves to 1 in ~5 s;
//   (3) `Runtime.callFunctionOn` with `awaitPromise: true` on
//       an already-resolved promise still returns the value
//       (the guard is not vacuous — the CDP await path still
//       works for due promises);
//   (4) the page is still usable afterwards;
//   (5) a NEVER-settling promise errors with "did not settle"
//       after the ~30 s bound (the wait is bounded, not
//       infinite — the §5 safety property).
//
// Usage: node cdp-await-promise-timeout.mjs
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
  '<!doctype html><title>Veyra Await Fixture</title>' +
  '<body style="margin:0"><div id="x">x</div></body>';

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

const ok = (step, detail = '') => {
  console.error(
    `[cdp-await-promise-timeout] ${step} OK${detail ? ` (${detail})` : ''}`,
  );
};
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
  ok('page target exists');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  ok('websocket connected');
  let id = 0;
  const pending = new Map();
  ws.on('message', (data) => {
    const value = JSON.parse(data.toString());
    if (value.id !== undefined && pending.has(value.id)) {
      pending.get(value.id)(value);
      pending.delete(value.id);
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
  const evalValue = async (expression, extra = {}) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, ...extra });
    if (r.error) fail(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      fail(`evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result?.result?.value;
  };

  const enable = await send('Page.enable', {});
  if (enable.result === undefined) fail(`Page.enable succeeds: ${JSON.stringify(enable)}`);
  ok('Page.enable succeeds');
  const nav = await send('Page.navigate', { url: fixtureUrl });
  if (nav.result === undefined) fail(`Page.navigate succeeds: ${JSON.stringify(nav)}`);
  ok('Page.navigate succeeds');

  // (1) callFunctionOn, awaitPromise, 5 s timer promise → RESOLVES
  // (M127: the real-time wait; the pre-M127 fast error was G2).
  let t0 = Date.now();
  const r1 = await send('Runtime.callFunctionOn', {
    functionDeclaration:
      'function() { return new Promise(r => setTimeout(() => r(42), 5000)); }',
    awaitPromise: true,
    returnByValue: true,
  });
  const ms1 = Date.now() - t0;
  if (r1.error || r1.result?.result?.value !== 42) {
    fail(`callFunctionOn resolves 5s timer promise, got ${JSON.stringify(r1)}`);
  }
  ok('1 callFunctionOn resolves future-timer promise', `value 42 in ${ms1} ms`);
  if (ms1 < 4000 || ms1 >= 10_000) fail(`callFunctionOn must resolve near the 5 s timer, took ${ms1} ms`);
  ok('1 callFunctionOn resolves near the timer', `${ms1} ms`);

  // (2) Runtime.evaluate, awaitPromise, 5 s timer promise → resolves.
  // NOTE: unlike callFunctionOn (a transport error, -32602), the
  // evaluate path surfaces the host error as `exceptionDetails`
  // with the same message — pre-existing server behavior, not an
  // M105 difference. On success both return the value.
  t0 = Date.now();
  const r2 = await send('Runtime.evaluate', {
    expression:
      '(async () => { await new Promise(r => setTimeout(() => r(1), 5000)); return 1; })()',
    awaitPromise: true,
    returnByValue: true,
  });
  const ms2 = Date.now() - t0;
  if (r2.error || r2.result?.result?.value !== 1) {
    fail(`Runtime.evaluate resolves 5s timer promise, got ${JSON.stringify(r2)}`);
  }
  ok('2 Runtime.evaluate resolves future-timer promise', `value 1 in ${ms2} ms`);
  if (ms2 < 4000 || ms2 >= 10_000) fail(`Runtime.evaluate must resolve near the 5 s timer, took ${ms2} ms`);
  ok('2 Runtime.evaluate resolves near the timer', `${ms2} ms`);

  // (3) The CDP await path still works for an already-resolved promise.
  const r3 = await send('Runtime.callFunctionOn', {
    functionDeclaration: 'function() { return Promise.resolve(7); }',
    awaitPromise: true,
    returnByValue: true,
  });
  if (r3.error || r3.result?.result?.value !== 7) {
    fail(`callFunctionOn resolved promise, got ${JSON.stringify(r3)}`);
  }
  ok('3 callFunctionOn returns already-resolved promise');

  // (4) The page is still usable afterwards.
  if ((await evalValue('1 + 1')) !== 2) fail('page usable after the awaits');
  ok('4 page usable after the awaits');

  // (5) A never-settling promise errors after the ~30 s bound
  // (the wait is bounded, not infinite).
  t0 = Date.now();
  const r5 = await send('Runtime.callFunctionOn', {
    functionDeclaration: 'function() { return new Promise(() => {}); }',
    awaitPromise: true,
    returnByValue: true,
  });
  const ms5 = Date.now() - t0;
  const desc5 = r5.error?.message || r5.result?.exceptionDetails?.exception?.description || '';
  if (!desc5.includes('did not settle')) {
    fail(`never-settling promise must error "did not settle", got ${JSON.stringify(r5)}`);
  }
  ok('5 never-settling promise errors after the bound', `${desc5} in ${ms5} ms`);
  if (ms5 < 29_000 || ms5 >= 40_000) fail(`bound must be ~30 s, took ${ms5} ms`);

  ws.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
