// Gate (testgaps T-09, CDP): `position: sticky` is accepted as a
// computed value but behaves as `relative` (documented
// deviation).
// The mapping exists (`veyra-layout/src/build.rs:59-61`: sticky
// is accepted by validation but mapped to `Position::Relative`)
// with only unit tests as evidence; no page-level gate asserted
// it before.
//
// Assertions: computed position is 'sticky'; before scrolling
// the sticky element's rect equals its relative twin's rect;
// after `window.scrollTo(0, 500)` the sticky element scrolls
// away exactly like the twin (rect.y moves with the scroll,
// NOT pinned at 0). The rects are read in an evaluate SEPARATE
// from the scroll (a write-then-read in one evaluate can see
// pre-scroll geometry).
//
// Usage: node playwright-position-sticky.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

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
  console.error(`[playwright-position-sticky] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // 1. Computed position is 'sticky'.
    eq(
      await page.evaluate(
        () => getComputedStyle(document.getElementById('sticky')).getPropertyValue('position'),
      ),
      'sticky',
      '1 computed position is sticky',
    );

    // 2. Before scrolling, sticky and relative twin share geometry.
    const before = await page.evaluate(() => {
      const s = document.getElementById('sticky').getBoundingClientRect();
      const t = document.getElementById('twin').getBoundingClientRect();
      return `${s.top}|${t.top}|${s.height}|${t.height}`;
    });
    eq(before, '200|450|50|50', '2 before scroll: sticky rect matches twin layout');

    // 3. After scrolling 500px, the sticky element scrolls away
    // exactly like the twin — it does NOT stick at y=0.
    await page.evaluate(() => window.scrollTo(0, 500));
    const after = await page.evaluate(() => {
      const s = document.getElementById('sticky').getBoundingClientRect();
      const t = document.getElementById('twin').getBoundingClientRect();
      return `${Math.round(s.top)}|${Math.round(t.top)}`;
    });
    eq(after, '-300|-50', '3 after scroll: sticky moves with the twin (not pinned)');

    passed = 3;
    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-position-sticky] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
