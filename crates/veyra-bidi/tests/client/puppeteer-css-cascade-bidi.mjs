// Gate (testgaps T-03, BiDi): CSS cascade + inheritance via
// `getComputedStyle` — author `<style>` rules apply.
// The BiDi twin of playwright-css-cascade.mjs; same assertions,
// driven over WebDriver BiDi. See that file for the evidence.
//
// Usage: node puppeteer-css-cascade-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-css-cascade-bidi] ${step} OK`);
      passed += 1;
    };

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

    console.log(JSON.stringify({ ok: true, passed }));
    console.error('[puppeteer-css-cascade-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-css-cascade-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
