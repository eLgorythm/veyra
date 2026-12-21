// Gate (testgaps T-15, CDP-only): concurrent subresource fetch
// cap of 6. CDP-only: the cap is engine-level, not driver
// specific.
// `MAX_CONCURRENT_FETCHES: usize = 6`
// (`veyra-net/src/client.rs:886`). The fixture serves 10
// `<img>` elements at distinct URLs, each response delayed
// ~600 ms, and counts concurrent in-flight responses server
// side. No page-level gate asserted the cap before.
//
// Assertions: the server-observed max concurrency is <= 6,
// AND all 10 images eventually report `complete` (real
// concurrency pressure, not a starved queue).
//
// Usage: node playwright-fetch-cap.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

// 1x1 red PNG (same bytes as the T-02 gate).
const PNG_B64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC';
const pngBytes = Buffer.from(PNG_B64, 'base64');

let active = 0;
let maxActive = 0;
const imgs = Array.from({ length: 10 }, (_, i) => `/img${i}.png`);
const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Fetch Cap Fixture</title></head>' +
  '<body style="margin:0">' +
  imgs.map((u, i) => `<img id="im${i}" src="${u}">`).join('') +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (imgs.includes(url.pathname)) {
    active += 1;
    if (active > maxActive) maxActive = active;
    setTimeout(() => {
      active -= 1;
      res.writeHead(200, { 'content-type': 'image/png' });
      res.end(pngBytes);
    }, 600);
    return;
  }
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
  console.error(`[playwright-fetch-cap] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    // Poll until all 10 images report complete (deadline 15 s).
    const done = await page.evaluate(async () => {
      const deadline = Date.now() + 15_000;
      const all = () =>
        Array.from({ length: 10 }, (_, i) => document.getElementById('im' + i));
      while (!all().every((img) => img.complete) && Date.now() < deadline) {
        await new Promise((r) => setTimeout(r, 50));
      }
      return all().filter((img) => img.complete).length;
    });
    eq(done, 10, '1 all 10 images eventually complete');
    if (maxActive > 6) {
      fail('2 max concurrency <= 6', `observed ${maxActive}`);
    }
    console.error(
      `[playwright-fetch-cap] 2 max concurrency <= 6 OK (observed ${maxActive})`,
    );
    passed = 2;

    console.log(JSON.stringify({ ok: true, passed, maxActive }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-fetch-cap] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
