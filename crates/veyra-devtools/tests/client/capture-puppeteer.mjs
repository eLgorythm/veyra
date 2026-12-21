// F0c handshake capture (puppeteer-core).
//
// RETAINED FOR REFERENCE ONLY — puppeteer-core was removed as a
// test target by El's decision 2026-11-08 03:33 WIB, so this
// script can no longer run as-is (puppeteer-core is not
// installed). It is kept because its output IS the Fase 0
// evidence: the method log it produced is recorded in
// docs/DEVTOOLS_EVALUATION.md (it proved `Target.setAutoAttach`
// is used by real clients, which put it in M21's scope).
//
// Drives the REAL puppeteer-core client against the log-only stub
// server (`veyra devtools` before Fases 1-2, which answers -32601
// to every method). Every CDP method the client sends is logged
// by the server to stderr; this script only reports how far the
// high-level flow got. Each step is isolated in try/catch so one
// failure does not hide the methods of the later steps.
//
// Usage: node capture-puppeteer.mjs <devtools-port>

import http from 'node:http';
import puppeteer from 'puppeteer-core';

const port = Number(process.argv[2] ?? 9222);

// Tiny fixture server: the goto target. Deterministic, local only.
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end('<!doctype html><title>Veyra CDP Fixture</title><body>hi</body>');
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;

const step = async (name, fn) => {
  try {
    const value = await fn();
    const shown =
      typeof value === 'string' && value.length > 120
        ? `${value.slice(0, 120)}...`
        : JSON.stringify(value);
    console.log(`[ok] ${name}: ${shown}`);
    return value;
  } catch (error) {
    console.log(`[fail] ${name}: ${String(error?.message ?? error).split('\n')[0]}`);
    return null;
  }
};

const browser = await step('connect', () =>
  puppeteer.connect({
    browserURL: `http://127.0.0.1:${port}`,
    protocolTimeout: 5000,
  }),
);
if (browser) {
  const page = await step('newPage', () => browser.newPage());
  if (page) {
    await step('goto', () => page.goto(fixtureUrl, { timeout: 5000 }));
    await step('evaluate 1+1', () => page.evaluate('1+1'));
    await step('evaluate title', () => page.evaluate('document.title'));
    await step('screenshot', async () => {
      const shot = await page.screenshot();
      return `png ${shot.length} bytes`;
    });
  }
  await step('close', () => browser.close());
}
fixture.close();
process.exit(0);
