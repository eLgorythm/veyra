// Gate (testgaps T-17, CDP): XPath 1.0 boundary — the
// documented edges Tier 1 deliberately does NOT cover.
// Tier 1 (`cdp-xpath.mjs`, 39 checks) covers contains, axes,
// position/last, and/or, normalize-space, starts-with,
// string/count/boolean, ANY_TYPE, conversions, and the throws
// (malformed -> SyntaxError, bad resultType -> TypeError,
// scalar+node-type -> TypeError, wrong-type accessor ->
// TypeError, unbound prefix -> NamespaceError, `new
// XPathResult()` -> TypeError). This gate pins only the three
// BOUNDARY behaviours documented in `veyra-js/src/xpath.rs`
// and not covered there:
//   - `id('a')` -> an EMPTY node-set: without a DTD/schema no
//     attribute is an ID;
//   - `//comment()` -> ONLY real comments: the doctype is
//     invisible (`children()` skips it);
//   - `//namespace::*` -> EMPTY: there are no namespace nodes.
// The unbound-prefix throw is NOT re-asserted here (already in
// Tier 1).
//
// Usage: node playwright-xpath-boundary.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra XPath Boundary Fixture</title></head>' +
  '<body style="margin:0"><div id="a">x</div><!-- a comment --><p>y</p></body></html>';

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
  console.error(`[playwright-xpath-boundary] ${step} OK`);
};

let code = 0;
let passed = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    const snapshotLength = (expr) =>
      page.evaluate(
        (e) =>
          document.evaluate(e, document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null)
            .snapshotLength,
        expr,
      );

    eq(await snapshotLength("id('a')"), 0, "1 id('a') is an empty node-set (no DTD/schema)");
    eq(await snapshotLength('//comment()'), 1, '2 //comment() finds only the real comment');
    eq(await snapshotLength('//namespace::*'), 0, '3 //namespace::* is empty (no namespace nodes)');
    passed = 3;

    console.log(JSON.stringify({ ok: true, passed }));
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[playwright-xpath-boundary] FAIL: ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
