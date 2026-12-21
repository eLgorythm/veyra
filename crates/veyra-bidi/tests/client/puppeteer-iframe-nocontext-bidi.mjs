// Gate (M179, BiDi): `<iframe>` HAS a nested browsing
// context (Tier 1 same-origin). This gate previously
// pinned the ABSENCE (testgaps T-10); M179 flipped it to
// assert presence: the `src` IDL accessor resolves,
// `contentDocument` / `contentWindow` are real, and the
// fixture server records the iframe fetch. The full
// behaviour matrix lives in the twin iframe gates
// (playwright-iframe.mjs / puppeteer-iframe-bidi.mjs).
//
// Usage: node puppeteer-iframe-nocontext-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

let frameHits = 0;
const fixtureHtml =
  '<!doctype html><html><head><title>Veyra iframe Fixture</title></head>' +
  '<body style="margin:0"><iframe id="f" src="/frame.html"></iframe></body></html>';

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/frame.html') {
    frameHits += 1;
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><title>frame</title><body>frame</body>');
    return;
  }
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
    await new Promise((r) => setTimeout(r, 500));

    const fail = (step, message) => {
      throw new Error(`FAIL ${step}: ${message}`);
    };
    const eq = (got, expected, step) => {
      if (got !== expected) {
        fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
      }
      console.error(`[puppeteer-iframe-nocontext-bidi] ${step} OK`);
      passed += 1;
    };

    eq(
      await page.evaluate(() => {
        const f = document.getElementById('f');
        return f.getAttribute('src') + '|' + typeof f.src + '|' +
          f.src.endsWith('/frame.html');
      }),
      '/frame.html|string|true',
      '1 src IDL accessor resolves absolute',
    );
    eq(
      await page.evaluate(() => {
        const f = document.getElementById('f');
        return String(!!f.contentDocument) + '|' +
          String(!!f.contentWindow) + '|' +
          (f.contentDocument ? f.contentDocument.title : 'none');
      }),
      'true|true|frame',
      '2 nested browsing context present',
    );
    eq(frameHits >= 1, true, '3 iframe src was fetched');

    console.log(JSON.stringify({ ok: true, passed }));
    console.error('[puppeteer-iframe-nocontext-bidi] ALL OK');
  } finally {
    await browser.close().catch(() => {});
  }
} catch (e) {
  console.error(`[puppeteer-iframe-nocontext-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
