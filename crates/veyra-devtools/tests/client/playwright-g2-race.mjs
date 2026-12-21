// M127 gate — G2 race on CDP, permanent regression.
// Finding G2 (Testing #3): evaluating a Promise-returning
// expression immediately after `page.goto()` threw
// `page.evaluate: Execution context was destroyed, most likely
// because of a navigation` — while the same evaluate 300 ms
// later worked and a synchronous evaluate right after goto
// worked. The message was a lie: no context was destroyed.
// The server returned -32602 "promise did not settle after
// draining jobs" (CDP passed `await_wait: None` — the
// fast-error path — in the `Runtime.evaluate` and
// `Runtime.callFunctionOn` arms) and Playwright's
// `rewriteError` turned ANY non-JS CDP error into the
// "Execution context was destroyed" message. The fix
// (`crates/veyra-devtools/src/server.rs`, `CDP_AWAIT_WAIT` =
// 30 s, symmetric with BiDi's `BIDI_AWAIT_WAIT` since M105)
// gives CDP awaited evaluates the same real-time wait.
// Negative control: on the unmodified tree check 1 throws
// "Execution context was destroyed" (captured verbatim in
// `~/workspace/m127-logs/ws-proxy-g2-capture.log`:
// `Runtime.callFunctionOn id=33` → `-32602 "promise did not
// settle after draining jobs"`). Fixture: loopback `http`
// server only (no live network).
// Exit 0 = all 5 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node playwright-g2-race.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const pageHtml =
  '<!doctype html><html><head><title>G2 Page</title></head><body>' +
  '<div id="order">unset</div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[g2-race-cdp] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
const port = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
  const poll = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(t); resolve(Number(m[1])); }
  };
  server.stdout.on('data', poll);
  server.on('exit', (c) => { clearTimeout(t); reject(new Error('server exited ' + c + ': ' + serverErr)); });
  poll();
});

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const ctx = browser.contexts()[0] ?? (await browser.newContext());
  const page = await ctx.newPage();
  await page.goto(fixtureUrl);

  // 1. Immediate Promise evaluate (200 ms timer) after goto — resolves.
  try {
    const v = await page.evaluate(() => new Promise((r) => setTimeout(() => r('timer-ok-200'), 200)));
    check('1 immediate 200ms promise resolves', v === 'timer-ok-200', `got ${JSON.stringify(v)}`);
  } catch (e) {
    check('1 immediate 200ms promise resolves', false, e?.message ?? String(e));
  }

  // 2. Same with a 2 s timer — the wait is real-time, not the fast drain.
  try {
    const v = await page.evaluate(() => new Promise((r) => setTimeout(() => r('timer-ok-2000'), 2000)));
    check('2 immediate 2s promise resolves', v === 'timer-ok-2000', `got ${JSON.stringify(v)}`);
  } catch (e) {
    check('2 immediate 2s promise resolves', false, e?.message ?? String(e));
  }

  // 3. Synchronous evaluate right after goto still works.
  try {
    const v = await page.evaluate(() => document.getElementById('order').textContent);
    check('3 sync evaluate after goto works', v === 'unset', `got ${JSON.stringify(v)}`);
  } catch (e) {
    check('3 sync evaluate after goto works', false, e?.message ?? String(e));
  }

  // 4. A rejecting Promise surfaces the rejection with its message
  // (CDP preserves it — M96) — not a context error, not a timeout.
  try {
    await page.evaluate(() => Promise.reject(new Error('g2-reject-marker')));
    check('4 rejection surfaces as rejection', false, 'evaluate resolved instead of rejecting');
  } catch (e) {
    const msg = e?.message ?? String(e);
    const ok = msg.includes('g2-reject-marker') && !msg.includes('Execution context was destroyed');
    check('4 rejection surfaces as rejection', ok, msg);
  }

  // 5. Fresh goto, then TWO back-to-back Promise evaluates — the
  // second resolves (no one-shot state left by the wait).
  await page.goto(fixtureUrl);
  try {
    const v1 = await page.evaluate(() => new Promise((r) => setTimeout(() => r('first-ok'), 200)));
    const v2 = await page.evaluate(() => new Promise((r) => setTimeout(() => r('second-ok'), 200)));
    check('5 second promise evaluate resolves', v1 === 'first-ok' && v2 === 'second-ok', `got ${JSON.stringify(v1)} / ${JSON.stringify(v2)}`);
  } catch (e) {
    check('5 second promise evaluate resolves', false, e?.message ?? String(e));
  }

  await browser.close();
} catch (e) {
  console.error(JSON.stringify({ step: 'FATAL', error: e?.message ?? String(e) }));
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ passed, total: results.length, results }));
process.exit(code === 0 && passed === results.length ? 0 : 1);
