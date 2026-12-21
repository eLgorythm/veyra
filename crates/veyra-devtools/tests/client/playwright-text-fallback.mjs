// Gate (testgaps T-16, CDP): text measurement fallback —
// deterministic per-character advance, no real shaping.
// The default build has NO real text measurement (`fontdb` /
// `rustybuzz` / `ttf-parser` are optional behind the `real-text`
// feature, DEFAULT OFF — `veyra-layout/Cargo.toml:12-21`); the
// fallback `FixedMeasurer` is deterministic per character:
// `advance_em * font_size` (`veyra-layout/src/text.rs:152`).
// No page-level gate asserted the fallback before.
//
// Assertions are RATIOS, not shaping: 2x font-size -> ~2x
// width (tolerance 0.9-1.1 of the 2x factor); 2x content
// length -> ~2x width; measuring the same text twice gives
// the identical width (deterministic). Widths come from
// `getBoundingClientRect().width` on inline spans.
//
// Usage: node playwright-text-fallback.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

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
  console.error(`[playwright-text-fallback] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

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
    passed = 3;

    console.log(JSON.stringify({ ok: true, passed, widths }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-text-fallback] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
