// JS-compat diagnostics (testing #3) round 6: same flow as both5,
// but drive the CDP page through the RAW CDP page WS and log every
// Runtime.* event + the raw Runtime.evaluate replies. This separates
// "Veyra's CDP evaluate fails" from "Playwright's context tracking
// is confused".
// Exit 0 = probe completed.
// Usage: node jscompat-diag-both6.mjs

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
    if (value.type === 'event' || value.id === undefined) {
      if (value.method) log(`raw ${label} event`, { method: value.method, params: value.params });
      return;
    }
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
async function jsonGet(port, p) {
  const res = await fetch(`http://127.0.0.1:${port}${p}`);
  return res.json();
}

let code = 0;
const { server, bidiWs, cdpPort } = await startBoth();
try {
  const bidiBrowser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const cdpContext = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const bidiPage = await bidiBrowser.newPage();
  bidiPage.setDefaultTimeout(30_000);
  await bidiPage.goto(furl('dom-manipulation.html'), { timeout: 30_000 });
  await bidiPage.evaluate(() => { document.title = 'X'; });
  log('bidiPage.close');
  await bidiPage.close();
  log('creating CDP page');
  const cdpPage = await cdpContext.newPage();
  // Attach the RAW CDP page client BEFORE goto, to see all events.
  const list0 = await jsonGet(cdpPort, '/json/list');
  const entry0 = (Array.isArray(list0) ? list0 : []).find((e) => e.type === 'page' && e.url === 'about:blank');
  log('json/list about:blank entry', { id: entry0?.id ?? '<none>' });
  const raw = rawClient(entry0.webSocketDebuggerUrl, 'CDP-page');
  await raw.open;
  log('raw CDP page open; enabling Runtime + Page');
  await raw.call('Runtime.enable', {});
  await raw.call('Page.enable', {});
  log('cdpPage.goto async');
  await cdpPage.goto(furl('async-execution.html'), { timeout: 30_000 });
  log('cdp goto done');
  await sleep(500);
  log('raw Runtime.evaluate simple');
  const r1 = await raw.call('Runtime.evaluate', { expression: `document.getElementById('order')?.textContent ?? '<missing>'`, returnByValue: true });
  log('raw simple reply', { reply: r1 });
  log('raw Runtime.evaluate awaitPromise (polling promise)');
  const r2 = await raw.call('Runtime.evaluate', {
    expression: `new Promise((resolve) => { const d = Date.now() + 8000; const poll = () => { const t = document.getElementById('order')?.textContent; if (t && t !== 'unset') resolve(t); else if (Date.now() > d) resolve(t ?? '<timeout>'); else setTimeout(poll, 100); }; poll(); })`,
    awaitPromise: true, returnByValue: true,
  });
  log('raw awaitPromise reply', { reply: r2 });
  raw.ws.close();
  await cdpPage.close();
  try { await Promise.race([bidiBrowser.close(), sleep(3000)]); } catch { /* ok */ }
  log('done');
} catch (error) {
  console.error(`[jscompat-diag-both6] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
