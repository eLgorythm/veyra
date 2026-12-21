// Measurement (M114 §4.2): the same blocking-then-timer
// scenario as Gate 1 BiDi, driven over CDP — raw-WS CDP, NOT
// Playwright `page.evaluate`: the CDP await path is fast-error
// by design (M105, pinned by cdp-await-promise-timeout.mjs — a
// promise waiting on a future timer NEVER settles over CDP;
// the real-time wait is BiDi-only), so a promise-returning
// `page.evaluate` over CDP throws instead of measuring. The
// timer is therefore created by a SYNC evaluate and observed
// by polling a flag with sync evaluates; the wall time from
// creation to observed fire is measured in Node.
//
// One-off measurement, NOT a regression (no `playwright-`
// prefix, so no glob picks it up): the CDP dispatch path is a
// separate call site from BiDi, so the number must be measured
// here, not assumed from the BiDi gate.
//
// Assertions (3, same thresholds as BiDi):
//   (1) After a ~45 ms blocking evaluate, a 50 ms `setTimeout`
//       observed by polling fires after >= 40 ms of wall time.
//   (2) `performance.now()` advances by >= 40 ms across the block.
//   (3) Control: a 50 ms timer WITHOUT a preceding block fires
//       after >= 40 ms of wall time.
//
// Usage: node timer-clock-cdp-measure.mjs
// Exit 0 = all assertions passed; exit 1 = failure.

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

const BLOCK_MS = 45;
const TIMER_MS = 50;
const MIN_MS = 40;

const fixtureHtml =
  '<!doctype html><html><head><title>Timer Clock</title></head>' +
  '<body style="margin:0"><p>timer clock fixture</p></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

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
const cdpPort = await new Promise((resolve, reject) => {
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
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[timer-clock-cdp-measure] ${cond ? 'PASS' : 'FAIL'} ${name}${detail ? ': ' + detail : ''}`);
};

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let code = 0;
try {
  const list = await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json();
  const page = list.find((e) => e.type === 'page');
  if (!page) throw new Error('no page target in /json/list');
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
    if (r.error) throw new Error(`evaluate ${expression} errored: ${JSON.stringify(r.error)}`);
    if (r.result?.exceptionDetails) {
      throw new Error(`evaluate ${expression} threw: ${JSON.stringify(r.result.exceptionDetails)}`);
    }
    return r.result?.result?.value;
  };
  // Create a 50 ms timer (sync evaluate), then poll the flag
  // with sync evaluates until it fires; return the wall time
  // from creation to observed fire.
  const measureTimer = async () => {
    await evalValue(`window.__fired = false; setTimeout(() => { window.__fired = true; }, ${TIMER_MS}); 'created'`);
    const t0 = Date.now();
    const deadline = t0 + 5000;
    for (;;) {
      if (await evalValue('window.__fired')) break;
      if (Date.now() > deadline) throw new Error('timer never fired within 5s');
      // Poll SLOWLY (15 ms): the idle tick only runs when no
      // command arrives within TICK_INTERVAL (10 ms) — a tight
      // poll loop starves it and the timer can never fire.
      await sleep(15);
    }
    return Date.now() - t0;
  };

  const enable = await send('Page.enable', {});
  if (enable.result === undefined) throw new Error('Page.enable failed');
  const nav = await send('Page.navigate', { url: `${base}/` });
  if (nav.result === undefined) throw new Error('Page.navigate failed');
  await sleep(500);

  const blockExpr = `(() => { const t0 = Date.now(); while (Date.now() - t0 < ${BLOCK_MS}) {} return 'blocked'; })()`;

  // (1) Block, then a 50 ms timer must take ~its delay.
  await evalValue(blockExpr);
  const awaitMs = await measureTimer();
  check('(1) CDP timer after block fires after >= 40 ms',
    awaitMs >= MIN_MS, `awaitMs=${awaitMs}`);

  // (2) `performance.now()` jumps by the block duration.
  const perfBefore = await evalValue('performance.now()');
  await evalValue(blockExpr);
  const perfAfter = await evalValue('performance.now()');
  const perfDelta = perfAfter - perfBefore;
  check('(2) CDP performance.now() advances by >= 40 ms across the block',
    perfDelta >= MIN_MS, `before=${perfBefore} after=${perfAfter} delta=${perfDelta}`);

  // (3) Control: no preceding block.
  const ctrlMs = await measureTimer();
  check('(3) CDP control timer without block fires after >= 40 ms',
    ctrlMs >= MIN_MS, `awaitMs=${ctrlMs}`);

  ws.close();
} catch (e) {
  console.error(`[timer-clock-cdp-measure] ${e.message}`);
  check('(harness) script completed without harness error', false, e.message);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: code === 0 && failed.length === 0, results }));
process.exit(code === 0 && failed.length === 0 ? 0 : 1);
