// Gate 1 (M80): Playwright over CDP — `document.readyState` +
// `HTMLAnchorElement.href`.
//
// connectOverCDP -> newPage -> goto(local fixture) -> evaluate.
// Assertions:
//   (1) after goto, `document.readyState` === "complete";
//   (2) the inline scripts recorded the state they ran under:
//       BOTH the <head> script and the body-end script ran AFTER
//       DOMContentLoaded (Veyra runs scripts deferred, after
//       parse + DCL — see the eval doc), so both read
//       "interactive", not "loading". The "loading" state
//       itself is proven by the unit tests (fresh-runtime
//       default + `set_ready_state` transitions); no page
//       script can observe it in this engine, and faking a
//       "loading" read from a post-DCL script would be a lie.
//   (3) `a.href`: absolute passthrough, relative resolution
//       (`/x`, `../y`, `page2.html`) against the document URL,
//       no-href -> "", unparseable -> raw attribute;
//   (4) the `href` setter updates the attribute and the
//       resolved value and does NOT navigate (page URL
//       unchanged).
//
// Usage: node cdp-readystate.mjs
// Exit code 0 = the whole flow passed. Playwright's
// `browser.close()` on a connectOverCDP browser only
// disconnects — it does NOT shut the server down; the script
// kills the server child itself.

import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;

const fixtureHtml =
  '<!doctype html><html><head><title>Veyra ReadyState Fixture</title>' +
  "<script>window.__rsHead = document.readyState;</script>" +
  '</head><body style="margin:0">' +
  '<a id="abs" href="https://example.com/x?q=1">abs</a>' +
  '<a id="rel" href="/x">rel</a>' +
  '<a id="dotdot" href="../y">dotdot</a>' +
  '<a id="page" href="page2.html">page</a>' +
  '<a id="nohref">nohref</a>' +
  '<a id="bad" href="1http://example.com">bad</a>' +
  "<script>window.__rsBodyEnd = document.readyState;</script>" +
  '</body></html>';

const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(fixtureHtml);
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const port = fixture.address().port;
const fixtureUrl = `http://127.0.0.1:${port}/dir/page.html`;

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
  console.error(`[cdp-readystate] ${step} OK`);
};

let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  try {
    await page.goto(fixtureUrl, { timeout: 30_000 });
    eq(await page.evaluate(() => document.readyState), 'complete', 'post-goto readyState');
    // Scripts run deferred, after DCL: both inline scripts
    // observed "interactive". ("loading" is proven by unit
    // tests; no page script can observe it here.)
    eq(await page.evaluate(() => window.__rsHead), 'interactive', 'head-script readyState');
    eq(await page.evaluate(() => window.__rsBodyEnd), 'interactive', 'body-end-script readyState');
    eq(
      await page.evaluate(() => document.querySelector('#abs').href),
      'https://example.com/x?q=1',
      'a.href absolute',
    );
    eq(
      await page.evaluate(() => document.querySelector('#rel').href),
      `http://127.0.0.1:${port}/x`,
      'a.href /x',
    );
    eq(
      await page.evaluate(() => document.querySelector('#dotdot').href),
      `http://127.0.0.1:${port}/y`,
      'a.href ../y',
    );
    eq(
      await page.evaluate(() => document.querySelector('#page').href),
      `http://127.0.0.1:${port}/dir/page2.html`,
      'a.href page2.html',
    );
    eq(
      await page.evaluate(() => document.querySelector('#nohref').href),
      '',
      'a.href missing',
    );
    eq(
      await page.evaluate(() => document.querySelector('#bad').href),
      '1http://example.com',
      'a.href unparseable raw',
    );
    const setter = await page.evaluate(() => {
      const a = document.querySelector('#rel');
      a.href = '/set';
      return [a.getAttribute('href'), a.href];
    });
    eq(setter[0], '/set', 'a.href setter attribute');
    eq(setter[1], `http://127.0.0.1:${port}/set`, 'a.href setter resolved');
    eq(page.url(), fixtureUrl, 'setter did not navigate');
    console.error('[cdp-readystate] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[cdp-readystate] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
