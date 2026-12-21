// Gate (testgaps T-11, BiDi): `@import` rules ARE followed since M213 (pin flipped
// from the documented deviation).
// The BiDi twin of playwright-css-import.mjs; same assertions,
// driven over WebDriver BiDi. See that file for the evidence
// (parent correction: `stylesheet.rs:128` + `stylesheet.rs:80`;
// `compiled.rs:84` does not exist).
//
// Usage: node puppeteer-css-import-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

let importHits = 0;
const mainCss = "@import url('/imported.css'); #a { color: red; }";
const importedCss = '#b { color: blue; }';
const fixtureHtml =
  '<!doctype html><html><head><title>Veyra @import Fixture</title>' +
  '<link rel="stylesheet" href="/main.css">' +
  '</head><body style="margin:0">' +
  '<div id="a">a</div><div id="b">b</div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/main.css') {
    res.writeHead(200, { 'content-type': 'text/css' });
    res.end(mainCss);
    return;
  }
  if (url.pathname === '/imported.css') {
    importHits += 1;
    res.writeHead(200, { 'content-type': 'text/css' });
    res.end(importedCss);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

let code = 0;
let passed = 0;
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
    await page.goto(fixtureUrl, { timeout: 30_000 });
    await new Promise((r) => setTimeout(r, 500));

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-css-import-bidi] ${step} OK`);
      passed += 1;
    };

    const colors = await page.evaluate(() => {
      const c = (id) =>
        getComputedStyle(document.getElementById(id)).getPropertyValue('color');
      return c('a') + '|' + c('b');
    });
    const [colorA, colorB] = colors.split('|');
    eq(colorA, '#ff0000', '1 importing sheet rule applies');
    eq(colorB, '#0000ff', '2 imported sheet rule applies (M213 pin flip)');
    eq(importHits >= 1, true, '3 imported URL fetched (M213 pin flip)');

    console.log(JSON.stringify({ ok: true, passed }));
    console.error('[puppeteer-css-import-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-css-import-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
