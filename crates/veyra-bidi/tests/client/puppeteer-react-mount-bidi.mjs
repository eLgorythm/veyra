// Gate 1 (M100): Puppeteer over BiDi — the permanent mount
// gate for the M95 H1 / M99 stall. The same assertions as
// Gate 1 (cdp-react-mount.mjs), driven over BiDi. The real
// React TodoMVC bundle MUST mount: `ROOT-HTML-LEN > 0`,
// lanes clear, `H1: 1`, zero driver-visible errors.
//
// The mount is the whole proof: before M100 the bundle's
// Router threw on `window.location.hash` during its first
// render, React recovered to an empty root, and nothing ever
// mounted. Any `pageerror` (an uncaught exception surfacing
// via BiDi `log.entryAdded`, M96) fails the gate.
//
// M101: an `Element.prototype.attachEvent` counter (installed
// by the fixture shell's inline script before the bundle
// loads — NOT `evaluateOnNewDocument`: Puppeteer maps that to
// `script.addPreloadScript` with `contexts`, which Veyra
// rejects, the M96 §2.8 gap) proves React took the modern
// input-tracking path — `"oninput" in document` is now true,
// so the IE fallback must never be called, even after a
// focusin into the autoFocused input.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-react-mount-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');
const bundleBytes = fs.readFileSync(
  path.resolve(scriptDir, 'fixtures', 'react-todomvc.bundle.js'),
);

const shellHtml =
  '<!doctype html><html><head><title>TodoMVC</title></head>' +
  '<body><section class="todoapp" id="root"></section>' +
  // M101: the `attachEvent` counter wrap lives in an inline
  // script BEFORE the bundle script tag — it must be installed
  // before the bundle loads. (NOT `evaluateOnNewDocument`:
  // Puppeteer maps that to `script.addPreloadScript` WITH a
  // `contexts` argument, and Veyra rejects it — "preload
  // scripts are global in Veyra (no per-context scoping)",
  // the M96 §2.8 gap. The inline shell script installs the
  // same wrap with no driver feature involved.)
  '<script>' +
  'window.__attachEventCalls = 0;' +
  'window.__attachEventWrapped = typeof Element !== "undefined" && Element.prototype && typeof Element.prototype.attachEvent === "function";' +
  'if (window.__attachEventWrapped) { const orig = Element.prototype.attachEvent; Element.prototype.attachEvent = function (type, listener) { window.__attachEventCalls++; return orig.apply(this, arguments); }; }' +
  '</script>' +
  '<script src="/app.bundle.js"></script></body></html>';

const fixture = http.createServer((req, res) => {
  if (req.url === '/app.bundle.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(bundleBytes);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(shellHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-react-mount-bidi] ${step} OK`);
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

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);
    // M101: the `attachEvent` counter wrap is installed by the
    // fixture shell's inline script (before the bundle) — see
    // the `shellHtml` comment. No `evaluateOnNewDocument`
    // here: Puppeteer maps it to `script.addPreloadScript`
    // with `contexts`, which Veyra rejects (M96 §2.8 gap).
    const pageErrors = [];
    page.on('pageerror', (e) => pageErrors.push(String(e)));
    await page.goto(`${base}/`, { timeout: 30_000 });
    // Wait for the mount: h1 "todos" appears when React commits.
    const deadline = Date.now() + 15_000;
    let h1 = null;
    for (;;) {
      h1 = await page.evaluate(() => document.querySelector('h1')?.textContent ?? null);
      if (h1 === 'todos') break;
      if (Date.now() > deadline) {
        fail('mount', `timed out waiting for h1 "todos", last=${JSON.stringify(h1)}`);
      }
      await new Promise((r) => setTimeout(r, 150));
    }
    console.error('[puppeteer-react-mount-bidi] mount (h1 todos) OK');
    eq(await page.evaluate(() => document.querySelectorAll('h1').length), 1, 'H1: 1');
    const rootLen = await page.evaluate(
      () => document.getElementById('root').innerHTML.length,
    );
    if (!(rootLen > 0)) fail('root-html', `ROOT-HTML-LEN = ${rootLen}, expected > 0`);
    console.error(`[puppeteer-react-mount-bidi] ROOT-HTML-LEN ${rootLen} OK`);
    eq(
      await page.evaluate(() => document.querySelector('.todoapp') !== null),
      true,
      'todoapp present',
    );
    // Lanes clear: the CURRENT HostRoot fiber has no pending
    // lanes and a mounted child. The `__reactContainer` key
    // holds the CREATION-time fiber (lanes 32, no child — always,
    // mounted or stalled; the M99 probe read this same key, so
    // its fiber reading was non-discriminating and the DOM was
    // the real evidence). After the first commit, `root.current`
    // is the fiber's ALTERNATE — React's own
    // getClosestInstanceFromNode checks both.
    const fiber = await page.evaluate(() => {
      const root = document.getElementById('root');
      const key = Object.keys(root).find((k) => k.indexOf('__reactContainer') === 0);
      if (!key) return null;
      const f = root[key];
      const current = f.alternate || f;
      return { lanes: current.lanes, hasChild: !!current.child };
    });
    // Compare fields separately, NOT via JSON.stringify:
    // BiDi serializes object keys in a different order than
    // CDP (`{"hasChild":true,"lanes":0}` vs
    // `{"lanes":0,"hasChild":true}`), and a string comparison
    // is order-sensitive — the M100 BiDi mount gate failed
    // ONLY on key order.
    if (!fiber || fiber.lanes !== 0 || fiber.hasChild !== true) {
      fail(
        'lanes clear + child mounted',
        `expected lanes 0 + child, got ${JSON.stringify(fiber)}`,
      );
    }
    console.error('[puppeteer-react-mount-bidi] lanes clear + child mounted OK');
    eq(pageErrors.length, 0, `zero driver-visible errors (got ${JSON.stringify(pageErrors)})`);
    // M101 modern-path proof: the autoFocused input already
    // fired a focusin during the mount commit (the M100
    // failure mode); force one more after mount (blur, then
    // driver focus) and assert the counter stayed 0.
    eq(
      await page.evaluate(() => window.__attachEventWrapped),
      true,
      'attachEvent wrap installed',
    );
    await page.evaluate(() => document.querySelector('.new-todo').blur());
    await page.focus('.new-todo');
    await new Promise((r) => setTimeout(r, 500));
    eq(
      await page.evaluate(() => window.__attachEventCalls),
      0,
      'attachEvent never called (React modern path)',
    );
    console.error('[puppeteer-react-mount-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-react-mount-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
