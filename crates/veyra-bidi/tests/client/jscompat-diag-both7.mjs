// JS-compat diagnostics (testing #3) round 7: minimal matrix for the
// awaitPromise failure on `veyra both`.
// Mode env BOTH7_MODE:
//   cdp-only  — no BiDi client at all (control; both2 showed this works)
//   puppeteer — Puppeteer BiDi connected, no tab, no raw session
//   rawbidi   — raw BiDi session.new only, no Puppeteer
//   both      — Puppeteer connected + raw BiDi session.new
// Each mode: CDP page -> async-execution.html -> Playwright polling
// evaluate (awaitPromise) -> simple evaluate.
// Exit 0 = probe completed (polling evaluate resolved).
// Usage: BOTH7_MODE=puppeteer node jscompat-diag-both7.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const mode = process.env.BOTH7_MODE ?? 'cdp-only';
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
const log = (s, extra = {}) => console.log(JSON.stringify({ t: Date.now() - t0, mode, step: s, ...extra }));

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
let bidiBrowser = null;
let rawBidi = null;
try {
  if (mode === 'puppeteer' || mode === 'both') {
    log('puppeteer.connect');
    bidiBrowser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  }
  if (mode === 'rawbidi' || mode === 'both') {
    log('rawBidi session.new');
    rawBidi = rawClient(bidiWs, 'BiDi');
    await rawBidi.open;
    const r = await rawBidi.call('session.new', { capabilities: {} });
    if (r.type !== 'success') throw new Error(`session.new failed: ${JSON.stringify(r)}`);
  }
  log('chromium.connectOverCDP');
  const cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const cdpContext = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const cdpPage = await cdpContext.newPage();
  log('cdpPage.goto async');
  await cdpPage.goto(furl('async-execution.html'), { timeout: 30_000 });
  log('cdpPage.evaluate polling (awaitPromise)');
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
  log('polling evaluate resolved', { order });
  const simple = await cdpPage.evaluate(() => document.getElementById('order')?.textContent ?? '<missing>');
  log('simple evaluate', { simple });
  await cdpPage.close();
  if (rawBidi) rawBidi.ws.close();
  if (bidiBrowser) { try { await Promise.race([bidiBrowser.close(), sleep(3000)]); } catch { /* ok */ } }
  log('done');
} catch (error) {
  console.error(`[jscompat-diag-both7] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}
process.exit(code);
