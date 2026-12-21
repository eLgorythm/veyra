// Gate (testgaps T-05, BiDi): IntersectionObserver — initial
// async entry (M210) with real numbers, and the documented
// deviations.
// The BiDi twin of playwright-intersection-observer.mjs; same
// assertions, driven over WebDriver BiDi. See that file for the
// evidence.
//
// Usage: node puppeteer-intersection-observer-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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
      console.error(`[puppeteer-intersection-observer-bidi] ${step} OK`);
      passed += 1;
    };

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

    eq(
      await page.evaluate(() => {
        const o = new IntersectionObserver(() => {}, { root: document.body });
        return o.root === document.body ? 'root-ok' : 'root-mismatch';
      }),
      'root-ok',
      '3 element root accepted (M216)',
    );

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

    eq(
      await page.evaluate(() => JSON.stringify(window.__ioObs.takeRecords())),
      '[]',
      '5 takeRecords() is empty after delivery',
    );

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

    console.log(JSON.stringify({ ok: true, passed }));
    console.error('[puppeteer-intersection-observer-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-intersection-observer-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
