// Gate (testgaps T-09, BiDi): `position: sticky` is accepted as a
// computed value but behaves as `relative` (documented
// deviation).
// The BiDi twin of playwright-position-sticky.mjs; same
// assertions, driven over WebDriver BiDi. See that file for the
// evidence.
//
// Usage: node puppeteer-position-sticky-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra position: sticky Fixture</title>' +
  '<style>' +
  '#sticky { position: sticky; top: 0; height: 50px; margin-top: 200px; background: red; }' +
  '#twin { position: relative; height: 50px; margin-top: 200px; background: blue; }' +
  '</style></head>' +
  '<body style="margin:0;height:2000px">' +
  '<div id="sticky">sticky</div>' +
  '<div id="twin">twin</div>' +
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
      console.error(`[puppeteer-position-sticky-bidi] ${step} OK`);
      passed += 1;
    };

    eq(
      await page.evaluate(
        () => getComputedStyle(document.getElementById('sticky')).getPropertyValue('position'),
      ),
      'sticky',
      '1 computed position is sticky',
    );

    const before = await page.evaluate(() => {
      const s = document.getElementById('sticky').getBoundingClientRect();
      const t = document.getElementById('twin').getBoundingClientRect();
      return `${s.top}|${t.top}|${s.height}|${t.height}`;
    });
    eq(before, '200|450|50|50', '2 before scroll: sticky rect matches twin layout');

    await page.evaluate(() => window.scrollTo(0, 500));
    const after = await page.evaluate(() => {
      const s = document.getElementById('sticky').getBoundingClientRect();
      const t = document.getElementById('twin').getBoundingClientRect();
      return `${Math.round(s.top)}|${Math.round(t.top)}`;
    });
    eq(after, '-300|-50', '3 after scroll: sticky moves with the twin (not pinned)');

    console.log(JSON.stringify({ ok: true, passed }));
    console.error('[puppeteer-position-sticky-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-position-sticky-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
