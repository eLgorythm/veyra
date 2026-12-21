// Gate 1 (M107): Puppeteer over BiDi — `waitForSelector` must
// survive a SECOND (and third) navigation. M105 §7.3 proved the
// bound: after a second navigation the isolated realm's cached
// `puppeteerUtil` handle died (~5 ms "Waiting failed") because
// Veyra never emitted a sandboxed `realmCreated`. M107 adds the
// sandbox registry + the navigation destroy+create pairs, so
// Puppeteer's internal `WindowRealm` matches the event,
// refreshes, and reruns the WaitTask.
//
// Fixture: `#late` appears 500 ms after each load (the timer
// re-arms on every load — the navigations ARE the test).
//
// Assertions:
//   (1) goto → `waitForSelector('#late')` PASSES (~500 ms).
//   (2) goto AGAIN (same URL) → `waitForSelector('#late')`
//       PASSES (~500 ms — elapsed > 100 ms asserted, so a 5 ms
//       instant death cannot pass as a false green).
//   (3) goto a THIRD time → `waitForSelector('#late')` PASSES.
//   (4) `page.evaluate` after the 2nd nav returns the expected
//       value (regression guard for the main realm).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the ws URL is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-second-nav-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Second-Nav Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="early">early</div>' +
  '<script>setTimeout(() => { const d = document.createElement("div"); d.id = "late"; d.textContent = "late"; document.body.appendChild(d); }, 500);</script>' +
  '</body></html>';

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
const ok = (step, detail = '') => {
  console.error(
    `[puppeteer-second-nav-bidi] ${step} OK${detail ? ` (${detail})` : ''}`,
  );
};
// Elapsed must show real waiting for the 500 ms timer: not
// instant (the M105 failure died in ~5 ms) and nowhere near a
// timeout bound.
const waited = (ms, step) => {
  if (ms < 100) {
    fail(step, `resolved in ${ms} ms — too fast; the wait died instead of waiting`);
  }
  if (ms >= 15_000) {
    fail(step, `took ${ms} ms — must resolve near the timer, not a bound`);
  }
  ok(step, `${ms} ms`);
};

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

    // (1) First load.
    await page.goto(`${base}/`, { timeout: 30_000 });
    let t0 = Date.now();
    const late1 = await page.waitForSelector('#late');
    const late1Ms = Date.now() - t0;
    if ((await late1.evaluate((el) => el.textContent)) !== 'late') {
      fail('1 first-load wait', 'resolved node has wrong text');
    }
    ok('1 first-load wait resolves');
    waited(late1Ms, '1 first-load wait timing');

    // (2) Second navigation — the M105 failure point.
    await page.goto(`${base}/`, { timeout: 30_000 });
    t0 = Date.now();
    const late2 = await page.waitForSelector('#late');
    const late2Ms = Date.now() - t0;
    if ((await late2.evaluate((el) => el.textContent)) !== 'late') {
      fail('2 second-nav wait', 'resolved node has wrong text');
    }
    ok('2 second-nav wait resolves');
    waited(late2Ms, '2 second-nav wait timing');

    // (3) Third navigation — the realm must keep refreshing.
    await page.goto(`${base}/`, { timeout: 30_000 });
    t0 = Date.now();
    const late3 = await page.waitForSelector('#late');
    const late3Ms = Date.now() - t0;
    if ((await late3.evaluate((el) => el.textContent)) !== 'late') {
      fail('3 third-nav wait', 'resolved node has wrong text');
    }
    ok('3 third-nav wait resolves');
    waited(late3Ms, '3 third-nav wait timing');

    // (4) The main realm still works after the 2nd nav.
    const one = await page.evaluate(() => 1);
    if (one !== 1) {
      fail('4 main realm after 2nd nav', `evaluate returned ${one}`);
    }
    ok('4 main realm after 2nd nav');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-second-nav-bidi] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
