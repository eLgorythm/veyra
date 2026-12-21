// Gate 1 (M111): Playwright over CDP — the main realm is untouched
// by the sandbox split, and CDP still sees exactly the main realm.
//
// DEVIATION from the plan's §4.2 (recorded in
// `docs/SANDBOX_RUNTIMES_EVALUATION.md` §2): the plan's
// cross-driver form — "after a BiDi sandbox sets
// `window.__iso = 1`, a CDP `Runtime.evaluate` reads it as
// `undefined`" — needs ONE engine serving both CDP and BiDi.
// `veyra devtools` and `veyra bidi` are separate processes with
// separate engines (no combined server exists), so a BiDi
// sandbox set on one engine can never be read from the other.
// This gate therefore pins the CDP-side contract instead: CDP
// `Runtime.evaluate` (which passes `None` for the realm) reads
// and writes ONLY the main realm, exactly as before M111. The
// shared-DOM proof (a sandbox title mutation visible from the
// main realm) is carried by the Puppeteer gate (§4.1 assertion
// 3) and the engine tests (`sandbox_realms.rs` test 1) — both
// run against the same engine as their sandbox.
//
// Assertions (5):
//   (1) CDP evaluate sets a main-realm global and reads it back.
//   (2) CDP evaluate reads `window.__iso` as `undefined` — no
//       sandbox global leaks into the CDP main realm.
//   (3) CDP evaluate reads `document.title` (the fixture title).
//   (4) CDP evaluate mutates `document.title` and reads the
//       mutation back (main-realm DOM mutation works).
//   (5) The main-realm global from (1) persists across evaluates.
//
// The server is spawned here (debug `veyra devtools --port 0`)
// and killed in `finally`.
//
// Usage: node playwright-sandbox-realms.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Sandbox Fixture</title></head>' +
  '<body style="margin:0"><div id="x">x</div></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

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
  console.error(`[playwright-sandbox-realms] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(fixtureUrl, { timeout: 30_000 });

    // (1) CDP evaluate sets a main-realm global and reads it back.
    await page.evaluate(() => {
      window.__cdp = 1;
    });
    eq(await page.evaluate(() => window.__cdp), 1, '(1) CDP main-realm global round-trips');

    // (2) No sandbox global leaks into the CDP main realm.
    eq(await page.evaluate(() => window.__iso), undefined, '(2) CDP reads window.__iso as undefined');

    // (3) CDP evaluate reads document.title.
    eq(await page.evaluate(() => document.title), 'Veyra Sandbox Fixture', '(3) CDP reads fixture title');

    // (4) CDP evaluate mutates document.title and reads it back.
    await page.evaluate(() => {
      document.title = 'from-cdp';
    });
    eq(await page.evaluate(() => document.title), 'from-cdp', '(4) CDP title mutation round-trips');

    // (5) The main-realm global from (1) persists across evaluates.
    eq(await page.evaluate(() => window.__cdp), 1, '(5) CDP main-realm global persists');
  } finally {
    await browser.close();
  }
  console.log(JSON.stringify({ ok: true }));
} catch (err) {
  console.error(`[playwright-sandbox-realms] FAILED: ${err.message}`);
  code = 1;
} finally {
  server.kill('SIGKILL');
  fixture.close();
}
process.exit(code);
