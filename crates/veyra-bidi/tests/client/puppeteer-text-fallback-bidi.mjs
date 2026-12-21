// Gate (testgaps T-16, BiDi): text measurement fallback —
// deterministic per-character advance, no real shaping.
// The BiDi twin of playwright-text-fallback.mjs; same
// assertions, driven over WebDriver BiDi. See that file for the
// evidence.
//
// Usage: node puppeteer-text-fallback-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra Text Fallback Fixture</title></head>' +
  '<body style="margin:0">' +
  '<span id="a" style="font-size:16px">AAAAAAAAAA</span>' +
  '<span id="b" style="font-size:32px">AAAAAAAAAA</span>' +
  '<span id="c" style="font-size:16px">AAAAAAAAAAAAAAAAAAAA</span>' +
  '<span id="d" style="font-size:16px">AAAAAAAAAA</span>' +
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
    const ok = (cond, step, detail) => {
      if (!cond) fail(step, detail);
      console.error(`[puppeteer-text-fallback-bidi] ${step} OK`);
      passed += 1;
    };

    const widths = await page.evaluate(() => {
      const w = (id) => document.getElementById(id).getBoundingClientRect().width;
      return { a: w('a'), b: w('b'), c: w('c'), d: w('d') };
    });

    const ratioB = widths.b / widths.a;
    ok(
      ratioB >= 1.8 && ratioB <= 2.2,
      '1 2x font-size -> ~2x width',
      `widths=${JSON.stringify(widths)} ratio=${ratioB}`,
    );
    const ratioC = widths.c / widths.a;
    ok(
      ratioC >= 1.8 && ratioC <= 2.2,
      '2 2x content length -> ~2x width',
      `widths=${JSON.stringify(widths)} ratio=${ratioC}`,
    );
    ok(
      widths.d === widths.a,
      '3 same text measures identically (deterministic)',
      `widths=${JSON.stringify(widths)}`,
    );

    console.log(JSON.stringify({ ok: true, passed, widths }));
    console.error('[puppeteer-text-fallback-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-text-fallback-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
