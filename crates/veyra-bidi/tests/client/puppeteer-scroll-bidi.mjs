// Gate 1 (M88): Puppeteer over BiDi — scrolling, Tier 1.
// The same assertions as Gate 1 (cdp-scroll.mjs) groups 1-6,
// driven over BiDi. No group 7 (DOM.scrollIntoViewIfNeeded is
// CDP-only) and no getLayoutMetrics in group 5 (BiDi has no
// such command — scrollY via evaluate instead).
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
// The fixture server (127.0.0.1, no live sites) serves one
// page with a 200x200 overflow:auto container (#vbox, inner
// 200x1000, #deep below the fold), a horizontal 200px container
// (#hbox, inner 600x20), and a 2000px tail making the document
// tall.
//
// Assertions (plan §2, 22 total): (1) 5, (2) 6, (3) 2, (4) 5,
// (5) 3, (6) 1.
//
// Group 6 resets the document scroll to 0 first: the wheel
// hit-tests in viewport coordinates, so a scrolled document
// would put the container off-viewport.
//
// Usage: node puppeteer-scroll-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Scroll Fixture</title></head>' +
  '<body style="margin:0">' +
  '<div id="vbox" style="width:200px;height:200px;overflow:auto">' +
  '<div style="height:550px"></div>' +
  '<div id="deep" style="height:50px">Deep</div>' +
  // The 400px tail below #deep makes centering reachable:
  // #deep's centre (content y 575) centres at scrollTop 475,
  // inside the [0, 800] range (content 1000 − clip 200).
  '<div style="height:400px"></div>' +
  '</div>' +
  '<div id="hbox" style="width:200px;height:100px;overflow:auto">' +
  '<div id="wide" style="width:600px;height:20px">Wide</div>' +
  '</div>' +
  '<div style="height:2000px"></div>' +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml);
    return;
  }
  res.writeHead(404);
  res.end();
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/`;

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
    // Puppeteer's goto waits for `document.readyState ===
    // "complete"` (M80).
    await page.goto(fixtureUrl, { timeout: 30_000 });

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-scroll-bidi] ${step} OK`);
    };
    const ok = (cond, step) => {
      if (!cond) fail(step, 'expected truthy');
      console.error(`[puppeteer-scroll-bidi] ${step} OK`);
    };

    // (1) presence.
    const presence = await page.evaluate(() => [
      typeof window.scrollTo,
      typeof window.scrollBy,
      typeof window.scroll,
      typeof Element.prototype.scrollIntoView,
      document.scrollingElement === document.documentElement,
    ]);
    eq(presence[0], 'function', 'typeof window.scrollTo');
    eq(presence[1], 'function', 'typeof window.scrollBy');
    eq(presence[2], 'function', 'typeof window.scroll');
    eq(presence[3], 'function', 'typeof Element.prototype.scrollIntoView');
    eq(presence[4], true, 'document.scrollingElement === documentElement');

    // (2) container scroll.
    const container = await page.evaluate(() => {
      const v = document.getElementById('vbox');
      const h = document.getElementById('hbox');
      const out = [v.scrollHeight, v.scrollWidth];
      v.scrollTop = 100;
      out.push(v.scrollTop);
      v.scrollTop = 9999;
      out.push(v.scrollTop);
      out.push(h.scrollWidth);
      h.scrollLeft = 9999;
      out.push(h.scrollLeft);
      v.scrollTop = 0;
      h.scrollLeft = 0;
      return out;
    });
    eq(container[0], 1000, 'vbox scrollHeight 1000');
    eq(container[1], 200, 'vbox scrollWidth 200');
    eq(container[2], 100, 'vbox scrollTop = 100 reads back 100');
    eq(container[3], 800, 'vbox scrollTop = 9999 clamps to 800');
    eq(container[4], 600, 'hbox scrollWidth 600');
    eq(container[5], 400, 'hbox scrollLeft = 9999 clamps to 400');

    // (3) rects move with the container scroll.
    const rects = await page.evaluate(() => {
      const v = document.getElementById('vbox');
      const d = document.getElementById('deep');
      const before = d.getBoundingClientRect().y;
      v.scrollTop = 100;
      const after = d.getBoundingClientRect().y;
      const hit = document.elementFromPoint(100, 475);
      const out = [before - after, hit ? hit.id : null];
      v.scrollTop = 0;
      return out;
    });
    eq(rects[0], 100, '#deep rect y decreases by exactly 100');
    eq(rects[1], 'deep', 'elementFromPoint at the new position finds #deep');

    // (4) scrollIntoView.
    const siv = await page.evaluate(() => {
      const v = document.getElementById('vbox');
      const d = document.getElementById('deep');
      const out = [];
      v.scrollTop = 0;
      d.scrollIntoView();
      const r = d.getBoundingClientRect();
      out.push(r.top >= 0, r.bottom <= 200, v.scrollTop);
      d.scrollIntoView({ block: 'center' });
      const r2 = d.getBoundingClientRect();
      out.push(Math.abs(r2.top + r2.height / 2 - 100) <= 1, v.scrollTop);
      v.scrollTop = 0;
      return out;
    });
    ok(siv[0], 'scrollIntoView: rect top inside the container');
    ok(siv[1], 'scrollIntoView: rect bottom inside the container');
    eq(siv[2], 550, 'scrollIntoView: scrollTop 550 (start — the spec no-arg default)');
    ok(siv[3], 'scrollIntoView center: rect center ≈ container center ±1');
    eq(siv[4], 475, 'scrollIntoView center: scrollTop 475');

    // (5) window scroll (BiDi has no getLayoutMetrics — scrollY
    // via evaluate).
    const win = await page.evaluate(() => {
      window.scrollTo(0, 500);
      const out = [window.scrollY, document.documentElement.scrollTop];
      window.scrollBy(0, 100);
      out.push(window.scrollY);
      return out;
    });
    eq(win[0], 500, 'window.scrollTo(0, 500) → scrollY 500');
    eq(win[1], 500, 'documentElement.scrollTop 500');
    eq(win[2], 600, 'window.scrollBy(0, 100) → scrollY 600');

    // (6) wheel over the container (document scroll reset first
    // so the container is in the viewport). Puppeteer over BiDi
    // sends this as a `performActions` wheel.
    await page.evaluate(() => {
      window.scrollTo(0, 0);
      document.getElementById('vbox').scrollTop = 0;
    });
    await page.mouse.move(100, 100);
    await page.mouse.wheel({ deltaY: 120 });
    const afterWheel = await page.evaluate(
      () => document.getElementById('vbox').scrollTop,
    );
    eq(afterWheel, 120, 'wheel deltaY 120 → scrollTop 120');

    console.error('[puppeteer-scroll-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-scroll-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
