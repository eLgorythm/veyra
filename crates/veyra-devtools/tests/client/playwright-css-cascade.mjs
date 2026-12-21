// Gate (testgaps T-03, CDP): CSS cascade + inheritance via
// `getComputedStyle` — author `<style>` rules apply.
// The element-style gate (puppeteer-element-style-bidi.mjs)
// asserts only the INLINE `style` proxy and `getComputedStyle`
// reflecting INLINE writes; no gate asserted a `<style>` rule
// applying. `getComputedStyle` exists (`veyra-js/src/runtime.rs`,
// M37). Computed colors serialize as lowercase hex (proven by
// the network gates: red -> '#ff0000', blue -> '#0000ff';
// green is '#008000').
//
// Assertions: specificity (ID > class > element); `!important`
// beats a normal rule; an inherited property (color) flows
// parent -> child; an inline `style` attribute beats a
// stylesheet rule; a bare element rule applies.
//
// Usage: node playwright-css-cascade.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra CSS Cascade Fixture</title>' +
  '<style>' +
  '#a { color: red; }' +
  '.b { color: blue; }' +
  'div { color: green; }' +
  '.imp { color: blue !important; }' +
  '#c { color: red; }' +
  '#p { color: red; }' +
  '</style></head>' +
  '<body style="margin:0">' +
  '<div id="a" class="b">a</div>' +
  '<div id="c" class="imp">c</div>' +
  '<div id="p"><span id="kid">kid</span></div>' +
  '<div id="d" class="b" style="color: red">d</div>' +
  '<div id="e">e</div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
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
  console.error(`[playwright-css-cascade] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    const color = (id) =>
      page.evaluate(
        (i) => getComputedStyle(document.getElementById(i)).getPropertyValue('color'),
        id,
      );

    eq(await color('a'), '#ff0000', '1 specificity: ID beats class and element');
    eq(await color('c'), '#0000ff', '2 !important beats the ID rule');
    eq(await color('kid'), '#ff0000', '3 inheritance: color flows parent to child');
    eq(await color('d'), '#ff0000', '4 inline style beats the stylesheet rule');
    eq(await color('e'), '#008000', '5 bare element rule applies');
    passed = 5;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-css-cascade] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
