// Gate 1 (M80): Puppeteer over BiDi — `document.readyState` +
// `HTMLAnchorElement.href`. The same assertions as Gate 1
// (cdp-readystate.mjs), driven over BiDi. This also proves the
// M71 payoff directly: Puppeteer's goto polls
// `document.readyState === "complete"`, so a green goto here
// is the load step that failed 11/11 in the M71 BiDi probe.
//
// The server is spawned here (debug `veyra bidi --port 0`;
// the port is parsed from its stdout) and killed in `finally`.
//
// Usage: node puppeteer-readystate-bidi.mjs
// Exit 0 = all assertions passed; exit 1 = failure (message on stderr).

import { spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import puppeteer from 'puppeteer-core';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const veyraBin = path.resolve(scriptDir, '..', '..', '..', '..', 'target', 'debug', 'veyra');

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

const fail = (step, message) => {
  throw new Error(`FAIL ${step}: ${message}`);
};
const eq = (got, expected, step) => {
  if (got !== expected) {
    fail(step, `expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);
  }
  console.error(`[puppeteer-readystate-bidi] ${step} OK`);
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
    // Puppeteer's goto waits for `document.readyState ===
    // "complete"` — this resolving at all is the M71 fix.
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
    console.error('[puppeteer-readystate-bidi] ALL OK');
  } finally {
    await browser.close();
  }
} catch (e) {
  console.error(`[puppeteer-readystate-bidi] ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
process.exit(code);
