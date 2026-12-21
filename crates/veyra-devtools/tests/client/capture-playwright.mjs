// F0c handshake capture (playwright-core).
//
// Drives the REAL playwright-core client (`connectOverCDP`) against
// the log-only stub server (`veyra devtools` before Fases 1-2,
// which answers -32601 to every method). Every CDP method the
// client sends is logged by the server to stderr; this script
// only reports how far the high-level flow got. Each step is
// isolated in try/catch so one failure does not hide the methods
// of the later steps.
//
// Usage: node capture-playwright.mjs <devtools-port>

import http from 'node:http';
import { chromium } from 'playwright-core';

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

const browser = await step('connectOverCDP', () =>
  chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 5000 }),
);
if (browser) {
  const context = browser.contexts()[0] ?? (await step('newContext', () => browser.newContext()));
  if (context) {
    const page = await step('newPage', () => context.newPage());
    if (page) {
      await step('goto', () => page.goto(fixtureUrl, { timeout: 5000 }));
      await step('evaluate 1+1', () => page.evaluate('1+1'));
      await step('evaluate title', () => page.evaluate('document.title'));
    }
  }
  await step('close', () => browser.close());
}
fixture.close();
process.exit(0);
