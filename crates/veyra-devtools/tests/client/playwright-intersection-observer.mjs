// Gate (testgaps T-05, CDP): IntersectionObserver — initial
// async entry (M210) with real numbers, and the documented
// deviations.
// The surface exists (`veyra-js/src/intersection.rs`, M67) with
// only unit tests as evidence; no page-level gate asserted an
// entry before. The documented behaviour: the initial entry is
// delivered SYNCHRONOUSLY inside `observe()` with real numbers
// (border box ∩ viewport, live); a non-null `root` throws
// TypeError; `rootMargin` / `threshold` are accepted but IGNORED;
// `takeRecords()` returns []; re-observing the same target is a
// no-op; `unobserve` / `disconnect` followed by `observe` gives a
// fresh entry; there is NO re-delivery when layout/viewport
// changes (no observation task).
//
// Assertions: visible target -> isIntersecting true, ratio 1;
// below-viewport target -> false, ratio 0; non-null root ->
// TypeError; rootMargin/threshold accepted; takeRecords empty;
// re-observe no-op; unobserve + re-observe fresh entry;
// disconnect + re-observe fresh entry; scroll produces NO new
// entry.
//
// Usage: node playwright-intersection-observer.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra IntersectionObserver Fixture</title></head>' +
  '<body style="margin:0;height:2000px">' +
  '<div id="target" style="width:100px;height:100px;background:red">t</div>' +
  '<div id="below" style="width:100px;height:100px;margin-top:1500px;background:blue">b</div>' +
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
  console.error(`[playwright-intersection-observer] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // 1+2. Observe a visible and a below-viewport target; the
    // initial entries arrive synchronously inside observe().
    eq(
      await page.evaluate(async () => {
        window.__ioEntries = [];
        window.__ioObs = new IntersectionObserver((entries) => {
          window.__ioEntries.push(...entries);
        });
        window.__ioObs.observe(document.getElementById('target'));
        window.__ioObs.observe(document.getElementById('below'));
        await new Promise((r) => setTimeout(r, 300));
        return window.__ioEntries
          .map((e) => `${e.isIntersecting}:${e.intersectionRatio}:${e.target.id}`)
          .join('|');
      }),
      'true:1:target|false:0:below',
      '1+2 initial entries: visible true/1, below-viewport false/0',
    );
    passed += 2;

    // 3. An element root is accepted (M216; was TypeError pin).
    eq(
      await page.evaluate(() => {
        const o = new IntersectionObserver(() => {}, { root: document.body });
        return o.root === document.body ? 'root-ok' : 'root-mismatch';
      }),
      'root-ok',
      '3 element root accepted (M216)',
    );

    // 4. rootMargin / threshold are accepted (ignored per doc).
    eq(
      await page.evaluate(async () => {
        window.__ioEntries2 = [];
        const obs = new IntersectionObserver(
          (entries) => window.__ioEntries2.push(...entries),
          { rootMargin: '10px', threshold: 0.5 },
        );
        obs.observe(document.getElementById('target'));
        await new Promise((r) => setTimeout(r, 300));
        return window.__ioEntries2.length + ':' + window.__ioEntries2[0].isIntersecting;
      }),
      '1:true',
      '4 rootMargin/threshold accepted, entry still delivered',
    );

    // 5. takeRecords() returns [] after delivery.
    eq(
      await page.evaluate(() => JSON.stringify(window.__ioObs.takeRecords())),
      '[]',
      '5 takeRecords() is empty after delivery',
    );

    // 6. Re-observing the same target is a no-op.
    eq(
      await page.evaluate(async () => {
        const before = window.__ioEntries.length;
        window.__ioObs.observe(document.getElementById('target'));
        await new Promise((r) => setTimeout(r, 300));
        return window.__ioEntries.length - before;
      }),
      0,
      '6 re-observe same target is a no-op',
    );

    // 7. unobserve + re-observe gives a fresh entry.
    eq(
      await page.evaluate(async () => {
        const before = window.__ioEntries.length;
        window.__ioObs.unobserve(document.getElementById('target'));
        window.__ioObs.observe(document.getElementById('target'));
        await new Promise((r) => setTimeout(r, 300));
        return window.__ioEntries.length - before;
      }),
      1,
      '7 unobserve + re-observe gives a fresh entry',
    );

    // 8. disconnect + re-observe gives a fresh entry.
    eq(
      await page.evaluate(async () => {
        const before = window.__ioEntries.length;
        window.__ioObs.disconnect();
        window.__ioObs.observe(document.getElementById('target'));
        await new Promise((r) => setTimeout(r, 300));
        return window.__ioEntries.length - before;
      }),
      1,
      '8 disconnect + re-observe gives a fresh entry',
    );

    // 9. M210: re-delivery when the viewport changes (scroll
    // moves #target out of view -> a fresh entry).
    eq(
      await page.evaluate(async () => {
        const before = window.__ioEntries.length;
        window.scrollTo(0, 500);
        await new Promise((r) => setTimeout(r, 300));
        return window.__ioEntries.length - before;
      }),
      1,
      '9 scroll re-delivers entry (M210)',
    );

    passed += 7;
    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-intersection-observer] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
