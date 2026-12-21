// Gate (M179, CDP): `<iframe>` HAS a nested browsing
// context (Tier 1 same-origin). This gate previously
// pinned the ABSENCE (testgaps T-10); M179 flipped it to
// assert presence: the `src` IDL accessor resolves,
// `contentDocument` / `contentWindow` are real, and the
// fixture server records the iframe fetch. The full
// behaviour matrix lives in the twin iframe gates
// (playwright-iframe.mjs / puppeteer-iframe-bidi.mjs).
//
// Usage: node playwright-iframe-nocontext.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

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
  console.error(`[playwright-iframe-nocontext] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });
    // Give any (unexpected) subresource fetch time to happen.
    await new Promise((r) => setTimeout(r, 500));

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
    passed = 3;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-iframe-nocontext] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
