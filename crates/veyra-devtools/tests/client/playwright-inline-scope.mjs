// Gate 1 (M109): Playwright over CDP — inline-handler scope
// chain Tier 2 (element → form owner → document → global,
// WHATWG HTML §8.1.8.1 step 9, captured at COMPILE time — the
// spec's static model). The same six assertions as Gate 1
// (puppeteer-inline-scope-bidi.mjs), driven over CDP:
//   (1) element layer: a button's `onclick` reads its own `id`;
//   (2) form layer: an `<input>` inside a form reads the
//       form's `method`;
//   (3) document layer: a `<div>` reads `readyState`;
//   (4) precedence: a button's `title` beats the document
//       title beats a global `var title`;
//   (5) no form layer for a `<div>` inside a form;
//   (6) static scope after a move: the input compiled inside
//       form A (`method="post"`), moved into form B
//       (`method="get"`), still reads "post".
//
// Usage: node playwright-inline-scope.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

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
  console.error(`[playwright-inline-scope] ${step} OK`);
};
const seen = async (page) => page.evaluate(() => window.__seen);
const resetSeen = async (page) => page.evaluate(() => { window.__seen = undefined; });

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // (1) Element layer: the button reads its own `id`.
    await resetSeen(page);
    await page.click('#el');
    eq(await seen(page), 'el', '1 element layer reads own id');

    // (2) Form layer: the input reads the form's `method`.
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

    console.error('[playwright-inline-scope] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-inline-scope] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
