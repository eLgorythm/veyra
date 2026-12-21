// JS Standard Compatibility Tests (testing #3, §3.2 G) — cross-path proof.
// One `veyra both` process driven from BOTH protocols: Puppeteer BiDi
// mutates the DOM, raw CDP Runtime.evaluate reads the SAME document
// (and vice versa). This is the proof that both clients execute inside
// Veyra's runtime — not in the automation client's Node runtime.
// Raw protocol clients only (no Playwright page.evaluate on a BiDi
// tab — the M122 hang; no Puppeteer evaluate on a CDP tab).
// ORDER MATTERS (Finding G2, diag-both4/5): the CDP page is created and
// its async evaluate runs BEFORE any BiDi tab is closed — a Playwright
// awaitPromise evaluate on a CDP page created AFTER a BiDi tab close
// throws "Execution context was destroyed" with no navigation event.
// The BiDi page is closed only at the very end.
// Exit 0 = all checks passed, exit 1 otherwise (summary JSON on stdout).
// Usage: node jscompat-both.mjs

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

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[jscompat-both] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
};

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
async function waitForExit(child, timeoutMs = 10_000) {
  if (child.exitCode !== null) return true;
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), timeoutMs);
    child.once('exit', () => { clearTimeout(timer); resolve(true); });
  });
}
async function startBoth() {
  const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  const urls = await new Promise((resolve, reject) => {
    const found = {};
    const timer = setTimeout(
      () => reject(new Error(`server did not print both ws URLs in 10s: ${serverErr}`)),
      10_000,
    );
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
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });
  const cdpPort = Number(new URL(urls.cdp).port);
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort };
}
async function jsonGet(port, path) {
  const res = await fetch(`http://127.0.0.1:${port}${path}`);
  return res.json();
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

  // Direction 2 FIRST (Finding G2): CDP page navigates + runs async JS
  // while no BiDi tab has been closed yet.
  const cdpPage = await cdpContext.newPage();
  await cdpPage.goto(furl('async-execution.html'), { timeout: 30_000 });
  // RE-RUN (2026-11-29): M127 closed Finding G2 — the 300 ms settle
  // after goto is REMOVED; the awaitPromise evaluate below now runs
  // at 0 ms and must resolve (diag-both8 at sleep 0: exit 0, order
  // "sync,promise,queue,timeout", twice). A throw here is a failure.
  const orderViaCdp = await cdpPage.evaluate(() => {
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

  // Direction 1: BiDi navigates + mutates, raw CDP reads the SAME document.
  const bidiPage = await bidiBrowser.newPage();
  bidiPage.setDefaultTimeout(30_000);
  await bidiPage.goto(furl('dom-manipulation.html'), { timeout: 30_000 });
  await bidiPage.evaluate(() => {
    const el = document.createElement('div');
    el.setAttribute('id', 'xproof');
    el.textContent = 'bidi-wrote';
    document.body.appendChild(el);
    localStorage.setItem('xproof-k', 'xproof-v');
    document.title = 'XProof Title';
  });
  const tree = bidiOk(await rawBidi.call('browsingContext.getTree', {}), 'getTree');
  const ctx = (tree.contexts ?? []).find((c) => c.url === furl('dom-manipulation.html'));
  let xproofViaCdp = null;
  let lsViaCdp = null;
  let titleViaCdp = null;
  let liCountViaCdp = null;
  if (ctx) {
    const list = await jsonGet(cdpPort, '/json/list');
    const entry = (Array.isArray(list) ? list : []).find((e) => e.type === 'page' && e.id === ctx.context);
    if (entry?.webSocketDebuggerUrl) {
      const raw = rawClient(entry.webSocketDebuggerUrl, 'CDP-page');
      await raw.open;
      const r1 = await raw.call('Runtime.evaluate', { expression: `document.getElementById('xproof')?.textContent ?? '<missing>'`, returnByValue: true });
      xproofViaCdp = r1.result?.result?.value;
      const r2 = await raw.call('Runtime.evaluate', { expression: `localStorage.getItem('xproof-k')`, returnByValue: true });
      lsViaCdp = r2.result?.result?.value;
      const r3 = await raw.call('Runtime.evaluate', { expression: 'document.title', returnByValue: true });
      titleViaCdp = r3.result?.result?.value;
      const r4 = await raw.call('Runtime.evaluate', { expression: `document.querySelectorAll('li').length`, returnByValue: true });
      liCountViaCdp = r4.result?.result?.value;
      raw.ws.close();
    }
  }
  check('(G) BiDi DOM mutation visible via raw CDP on the same document',
    xproofViaCdp === 'bidi-wrote', `cdp read=${JSON.stringify(xproofViaCdp)}`);
  check('(G) BiDi localStorage write visible via raw CDP',
    lsViaCdp === 'xproof-v', `cdp read=${JSON.stringify(lsViaCdp)}`);
  check('(G) BiDi title write visible via raw CDP',
    titleViaCdp === 'XProof Title', `cdp read=${JSON.stringify(titleViaCdp)}`);
  // Same computation, two protocols, one engine. The fixture removes one
  // of its two static <li>s (removeChild), so the correct count is 1.
  const liCountViaBidi = await bidiPage.evaluate(() => document.querySelectorAll('li').length);
  check('(G) same DOM query agrees across protocols (li count)',
    liCountViaBidi === liCountViaCdp && liCountViaBidi === 1,
    `bidi=${liCountViaBidi} cdp=${liCountViaCdp}`);

  // Direction 2 (read side): raw BiDi reads the CDP page's async result.
  const tree2 = bidiOk(await rawBidi.call('browsingContext.getTree', {}), 'getTree');
  const ctx2 = (tree2.contexts ?? []).find((c) => c.url === furl('async-execution.html'));
  let orderViaBidi = null;
  let timeoutViaBidi = null;
  if (ctx2) {
    const r = bidiOk(await rawBidi.call('script.evaluate', {
      expression: `document.getElementById('order')?.textContent ?? '<missing>'`,
      target: { context: ctx2.context },
    }), 'script.evaluate');
    orderViaBidi = r.result?.type === 'string' ? r.result.value : undefined;
    const r2 = bidiOk(await rawBidi.call('script.evaluate', {
      expression: `document.getElementById('timeout')?.textContent ?? '<missing>'`,
      target: { context: ctx2.context },
    }), 'script.evaluate');
    timeoutViaBidi = r2.result?.type === 'string' ? r2.result.value : undefined;
  }
  check('(G) CDP-driven async result visible via raw BiDi on the same document',
    orderViaBidi === 'sync,promise,queue,timeout' && orderViaBidi === orderViaCdp,
    `cdp=${JSON.stringify(orderViaCdp)} bidi=${JSON.stringify(orderViaBidi)}`);
  check('(G) CDP-driven timer result visible via raw BiDi',
    typeof timeoutViaBidi === 'string' && timeoutViaBidi.startsWith('fired:'),
    `bidi=${JSON.stringify(timeoutViaBidi)}`);
  await bidiPage.close();
  await cdpPage.close();
  rawBidi.ws.close();
  try { await Promise.race([bidiBrowser.close(), sleep(3000)]); } catch { /* socket dies with server */ }
} catch (error) {
  console.error(`[jscompat-both] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  await waitForExit(server, 5000);
  fixture.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
