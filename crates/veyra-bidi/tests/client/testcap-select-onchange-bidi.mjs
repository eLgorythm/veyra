// Capability gate (TEST_CAPABILITY_PLAN §3.5 item 9): the Puppeteer flow
// the M111 runtime split broke and then fixed — `page.select` + inline
// `onchange`, `waitForSelector` (mutation + interval polling), and a second
// navigation.
//
// Puppeteer drives everything over BiDi (no raw client needed here).
//
// Assertions (9):
//   (1a) `page.select('#s', 'b')` returns `['b']`.
//   (1b) The select value is 'b'.
//   (1c) Inline `onchange` fired (`window.__changed === 'b'`).
//   (2) `waitForSelector('#late-p')` resolves when the element is inserted
//       by a 300 ms setTimeout (mutation path).
//   (3) `waitForSelector('#hid', { visible: true })` resolves when a
//       `display:none` element is shown by a 300 ms setTimeout
//       (interval-polling path).
//   (4a) After a SECOND navigation to the same fixture, `window.__changed`
//        is undefined (fresh realm).
//   (4b) `page.select` returns `['c']` after the second nav.
//   (4c) Inline `onchange` fired with 'c' after the second nav.
//   (5) `waitForSelector` still works on the second page (fresh realm).
//
// All assertions run even if an earlier one fails; the script exits 1 if
// any failed (summary JSON on stdout, per-assertion lines on stderr).
// Two pages served from one local HTTP fixture server; the server is spawned
// here (debug `veyra bidi --port 0`) and killed in `finally`.
// Usage: node testcap-select-onchange-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = one or more failed.

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Select Fixture</title></head>' +
  '<body style="margin:0">' +
  '<select id="s" onchange="window.__changed = this.value">' +
  '<option value="a">A</option><option value="b">B</option><option value="c">C</option>' +
  '</select>' +
  '<div id="late"></div>' +
  '<p id="hid" style="display:none">hidden</p>' +
  '<script>' +
  'setTimeout(() => {' +
  '  const p = document.createElement("p"); p.id = "late-p"; p.textContent = "late";' +
  '  document.querySelector("#late").appendChild(p);' +
  '  document.querySelector("#hid").style.display = "block";' +
  '}, 300);' +
  '</script>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const page1 = `http://127.0.0.1:${port}/page1`;
const page2 = `http://127.0.0.1:${port}/page2`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[testcap-select-onchange-bidi] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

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
  console.error(`[testcap-select-onchange-bidi] server at ${wsUrl}`);

  const browser = await puppeteer.connect({
    browserWSEndpoint: wsUrl,
    protocol: 'webDriverBiDi',
  });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(30_000);

    // --- First page ---
    await page.goto(page1, { timeout: 30_000 });

    // (1) page.select + inline onchange.
    let selected = null;
    try {
      selected = await page.select('#s', 'b');
      check('(1a) page.select returned [b]', JSON.stringify(selected) === JSON.stringify(['b']), JSON.stringify(selected));
    } catch (e) {
      check('(1a) page.select returned [b]', false, e.message);
    }
    check('(1b) select value is b',
      (await page.evaluate(() => document.querySelector('#s').value)) === 'b',
      await page.evaluate(() => document.querySelector('#s').value));
    check('(1c) inline onchange fired with b',
      (await page.evaluate(() => window.__changed)) === 'b',
      await page.evaluate(() => window.__changed));

    // (2) waitForSelector — mutation path (element inserted at ~300 ms).
    try {
      const late = await page.waitForSelector('#late-p', { timeout: 10_000 });
      check('(2) waitForSelector resolved late element',
        (await page.evaluate((el) => el.textContent, late)) === 'late',
        await page.evaluate((el) => el.textContent, late));
    } catch (e) {
      check('(2) waitForSelector resolved late element', false, e.message);
    }

    // (3) waitForSelector — interval-polling path (visibility change).
    try {
      const hid = await page.waitForSelector('#hid', { visible: true, timeout: 10_000 });
      check('(3) waitForSelector visible resolved hidden element',
        (await page.evaluate((el) => el.textContent, hid)) === 'hidden',
        await page.evaluate((el) => el.textContent, hid));
    } catch (e) {
      check('(3) waitForSelector visible resolved hidden element', false, e.message);
    }

    // --- Second navigation (fresh realm; the M111 breakage showed here) ---
    await page.goto(page2, { timeout: 30_000 });
    check('(4a) __changed is undefined on fresh page',
      (await page.evaluate(() => window.__changed)) === undefined,
      await page.evaluate(() => window.__changed));

    // (4) page.select + inline onchange still work after the second nav.
    let selected2 = null;
    try {
      selected2 = await page.select('#s', 'c');
      check('(4b) page.select returned [c] after second nav', JSON.stringify(selected2) === JSON.stringify(['c']), JSON.stringify(selected2));
    } catch (e) {
      check('(4b) page.select returned [c] after second nav', false, e.message);
    }
    check('(4c) inline onchange fired with c after second nav',
      (await page.evaluate(() => window.__changed)) === 'c',
      await page.evaluate(() => window.__changed));

    // (5) waitForSelector still works on the second page.
    try {
      const late2 = await page.waitForSelector('#late-p', { timeout: 10_000 });
      check('(5) waitForSelector resolved after second nav',
        (await page.evaluate((el) => el.textContent, late2)) === 'late',
        await page.evaluate((el) => el.textContent, late2));
    } catch (e) {
      check('(5) waitForSelector resolved after second nav', false, e.message);
    }

    await browser.close();
  } finally {
    try { await browser.close(); } catch { /* already closed */ }
    server.kill('SIGKILL');
    fixture.close();
  }
} catch (err) {
  console.error(`[testcap-select-onchange-bidi] HARNESS ERROR: ${err.message}`);
  check('(harness) script completed without harness error', false, err.message);
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }));
process.exit(failed.length === 0 ? 0 : 1);
