// Fase 3 integration test (playwright-core, REAL client).
//
// The SOLE Fase 3 client gate (El's decision 2026-11-08 03:33 WIB:
// puppeteer-core was removed as a test target; Playwright is
// dominant). Flow: connectOverCDP -> newPage -> goto(local
// fixture) -> evaluate('1+1') === 2 and
// evaluate('document.title') === fixture title.
//
// NO screenshot step, and that is deliberate, not an
// omission: Playwright's `page.screenshot()` first creates
// its InjectedScript in the page, whose constructor calls
// `new MutationObserver(...)` — and Veyra does not implement
// `MutationObserver` (M7 rule: an unimplemented Web API stays
// absent, never faked). Implementing it for real needs DOM
// mutation records plumbed through every mutation site — a
// follow-up Web-API milestone, not a CDP gap. Screenshot IS
// verified end-to-end by the Rust test
// `screenshot_content_via_raw_cdp` in tests/integration.rs
// (direct `Page.captureScreenshot` over a raw WebSocket, PNG
// decoded and pixel-checked — no InjectedScript needed).
// (Playwright's screenshot would additionally need
// `Page.getLayoutMetrics`, also unimplemented — recorded in
// DEVTOOLS_EVALUATION.md.)
//
// Usage: node playwright-test.mjs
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
  '<!doctype html><title>Veyra CDP Fixture</title>' +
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
  const sum = await page.evaluate('1+1');
  if (sum !== 2) fail('evaluate 1+1', `expected 2, got ${JSON.stringify(sum)}`);
  const title = await page.evaluate('document.title');
  if (title !== 'Veyra CDP Fixture') {
    fail('evaluate title', `expected "Veyra CDP Fixture", got ${JSON.stringify(title)}`);
  }
  await browser.close();
  console.log(JSON.stringify({ ok: true, evaluate: sum, title }));
  server.kill('SIGTERM');
  fixture.close();
  process.exit(0);
} catch (error) {
  fail('flow', String(error?.message ?? error));
}
