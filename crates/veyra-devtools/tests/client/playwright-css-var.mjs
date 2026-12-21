// Gate (testgaps T-04, CDP): CSS `var()` + custom properties via
// `getComputedStyle`.
// `var()` resolution exists (`veyra-style/src/computed.rs:201`
// `resolve_var()`, fallback + cycle guard, depth-limited) with
// only `cargo test -p veyra-style` as evidence; zero page-level
// assertions before this gate. `:root` is a real pseudo-class
// (`veyra-css/src/selector.rs:198,529`).
//
// Assertions: `var(--x)` resolves from `:root`; from element
// scope (overriding `:root`); a fallback is used when the
// property is unset; a set value beats its fallback; a reference
// cycle falls back instead of hanging/throwing (the evaluate
// returning at all proves no hang).
//
// Usage: node playwright-css-var.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra CSS var() Fixture</title>' +
  '<style>' +
  ':root { --x: red; }' +
  '#a { color: var(--x); }' +
  '#b { --x: blue; color: var(--x); }' +
  '#c { color: var(--missing, red); }' +
  '#d { --a: var(--b); --b: var(--a); color: var(--a, red); }' +
  '#e { color: var(--x, blue); }' +
  '</style></head>' +
  '<body style="margin:0">' +
  '<div id="a">a</div>' +
  '<div id="b">b</div>' +
  '<div id="c">c</div>' +
  '<div id="d">d</div>' +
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
  console.error(`[playwright-css-var] ${step} OK`);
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

    eq(await color('a'), '#ff0000', '1 var() resolves from :root');
    eq(await color('b'), '#0000ff', '2 element scope overrides :root');
    eq(await color('c'), '#ff0000', '3 fallback used when unset');
    eq(await color('d'), '#ff0000', '4 reference cycle falls back (no hang)');
    eq(await color('e'), '#ff0000', '5 set value beats its fallback');
    passed = 5;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-css-var] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
