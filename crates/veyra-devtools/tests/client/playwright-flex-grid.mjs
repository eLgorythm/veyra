// Gate (testgaps T-08, CDP): flex row + grid layout ordering.
// `flex.rs` + `grid.rs` exist with unit tests as evidence; no
// page-level gate asserted flex/grid geometry before. This gate
// asserts ORDERING only (not `gap` — gap support is unverified):
// flex — x increases in DOM order, y equal on one row; grid —
// item2.x > item1.x, |item3.x - item1.x| <= 2, item3.y > item1.y.
//
// Usage: node playwright-flex-grid.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Flex/Grid Fixture</title>' +
  '<style>' +
  '#flex { display: flex; }' +
  '#flex > div { width: 50px; height: 50px; }' +
  '#grid { display: grid; grid-template-columns: 100px 100px; }' +
  '#grid > div { width: 100px; height: 50px; }' +
  '</style></head>' +
  '<body style="margin:0">' +
  '<div id="flex"><div id="f1">1</div><div id="f2">2</div><div id="f3">3</div></div>' +
  '<div id="grid"><div id="g1">1</div><div id="g2">2</div><div id="g3">3</div></div>' +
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
const ok = (cond, step, detail) => {
  if (!cond) fail(step, detail);
  console.error(`[playwright-flex-grid] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    const rects = await page.evaluate(() => {
      const r = (id) => {
        const b = document.getElementById(id).getBoundingClientRect();
        return [b.left, b.top];
      };
      return {
        f1: r('f1'),
        f2: r('f2'),
        f3: r('f3'),
        g1: r('g1'),
        g2: r('g2'),
        g3: r('g3'),
      };
    });

    ok(
      rects.f1[0] < rects.f2[0] && rects.f2[0] < rects.f3[0],
      '1 flex x increases in DOM order',
      `f1.x=${rects.f1[0]} f2.x=${rects.f2[0]} f3.x=${rects.f3[0]}`,
    );
    ok(
      rects.f1[1] === rects.f2[1] && rects.f2[1] === rects.f3[1],
      '2 flex y equal on one row',
      `f1.y=${rects.f1[1]} f2.y=${rects.f2[1]} f3.y=${rects.f3[1]}`,
    );
    ok(rects.g2[0] > rects.g1[0], '3 grid item2.x > item1.x', `g1.x=${rects.g1[0]} g2.x=${rects.g2[0]}`);
    ok(
      Math.abs(rects.g3[0] - rects.g1[0]) <= 2,
      '4 grid item3.x ~= item1.x (second row)',
      `g1.x=${rects.g1[0]} g3.x=${rects.g3[0]}`,
    );
    ok(rects.g3[1] > rects.g1[1], '5 grid item3.y > item1.y', `g1.y=${rects.g1[1]} g3.y=${rects.g3[1]}`);
    passed = 5;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-flex-grid] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
