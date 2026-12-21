// Gate 1 (M108): Puppeteer over BiDi — `page.evaluateOnNewDocument`
// finally works. M96 §2.8 recorded the limitation: Puppeteer ALWAYS
// sends `contexts: [contextId]` with `script.addPreloadScript`, and
// Veyra rejected any `contexts` with `unsupported operation`, so
// `evaluateOnNewDocument` could never succeed. M108 adds per-context
// scoping (A) plus the BiDi evaluate-then-call contract (B):
// Puppeteer sends a NON-invoked arrow function `() => {...}` and
// Veyra now evaluates it and, if the completion value is callable,
// invokes it. (Puppeteer's `evaluationExpression` wraps the given
// function as `() => {<source>}`; args are inlined into the
// expression, so no BiDi `arguments` are sent.)
//
// Assertions (7):
//   (1) A gets 42 — `evaluateOnNewDocument(() => { window.__a = 42; })`
//       on page A, then goto → `window.__a === 42`.
//   (2) No leak to B — a second page B, goto → `window.__a` undefined.
//   (3) Removal — `removeScriptToEvaluateOnNewDocument` on A, goto →
//       `window.__a` undefined.
//   (4) Persistence across loads — BEFORE the removal in (3), per
//       the plan: a second goto of A still sees 42.
//   (5) Args — `evaluateOnNewDocument((x) => { window.__arg = x; }, 7)`
//       on A, goto → `window.__arg === 7`.
//   (6) B gets its own value — `evaluateOnNewDocument` on B with
//       `window.__b = 99`, goto B → 99; goto A → `window.__b`
//       undefined (and `window.__a` still 42).
//   (7) Throwing script — `evaluateOnNewDocument(() => { throw new
//       Error('preload-boom'); })` on A, goto → exactly ONE `pageerror`
//       carrying 'preload-boom' (Puppeteer's surface for BiDi
//       `log.entryAdded` type "javascript"; M96 proved the mapping).
//
// The server is spawned here (debug `veyra bidi --port 0`; the ws URL
// is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-preload-contexts-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Preload Fixture</title></head>' +
  '<body style="margin:0"><div id="t">ok</div></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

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

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const pageA = await browser.newPage();
    pageA.setDefaultTimeout(30_000);
    const pageErrors = [];
    pageA.on('pageerror', (e) => {
      pageErrors.push(e?.message ?? String(e));
    });
    const withMsg = (needle) => pageErrors.filter((m) => m.includes(needle));

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-preload-contexts-bidi] ${step} OK`);
    };

    // (1) A gets 42.
    const a1 = await pageA.evaluateOnNewDocument(() => {
      window.__a = 42;
    });
    await pageA.goto(`${base}/`, { timeout: 30_000 });
    eq(await pageA.evaluate(() => window.__a), 42, '(1) A gets 42');

    // (2) No leak to B.
    const pageB = await browser.newPage();
    pageB.setDefaultTimeout(30_000);
    await pageB.goto(`${base}/`, { timeout: 30_000 });
    eq(
      await pageB.evaluate(() => typeof window.__a),
      'undefined',
      '(2) no leak to B',
    );

    // (4) Persistence across loads — before the removal in (3),
    // per the plan: a second goto of A still sees 42.
    await pageA.goto(`${base}/`, { timeout: 30_000 });
    eq(await pageA.evaluate(() => window.__a), 42, '(4) persists across loads');

    // (3) Removal stops it on A.
    await pageA.removeScriptToEvaluateOnNewDocument(a1.identifier);
    await pageA.goto(`${base}/`, { timeout: 30_000 });
    eq(
      await pageA.evaluate(() => typeof window.__a),
      'undefined',
      '(3) removal stops it',
    );

    // (5) Args are inlined by Puppeteer and reach the function.
    // Re-register the 42 script first (it was removed in (3)).
    const a2 = await pageA.evaluateOnNewDocument(() => {
      window.__a = 42;
    });
    await pageA.evaluateOnNewDocument((x) => {
      window.__arg = x;
    }, 7);
    await pageA.goto(`${base}/`, { timeout: 30_000 });
    eq(await pageA.evaluate(() => window.__arg), 7, '(5) args reach the script');
    // A2 still runs alongside it.
    eq(await pageA.evaluate(() => window.__a), 42, '(5b) A still gets 42');

    // (6) B gets its own value; it does not leak back to A.
    await pageB.evaluateOnNewDocument(() => {
      window.__b = 99;
    });
    await pageB.goto(`${base}/`, { timeout: 30_000 });
    eq(await pageB.evaluate(() => window.__b), 99, '(6a) B gets its own value');
    await pageA.goto(`${base}/`, { timeout: 30_000 });
    eq(
      await pageA.evaluate(() => typeof window.__b),
      'undefined',
      '(6b) B script does not leak to A',
    );
    eq(await pageA.evaluate(() => window.__a), 42, '(6c) A keeps its own value');

    // (7) A throwing preload script surfaces exactly once.
    const boom = await pageA.evaluateOnNewDocument(() => {
      throw new Error('preload-boom');
    });
    const before = withMsg('preload-boom').length;
    await pageA.goto(`${base}/`, { timeout: 30_000 });
    await sleep(300);
    eq(withMsg('preload-boom').length - before, 1, '(7) one pageerror for the throwing preload');
    await pageA.removeScriptToEvaluateOnNewDocument(boom.identifier);
    await pageA.removeScriptToEvaluateOnNewDocument(a2.identifier);
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-preload-contexts-bidi] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
