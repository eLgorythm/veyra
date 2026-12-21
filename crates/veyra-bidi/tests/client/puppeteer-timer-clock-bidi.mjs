// Gate 1 (M114): Puppeteer over BiDi — timer-clock staleness
// (M111 §2.7). `HostState.now` is refreshed ONLY by `tick()`;
// a blocking command starves the idle tick, so a 50 ms
// `setTimeout` created after a ~45 ms block used to resolve in
// 2–3 ms (`due = stale_now + 50 ms`, already past in wall
// time). M114 refreshes every runtime's clock at engine command
// start, so the same timer now resolves in ~its delay.
//
// Puppeteer drives the page (main realm); a raw-WS BiDi client
// performs the sandbox-realm leg (named sandbox "iso").
//
// Assertions (5):
//   (1) (main) After a ~45 ms blocking evaluate in the MAIN
//       realm, a 50 ms `setTimeout` awaited via `awaitPromise`
//       resolves with `awaitMs >= 40`.
//   (2) (sandbox) Same scenario in the sandbox realm (`iso`):
//       `awaitMs >= 40`.
//   (3) (perf) `performance.now()` after the blocking command
//       is greater than before it by at least ~40 ms (wall time
//       advanced, not frozen).
//   (4) (control-no-block) A 50 ms timer awaited WITHOUT a
//       preceding block resolves with `awaitMs >= 40`.
//   (5) (iso) The sandbox sees no main globals.
//
// All assertions run even if an earlier one fails; the script
// exits 1 if any failed (summary JSON on stdout, per-assertion
// lines on stderr). The server is spawned here (debug `veyra
// bidi --port 0`) and killed in `finally`.
// Usage: node puppeteer-timer-clock-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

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
const pageUrl = `http://127.0.0.1:${port}/page`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[puppeteer-timer-clock-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${detail ? ': ' + detail : ''}`);
};

let code = 0;
const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`server did not print its ws URL in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      const m = chunk
        .toString()
        .match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });
  console.error(`[puppeteer-timer-clock-bidi] server at ${wsUrl}`);

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    await page.goto(pageUrl, { timeout: 30_000 });

    // --- Raw-WS BiDi client on the same server (named sandbox). ---
    const ws = new WebSocket(wsUrl);
    let nextId = 1;
    const pending = new Map();
    ws.onmessage = (msg) => {
      let value;
      try {
        value = JSON.parse(msg.data);
      } catch {
        return;
      }
      if (value.type === 'event') return;
      const entry = pending.get(value.id);
      if (entry) {
        pending.delete(value.id);
        entry(value);
      }
    };
    await new Promise((resolve, reject) => {
      ws.onopen = resolve;
      ws.onerror = () => reject(new Error('raw WebSocket connect failed'));
      setTimeout(() => reject(new Error('raw WebSocket open timeout 10s')), 10_000);
    });
    const call = (method, params = {}) => {
      const id = nextId++;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error(`${method} timed out after 30s`)), 30_000);
        pending.set(id, (reply) => {
          clearTimeout(timer);
          resolve(reply);
        });
        ws.send(JSON.stringify({ id, method, params }));
      });
    };
    const ok = (reply, method) => {
      if (reply.type !== 'success') {
        throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
      }
      return reply.result;
    };
    ok(await call('session.status'), 'session.status');
    ok(await call('session.new', { capabilities: {} }), 'session.new');
    const tree = ok(await call('browsingContext.getTree', {}), 'browsingContext.getTree');
    const ctxEntry = (tree.contexts ?? []).find((c) => c.url === pageUrl);
    if (!ctxEntry) {
      throw new Error(`no context with url ${pageUrl} in ${JSON.stringify(tree)}`);
    }
    const context = ctxEntry.context;
    const rawEval = async (expression, extra = {}) => {
      const r = await call('script.evaluate', { expression, target: { context }, ...extra });
      return ok(r, 'script.evaluate');
    };

    const blockExpr = `(() => { const t0 = Date.now(); while (Date.now() - t0 < ${BLOCK_MS}) {} return 'blocked'; })()`;
    const timerExpr = `new Promise((resolve) => setTimeout(() => resolve('done'), ${TIMER_MS}))`;

    // (1) (main) Block in main, then a 50 ms timer awaited via
    // `awaitPromise` must take ~its delay, not 2–3 ms.
    await page.evaluate(blockExpr);
    let t0 = Date.now();
    const mainResult = await page.evaluate(timerExpr);
    const mainMs = Date.now() - t0;
    check('(1) main timer after block resolves in >= 40 ms',
      mainResult === 'done' && mainMs >= MIN_MS, `result=${JSON.stringify(mainResult)} awaitMs=${mainMs}`);

    // (2) (sandbox) Same scenario in the sandbox realm.
    await rawEval(blockExpr, { target: { context, sandbox: 'iso' } });
    t0 = Date.now();
    const sbx = await rawEval(timerExpr, { target: { context, sandbox: 'iso' }, awaitPromise: true });
    const sbxMs = Date.now() - t0;
    const sbxResult = sbx.result?.type === 'string' ? sbx.result.value : undefined;
    check('(2) sandbox timer after block resolves in >= 40 ms',
      sbxResult === 'done' && sbxMs >= MIN_MS, `result=${JSON.stringify(sbxResult)} awaitMs=${sbxMs}`);

    // (3) (perf) `performance.now()` jumps by the block duration
    // between two reads — wall time, not frozen at the pre-block tick.
    const perfBefore = await page.evaluate(() => performance.now());
    await page.evaluate(blockExpr);
    const perfAfter = await page.evaluate(() => performance.now());
    const perfDelta = perfAfter - perfBefore;
    check('(3) performance.now() advances by >= 40 ms across the block',
      perfDelta >= MIN_MS, `before=${perfBefore} after=${perfAfter} delta=${perfDelta}`);

    // (4) (control-no-block) The normal path is unaffected.
    t0 = Date.now();
    const ctrlResult = await page.evaluate(timerExpr);
    const ctrlMs = Date.now() - t0;
    check('(4) control timer without block resolves in >= 40 ms',
      ctrlResult === 'done' && ctrlMs >= MIN_MS, `result=${JSON.stringify(ctrlResult)} awaitMs=${ctrlMs}`);

    // (5) (iso) The sandbox sees no main globals.
    await page.evaluate(() => { window.__timerGate = true; return true; });
    const sbxSees = await rawEval('typeof window.__timerGate === "undefined"',
      { target: { context, sandbox: 'iso' } });
    const sbxSeesBool = sbxSees.result?.type === 'boolean' ? sbxSees.result.value : undefined;
    check('(5) sandbox sees no main globals',
      sbxSeesBool === true, `typeof __timerGate in sandbox: ${JSON.stringify(sbxSeesBool)}`);

    try { ws.close(); } catch { /* already closed */ }
    await browser.close();
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[puppeteer-timer-clock-bidi] HARNESS ERROR: ${err.message}`);
  check('(harness) script completed without harness error', false, err.message);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }));
process.exit(failed.length === 0 ? 0 : 1);
