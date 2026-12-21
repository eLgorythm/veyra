// M128 gate — window.onerror, permanent regression.
// Finding F1 (Testing #3): a page script throwing at load
// (`basic-script.html` throws `boom-1`) left `window.onerror`
// and an `error` listener on window empty, while the error WAS
// recorded in `script_errors` and automation `pageerror` fired
// (M96). The fix is in the executor
// (`crates/veyra-js/src/executor.rs`): page-script throws are
// reported as a window `error` event via
// `BoaRuntime::report_window_error` → `call_window_onerror`
// (`crates/veyra-js/src/events.rs`), which calls the live
// `window.onerror` entry with five arguments
// `(message, source, lineno, colno, error)` (WHATWG HTML
// §8.1.4.6 "report an exception") and fires `error` listeners
// with an event object carrying the same five values as data
// properties. A `true` return from the `onerror` entry cancels
// the (cancelable) event; it suppresses nothing else —
// automation `pageerror` / `exceptionDetails` (M96) are driven
// by `script_errors` recording, independent of the dispatch.
// Driver evaluates never fire `window.onerror` (Chrome does
// not fire it for DevTools evaluate errors) — check 5 is the
// tripwire. Fixture: loopback `http` server only (no live network).
// Exit 0 = all 7 checks pass; exit 1 = failure (summary JSON on stdout).
// Usage: node puppeteer-window-onerror-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const installHtml =
  '<script>' +
  'window.__calls = [];' +
  'window.onerror = function(m, s, l, c, e) {' +
  '  window.__calls.push({kind:"handler", m: String(m), s: String(s), l: l, c: c, isErr: e instanceof Error, errName: (e && e.name) || null});' +
  '};' +
  'window.addEventListener("error", function(ev) {' +
  '  window.__calls.push({kind:"listener", m: String(ev.message), s: String(ev.filename), l: ev.lineno, c: ev.colno, isErr: ev.error instanceof Error, prevented: ev.defaultPrevented});' +
  '});' +
  '</script>';

const throwHtml =
  '<!doctype html><html><head><title>Onerror Page</title></head><body>' +
  installHtml +
  '<script>throw new Error("boom-1");</script>' +
  '<script>window.__after1 = true; throw new Error("boom-2");</script>' +
  '<script src="/app.js"></script>' +
  '<script>window.__afterExt = true;</script>' +
  '</body></html>';

const cleanHtml =
  '<!doctype html><html><head><title>Clean Page</title></head><body>' +
  installHtml +
  '</body></html>';

const returnTrueHtml =
  '<!doctype html><html><head><title>Return True Page</title></head><body>' +
  '<script>' +
  'window.__calls = [];' +
  'window.onerror = function() { window.__calls.push("handler"); return true; };' +
  'window.addEventListener("error", function(ev) {' +
  '  window.__calls.push(ev.defaultPrevented ? "listener-prevented" : "listener-not-prevented");' +
  '});' +
  '</script>' +
  '<script>throw new Error("boom-rt");</script>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/app.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end('throw new Error("boom-ext");');
    return;
  }
  if (req.url === '/clean') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(cleanHtml);
    return;
  }
  if (req.url === '/return-true') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(returnTrueHtml);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(throwHtml);
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[window-onerror-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

const server = spawn(veyraBin, ['bidi', '--port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverErr = '';
server.stderr.on('data', (d) => {
  serverErr += d.toString();
});
let code = 0;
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

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    const pageErrors = [];
    page.on('pageerror', (e) => {
      pageErrors.push(e?.message ?? String(e));
    });
    const calls = () => page.evaluate(() => JSON.parse(JSON.stringify(window.__calls)));
    const callsWhen = async (n, timeoutMs = 5000) => {
      const start = Date.now();
      for (;;) {
        const c = await calls();
        if (c.length >= n) return c;
        if (Date.now() - start > timeoutMs) return c;
        await sleep(100);
      }
    };

    await page.goto(fixtureUrl, { timeout: 30_000 });
    const c = await callsWhen(6);

    // 1. Handler called with the throw's message + the page URL as source.
    const h1 = c.find((e) => e.kind === 'handler' && e.m.includes('boom-1'));
    check('handler-called-with-message-source',
      !!h1 && h1.s === fixtureUrl && h1.l === 1 && h1.c > 0 && h1.isErr && h1.errName === 'Error',
      JSON.stringify(c));

    // 2. Listener fires with the same values on the event object.
    const l1 = c.find((e) => e.kind === 'listener' && e.m.includes('boom-1'));
    check('listener-fires-with-event-props',
      !!l1 && l1.s === fixtureUrl && l1.l === 1 && l1.c > 0 && l1.isErr && l1.prevented === false,
      JSON.stringify(c));

    // 3. Registration order: handler before listener per throw, throws in
    // document order (boom-1, boom-2, boom-ext); later scripts still ran.
    const kinds = c.map((e) => `${e.kind}:${e.m.includes('boom-1') ? 'boom-1' : e.m.includes('boom-2') ? 'boom-2' : e.m.includes('boom-ext') ? 'boom-ext' : '?'}`).join(',');
    const after = await page.evaluate(() => ({ a1: window.__after1, aExt: window.__afterExt }));
    check('registration-order',
      kinds === 'handler:boom-1,listener:boom-1,handler:boom-2,listener:boom-2,handler:boom-ext,listener:boom-ext' &&
      after.a1 === true && after.aExt === true,
      JSON.stringify({ kinds, after }));

    // 4. External-script throw: source is the script's own URL.
    const hExt = c.find((e) => e.kind === 'handler' && e.m.includes('boom-ext'));
    check('external-script-throw',
      !!hExt && hExt.s === `${fixtureUrl}app.js` && hExt.isErr,
      JSON.stringify(c));

    // 5. Driver evaluate does NOT fire window.onerror, AND automation
    // pageerror still fires (M96 path independent of the dispatch).
    await page.goto(`${fixtureUrl}clean`, { timeout: 30_000 });
    const before = (await calls()).length;
    const evalErrorsBefore = pageErrors.length;
    await page.evaluate(() => { throw new Error('boom-eval'); }).catch(() => {});
    await sleep(500);
    const afterEval = await calls();
    check('driver-evaluate-no-onerror-pageerror-still-fires',
      afterEval.length === before &&
      pageErrors.length > evalErrorsBefore &&
      pageErrors.slice(evalErrorsBefore).some((m) => m.includes('boom-eval')),
      JSON.stringify({ before, afterEval: afterEval.length, pageErrors }));

    // 6. Reporting is not one-shot: a reload throws again and the
    // handler fires again.
    await page.goto(fixtureUrl, { timeout: 30_000 });
    const c2 = await callsWhen(6);
    check('second-throw-calls-handler-again',
      c2.filter((e) => e.kind === 'handler').length === 3 &&
      c2[0].kind === 'handler' && c2[0].m.includes('boom-1'),
      JSON.stringify(c2));

    // 7. Returning true from window.onerror cancels the event: a
    // later-registered listener reads defaultPrevented === true.
    await page.goto(`${fixtureUrl}return-true`, { timeout: 30_000 });
    const c3 = await callsWhen(2);
    check('return-true-cancels',
      JSON.stringify(c3) === JSON.stringify(['handler', 'listener-prevented']),
      JSON.stringify(c3));

    console.log(JSON.stringify({ ok: results.every((r) => r.ok), passed: results.filter((r) => r.ok).length, failed: results.filter((r) => !r.ok) }));
    if (!results.every((r) => r.ok)) code = 1;
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[window-onerror-bidi] ERROR ${e?.message ?? e}`);
  code = 1;
} finally {
  server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
