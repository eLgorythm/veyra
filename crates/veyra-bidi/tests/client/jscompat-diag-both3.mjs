// JS-compat diagnostics (testing #3) round 3: reproduce the exact
// both-script sequence — BiDi page goto + mutate + close, THEN CDP
// page goto async-execution + evaluate. Which step throws?
// Exit 0 = probe completed.
// Usage: node jscompat-diag-both3.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const FIXTURES = new URL(
  '../../../../tests/jscompat-fixtures/',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json' };
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const file = path.join(FIXTURES, decodeURIComponent(url.pathname));
  if (!file.startsWith(FIXTURES) || !fs.existsSync(file)) { res.writeHead(404); res.end('nf'); return; }
  res.writeHead(200, { 'content-type': MIME[path.extname(file)] ?? 'application/octet-stream' });
  res.end(fs.readFileSync(file));
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const furl = (n) => `http://127.0.0.1:${fixture.address().port}/${n}`;

let code = 0;
const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
  stdio: ['ignore', 'pipe', 'pipe'],
});
let serverOut = '';
let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d.toString(); });
server.stderr.on('data', (d) => { serverErr += d.toString(); });
try {
  const urls = await new Promise((resolve, reject) => {
    const found = {};
    const timer = setTimeout(() => reject(new Error(`no both URLs in 10s: ${serverErr}`)), 10_000);
    server.stdout.on('data', (chunk) => {
      for (const line of chunk.toString().split('\n')) {
        const m = line.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
        if (!m) continue;
        const url = m[1];
        if (url.includes('/devtools/browser/')) found.cdp = url;
        else if (/\/session\//.test(url)) found.bidi = url;
        if (found.cdp && found.bidi) { clearTimeout(timer); resolve(found); }
      }
    });
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited ${c}: ${serverErr}`)); });
  });
  const cdpPort = Number(new URL(urls.cdp).port);
  const bidiBrowser = await puppeteer.connect({ browserWSEndpoint: urls.bidi, protocol: 'webDriverBiDi' });
  const cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const cdpContext = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  console.log(JSON.stringify({ step: 'connected both clients' }));
  const bidiPage = await bidiBrowser.newPage();
  bidiPage.setDefaultTimeout(30_000);
  await bidiPage.goto(furl('dom-manipulation.html'), { timeout: 30_000 });
  console.log(JSON.stringify({ step: 'bidi goto ok', url: bidiPage.url() }));
  await bidiPage.evaluate(() => { document.title = 'X'; });
  console.log(JSON.stringify({ step: 'bidi evaluate ok' }));
  await bidiPage.close();
  console.log(JSON.stringify({ step: 'bidi page closed', server_alive: server.exitCode === null }));
  const cdpPage = await cdpContext.newPage();
  console.log(JSON.stringify({ step: 'cdp newPage ok', url: cdpPage.url() }));
  await cdpPage.goto(furl('async-execution.html'), { timeout: 30_000 });
  console.log(JSON.stringify({ step: 'cdp goto ok', url: cdpPage.url() }));
  const order = await cdpPage.evaluate(() => document.getElementById('order')?.textContent ?? '<missing>');
  console.log(JSON.stringify({ step: 'cdp evaluate ok', order }));
  await sleep(1000);
  console.log(JSON.stringify({ step: 'cdp evaluate after 1s', order2: await cdpPage.evaluate(() => document.getElementById('order')?.textContent ?? '<missing>') }));
  await cdpPage.close();
  console.log(JSON.stringify({ step: 'cdp page closed', server_alive: server.exitCode === null }));
  await bidiBrowser.close();
} catch (error) {
  console.error(`[jscompat-diag-both3] ERROR at step: ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
