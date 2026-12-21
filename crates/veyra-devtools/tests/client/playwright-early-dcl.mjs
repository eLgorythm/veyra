// Gate 2, Playwright half (M44): `goto` with
// `waitUntil: 'domcontentloaded'` on a slow local fixture must resolve
// well before the `load` event. Fixture: HTML + a stylesheet that
// sleeps ~3 s server-side (+ a fast script). Assertions:
//   1. `goto(domcontentloaded)` resolves in < 5_000 ms (the document
//      parsed long before the stylesheet arrives).
//   2. `load` arrives AFTER the DCL goto resolved (ordering:
//      DCL precedes load — the driver never sees load first).
//      NOTE: the gap here is small by construction, NOT ≥ 1 s:
//      `goto` awaits the `Page.navigate` RESPONSE first, and
//      Veyra sends that response only after the whole load
//      (the synchronous engine) — so the goto cannot resolve
//      before the load completes, however early the DCL event
//      arrives. The ≥ 1 s earliness is proven at the wire
//      level instead, by `cdp-early-dcl.mjs` (DCL ~50 ms vs
//      the ~3,000 ms response). Making `goto` itself resolve
//      at DCL would require replying to `Page.navigate` at
//      DCL time — a separate protocol change, flagged as a
//      follow-up in LOAD_LATENCY_EVALUATION.md §9, NOT done
//      here. What this gate proves is the driver-level fix:
//      the goto RESOLVES (before M44's commit ordering it
//      timed out: the early DCL was wiped by
//      `_onClearLifecycle`) and the document is usable
//      right after.
//   3. The page title is readable right after the DCL goto (the DOM
//      is there, even though the load is still pending) — and a
//      `page.evaluate` right after it sees the script's mark (the
//      document is live, not a stale `about:blank`).
//      NOTE: the script must NOT rewrite the title: Veyra runs
//      scripts after all subresources, so an evaluate issued
//      right after the DCL return can only execute after the
//      navigate completes — by then a title-rewriting script
//      would already have run. The script therefore marks the
//      document element instead; the title stays the parsed one.
//
// Usage: node playwright-early-dcl.mjs
// Exit 0 = all assertions passed; exit 1 = failure.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

// M44: `VEYRA_BIN` overrides the binary (default: the debug
// build) so the same gate can check the release build too.
const veyraBin =
  process.env.VEYRA_BIN ??
  new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const SLOW_CSS_MS = 3000;

const fixtureHtml =
  '<!doctype html><title>Veyra Early DCL Fixture</title>' +
  '<head><link rel="stylesheet" href="/slow.css"><script src="/app.js"></script></head>' +
  '<body style="margin:0"><div id="t">EARLY-DCL-MARKER</div></body>';
const fixtureCss = 'body { color: rgb(1, 2, 3); }';
const fixtureJs = "document.documentElement.setAttribute('data-js-ran', '1');";

const fixture = http.createServer((req, res) => {
  if (req.url === '/slow.css') {
    setTimeout(() => {
      res.writeHead(200, { 'content-type': 'text/css' });
      res.end(fixtureCss);
    }, SLOW_CSS_MS);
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

let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const page = await browser.newPage();
  const t0 = Date.now();
  await page.goto(fixtureUrl, { waitUntil: 'domcontentloaded', timeout: 10_000 });
  const dclMs = Date.now() - t0;
  const title = await page.title({ timeout: 10_000 });
  assert(title === 'Veyra Early DCL Fixture', `title readable right after DCL goto: ${title}`);
  const jsRan = await page.evaluate(
    () => document.documentElement.getAttribute('data-js-ran'),
  );
  assert(jsRan === '1', `script mark visible right after DCL goto: ${jsRan}`);
  await page.waitForLoadState('load', { timeout: 10_000 });
  const loadMs = Date.now() - t0;

  assert(dclMs < 5000, `goto(domcontentloaded) resolves fast: ${dclMs}ms`);
  assert(
    loadMs > dclMs,
    `load arrives after the DCL goto: dcl=${dclMs}ms load=${loadMs}ms (slow css ${SLOW_CSS_MS}ms)`,
  );

  console.log(JSON.stringify({ ok: true, dclMs, loadMs, slowCssMs: SLOW_CSS_MS }));
  await browser.close();
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (e) {
  fail(e.message);
}
