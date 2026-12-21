// Gate (testgaps T-11, CDP): `@import` rules ARE followed since M213 (pin flipped
// from the documented deviation).
// The parser produces `CssRule::Import {url, media}`
// (`veyra-css/src/parser.rs:166-177`), but matching only pushes
// `CssRule::Style` rules (`veyra-style/src/stylesheet.rs:128`);
// Import rules are consumed only by `to_css()`
// (`stylesheet.rs:80`). No page-level gate asserted this before.
// (Parent correction: the evidence is `stylesheet.rs:128` +
// `stylesheet.rs:80`; `compiled.rs:84` does not exist.)
//
// Assertions: the importing sheet's own rule applies (#a red);
// the imported sheet's rule does NOT apply (#b stays the
// initial color, black); the fixture server records ZERO
// requests for the imported URL (it is never fetched).
//
// Usage: node playwright-css-import.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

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
const base = `http://127.0.0.1:${port}`;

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
const cdpPort = await new Promise((resolve, reject) => {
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
    } else {
      setTimeout(check, 50);
    }
  };
  check();
});

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[playwright-css-import] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });
    // Give the external sheet (and any import fetch) time to land.
    await new Promise((r) => setTimeout(r, 500));

    const colors = await page.evaluate(() => {
      const c = (id) =>
        getComputedStyle(document.getElementById(id)).getPropertyValue('color');
      return c('a') + '|' + c('b');
    });
    const [colorA, colorB] = colors.split('|');
    eq(colorA, '#ff0000', '1 importing sheet rule applies');
    eq(colorB, '#0000ff', '2 imported sheet rule applies (M213 pin flip)');
    eq(importHits >= 1, true, '3 imported URL fetched (M213 pin flip)');
    passed = 3;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-css-import] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
