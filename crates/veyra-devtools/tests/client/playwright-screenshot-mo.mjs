// Gate 2 (CONDITIONAL, M23): Playwright over CDP —
// connectOverCDP -> newPage -> goto(local fixture) ->
// page.screenshot() -> assert PNG magic + non-trivial length.
//
// Before M23 this failed because Playwright's InjectedScript
// constructs `new MutationObserver(...)` at startup and Veyra
// did not implement it. GREEN here means M23 unblocks that
// path. RED is acceptable ONLY if the error names the NEXT
// clearly-missing API (e.g. `Page.getLayoutMetrics`): in that
// case the error is recorded as the next gap in
// BIDI_EVALUATION.md §9 / DEVTOOLS_EVALUATION.md /
// JS_EVALUATION.md §8, and M23 is still DONE (the observer
// itself is proven by Gate 1 + the Rust tests). NEVER present
// a red gate as passing, and NEVER expand M23 to chase the
// next API.
//
// Usage: node playwright-screenshot-mo.mjs
// Exit code 0 = the whole flow passed. Note: Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down (the server
// is not owned by the client); the script kills the server
// child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><title>Veyra MO Fixture</title>' +
  '<body style="margin:0"><div style="width:800px;height:600px;background:#5B8CFF">' +
  '<div style="width:100px;height:100px;background:#FF4136"></div>' +
  '</div></body>';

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
    () => reject(new Error(`server did not print its port in 10s; stdout=${serverOut} stderr=${serverErr}`)),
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

const fail = (step, message) => {
  console.error(`FAIL ${step}: ${message}\nserver stdout: ${serverOut}\nserver stderr: ${serverErr}`);
  server.kill('SIGTERM');
  fixture.close();
  process.exit(1);
};

try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, {
    timeout: 10_000,
  });
  const context = browser.contexts()[0] ?? (await browser.newContext());
  const page = await context.newPage();
  await page.goto(fixtureUrl, { timeout: 10_000 });
  const title = await page.evaluate('document.title');
  if (title !== 'Veyra MO Fixture') {
    fail('evaluate title', `expected "Veyra MO Fixture", got ${JSON.stringify(title)}`);
  }
  const shot = await page.screenshot({ timeout: 10_000 });
  const pngMagic = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  if (!Buffer.from(shot.subarray(0, 8)).equals(pngMagic)) {
    fail('screenshot magic', 'screenshot is not a PNG (bad magic bytes)');
  }
  if (shot.length < 1000) fail('screenshot length', `screenshot is suspiciously short: ${shot.length} bytes`);
  console.error(`[playwright-screenshot-mo] screenshot ${shot.length} bytes, PNG magic OK`);
  await browser.close();
  console.log(JSON.stringify({ ok: true, screenshotBytes: shot.length, title }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
