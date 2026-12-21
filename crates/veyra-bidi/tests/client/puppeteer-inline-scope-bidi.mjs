// Gate 1 (M109): Puppeteer over BiDi — inline-handler scope
// chain Tier 2 (element → form owner → document → global,
// WHATWG HTML §8.1.8.1 step 9, captured at COMPILE time — the
// spec's static model).
//
// Assertions (all on ONE page load, one fixture — no reloads,
// no `waitForSelector`: the M105 BiDi isolated-realm gap means
// `waitForSelector` fails after a second navigation, and a
// second-nav `page.click` would hit the same dead realm):
//   (1) element layer: a button's `onclick` reads its own `id`;
//   (2) form layer: an `<input>` inside a form reads the
//       form's `method` (the input has no `method` property);
//   (3) document layer: a `<div>` reads `readyState` (no
//       element has `readyState`, no global does);
//   (4) precedence: a button's `title` beats the document
//       title beats a global `var title`;
//   (5) no form layer for a `<div>` inside a form (a div is
//       not a listed element, so it has no form owner);
//   (6) static scope after a move: the input compiled inside
//       form A (`method="post"`), moved into form B
//       (`method="get"`) via `appendChild`, still reads "post"
//       — the form owner captured at compile time.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-inline-scope-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Doc Title</title>' +
  '</head><body style="margin:0">' +
  '<button id="el" style="display:block;width:120px;height:40px" onclick="window.__seen = id">el</button>' +
  '<form id="formA" method="post"><input id="inp" type="text" style="width:120px;height:30px" onclick="window.__seen = method"></form>' +
  '<form id="formB" method="get"></form>' +
  '<div id="doc" style="display:block;width:120px;height:40px" onclick="window.__seen = readyState">doc</div>' +
  '<button id="prec" title="btn-title" style="display:block;width:120px;height:40px" onclick="window.__seen = title">prec</button>' +
  '<form id="formC" method="post"><div id="nodiv" style="display:block;width:120px;height:40px" onclick="window.__seen = method">nodiv</div></form>' +
  '<script>window.__seen = undefined; var title = \'global-title\';</script></body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const base = `http://127.0.0.1:${port}`;

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-inline-scope-bidi] ${step} OK`);
};
const seen = async (page) => page.evaluate(() => window.__seen);
const resetSeen = async (page) => page.evaluate(() => { window.__seen = undefined; });

let code = 0;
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
    await page.goto(`${base}/`, { timeout: 30_000 });

    // (1) Element layer: the button reads its own `id`.
    await resetSeen(page);
    await page.click('#el');
    eq(await seen(page), 'el', '1 element layer reads own id');

    // (2) Form layer: the input reads the form's `method`.
    // `el.click()` avoids the driver hit-test on the input.
    await resetSeen(page);
    await page.evaluate(() => document.getElementById('inp').click());
    eq(await seen(page), 'post', '2 form layer reads form method');

    // (3) Document layer: the div reads `readyState`.
    await resetSeen(page);
    await page.click('#doc');
    eq(await seen(page), 'complete', '3 document layer reads readyState');

    // (4) Precedence: element `title` beats document title
    // beats the global `var title`.
    await resetSeen(page);
    await page.click('#prec');
    eq(await seen(page), 'btn-title', '4 element title beats document and global');

    // (5) No form layer for a `<div>` inside a form.
    await resetSeen(page);
    await page.click('#nodiv');
    eq(await seen(page), undefined, '5 div in a form gets no form layer');

    // (6) Static scope: move the input into form B
    // (`method="get"`); the compiled handler still reads the
    // form owner captured at compile time ("post").
    await page.evaluate(() => {
      document.getElementById('formB').appendChild(document.getElementById('inp'));
    });
    await resetSeen(page);
    await page.evaluate(() => document.getElementById('inp').click());
    eq(await seen(page), 'post', '6 static scope survives the move to form B');

    console.error('[puppeteer-inline-scope-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-inline-scope-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
