// JS-compat diagnostics (testing #3) round 5: full both-script flow
// with page event listeners — does the CDP page actually navigate
// (framenavigated/load) while the polling evaluate is pending?
// Exit 0 = probe completed.
// Usage: node jscompat-diag-both5.mjs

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
const t0 = Date.now();
const log = (s, extra = {}) => console.log(JSON.stringify({ t: Date.now() - t0, step: s, ...extra }));

const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.json': 'application/json' };
const fixture = http.createServer((req, res) => {
  log('fixture request', { url: req.url });
  const url = new URL(req.url, 'http://127.0.0.1');
  const file = path.join(FIXTURES, decodeURIComponent(url.pathname));
  if (!file.startsWith(FIXTURES) || !fs.existsSync(file)) { res.writeHead(404); res.end('nf'); return; }
  res.writeHead(200, { 'content-type': MIME[path.extname(file)] ?? 'application/octet-stream' });
  res.end(fs.readFileSync(file));
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const furl = (n) => `http://127.0.0.1:${fixture.address().port}/${n}`;

function rawClient(wsUrl, label) {
  const ws = new WebSocket(wsUrl);
  let nextId = 1;
  const pending = new Map();
  ws.onmessage = (msg) => {
    let value;
    try { value = JSON.parse(msg.data); } catch { return; }
    if (value.type === 'event' || value.id === undefined) return;
    const entry = pending.get(value.id);
    if (entry) { pending.delete(value.id); entry(value); }
  };
  const open = new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = () => reject(new Error(`${label} WebSocket connect failed`));
    setTimeout(() => reject(new Error(`${label} WebSocket open timeout 10s`)), 10_000);
  });
  const call = (method, params = {}) => {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`${label} ${method} timed out after 10s`)), 10_000);
      pending.set(id, (reply) => { clearTimeout(timer); resolve(reply); });
      ws.send(JSON.stringify({ id, method, params }));
    });
  };
  return { ws, open, call };
}
const bidiOk = (reply, method) => {
  if (reply.type !== 'success') throw new Error(`${method} failed: ${JSON.stringify(reply)}`);
  return reply.result;
};
async function startBoth() {
  const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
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
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort: Number(new URL(urls.cdp).port) };
}

let code = 0;
const { server, bidiWs, cdpPort } = await startBoth();
try {
  const bidiBrowser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const cdpContext = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const rawBidi = rawClient(bidiWs, 'BiDi');
  await rawBidi.open;
  bidiOk(await rawBidi.call('session.new', { capabilities: {} }), 'session.new');
  const bidiPage = await bidiBrowser.newPage();
  bidiPage.setDefaultTimeout(30_000);
  await bidiPage.goto(furl('dom-manipulation.html'), { timeout: 30_000 });
  await bidiPage.evaluate(() => { document.title = 'X'; });
  log('bidiPage.close');
  await bidiPage.close();
  log('bidi page closed, creating CDP page');
  const cdpPage = await cdpContext.newPage();
  cdpPage.on('framenavigated', (frame) => log('CDP framenavigated', { url: frame.url() }));
  cdpPage.on('load', () => log('CDP load'));
  cdpPage.on('close', () => log('CDP page close event'));
  log('cdpPage.goto async');
  await cdpPage.goto(furl('async-execution.html'), { timeout: 30_000 });
  log('cdp goto done, url', { url: cdpPage.url() });
  log('cdpPage.evaluate polling start');
  const order = await cdpPage.evaluate(() => {
    return new Promise((resolve) => {
      const deadline = Date.now() + 8000;
      const poll = () => {
        const t = document.getElementById('order')?.textContent;
        if (t && t !== 'unset') resolve(t);
        else if (Date.now() > deadline) resolve(t ?? '<timeout>');
        else setTimeout(poll, 100);
      };
      poll();
    });
  });
  log('cdp polling evaluate resolved', { order });
  await cdpPage.close();
  rawBidi.ws.close();
  try { await Promise.race([bidiBrowser.close(), sleep(3000)]); } catch { /* ok */ }
  log('done');
} catch (error) {
  console.error(`[jscompat-diag-both5] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
