// Fase 0 handshake capture (puppeteer-core, WebDriver BiDi).
//
// Drives the REAL puppeteer-core client against the log-only stub
// server (`veyra bidi`, which answers `unknown method` to every
// engine-facing method). Every BiDi method the client sends is
// logged by the server to stderr; this script only reports how
// far the high-level flow got. Each step is isolated in
// try/catch so one step's failure cannot hide the log of the
// next step.
//
// Usage: node capture-puppeteer-bidi.mjs [wsEndpoint]
//   endpoint: pass the tokened ws://127.0.0.1:{port}/session/{token}
//   URL printed by `veyra bidi` (M202 H12; bare root is 403)
// Exit code 0 = the script ran to the end (steps may
// individually fail — that is the point of the capture).

import http from 'node:http';
import puppeteer from 'puppeteer-core';

const endpoint = process.argv[2] || 'ws://127.0.0.1:9333/';

const fixtureHtml =
  '<!doctype html><title>Veyra BiDi Fixture</title>' +
  '<body style="margin:0"><div style="width:800px;height:600px;background:#5B8CFF">' +
  '<div style="width:100px;height:100px;background:#FF4136"></div>' +
  '</div></body>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const fixtureUrl = `http://127.0.0.1:${fixture.address().port}/`;
console.log(`[capture] fixture at ${fixtureUrl}`);
console.log(`[capture] connecting to ${endpoint} (protocol webDriverBiDi)`);

let browser;
try {
  browser = await puppeteer.connect({
    browserWSEndpoint: endpoint,
    protocol: 'webDriverBiDi',
  });
  console.log('[capture] connect: OK');
} catch (err) {
  console.log(`[capture] connect: FAILED: ${err.message}`);
  fixture.close();
  process.exit(0);
}

let page;
try {
  page = await browser.newPage();
  console.log('[capture] newPage: OK');
} catch (err) {
  console.log(`[capture] newPage: FAILED: ${err.message}`);
}

if (page) {
  try {
    await page.goto(fixtureUrl, { timeout: 5000, waitUntil: 'domcontentloaded' });
    console.log('[capture] goto: OK');
  } catch (err) {
    console.log(`[capture] goto: FAILED: ${err.message}`);
  }
  try {
    const value = await Promise.race([
      page.evaluate('1+1'),
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error('evaluate timeout 5000ms')), 5000),
      ),
    ]);
    console.log(`[capture] evaluate 1+1: OK = ${value}`);
  } catch (err) {
    console.log(`[capture] evaluate 1+1: FAILED: ${err.message}`);
  }
  try {
    const title = await Promise.race([
      page.title(),
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error('title timeout 5000ms')), 5000),
      ),
    ]);
    console.log(`[capture] title: OK = ${title}`);
  } catch (err) {
    console.log(`[capture] title: FAILED: ${err.message}`);
  }
  try {
    const shot = await Promise.race([
      page.screenshot({ encoding: 'binary' }),
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error('screenshot timeout 5000ms')), 5000),
      ),
    ]);
    console.log(`[capture] screenshot: OK, ${shot.length} bytes`);
  } catch (err) {
    console.log(`[capture] screenshot: FAILED: ${err.message}`);
  }
}

try {
  await browser.close();
  console.log('[capture] close: OK');
} catch (err) {
  console.log(`[capture] close: FAILED: ${err.message}`);
}
fixture.close();
console.log('[capture] done');
