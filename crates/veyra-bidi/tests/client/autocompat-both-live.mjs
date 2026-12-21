// Automation-compat audit, same-document live sites over `veyra both`
// (testing #2, §3.4). For example.com and Hacker News: navigate via
// BiDi, read the title + body length via raw CDP Runtime.evaluate;
// then navigate via CDP (Playwright's own page), read the title via
// raw BiDi script.evaluate. The two protocols must agree on the SAME
// document. Timeouts: goto 30 s, evaluate 20 s. Exit 0 = all checks
// passed, exit 1 = one or more failed (summary JSON on stdout).
// Usage: node autocompat-both-live.mjs

import { spawn } from 'node:child_process';
import net from 'node:net';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const SITES = [
  { key: 'example', url: 'https://example.com/' },
  { key: 'hackernews', url: 'https://news.ycombinator.com/' },
];

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[autocompat-both-live] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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

  for (const site of SITES) {
    // Direction 1: BiDi navigates, raw CDP reads.
    const bidiPage = await bidiBrowser.newPage();
    bidiPage.setDefaultTimeout(30_000);
    const t0 = Date.now();
    await bidiPage.goto(site.url, { timeout: 30_000 });
    const gotoMs = Date.now() - t0;
    const titleBidi = await bidiPage.title();
    const tree = bidiOk(await rawBidi.call('browsingContext.getTree', {}), 'getTree');
    const ctx = (tree.contexts ?? []).find((c) => c.url === site.url);
    let titleViaCdp = null;
    let bodyLenViaCdp = null;
    if (ctx) {
      const list = await jsonGet(cdpPort, '/json/list');
      const entry = (Array.isArray(list) ? list : []).find((e) => e.type === 'page' && e.id === ctx.context);
      if (entry?.webSocketDebuggerUrl) {
        const raw = rawClient(entry.webSocketDebuggerUrl, 'CDP-page');
        await raw.open;
        const r1 = await raw.call('Runtime.evaluate', { expression: 'document.title', returnByValue: true });
        titleViaCdp = r1.result?.result?.value;
        const r2 = await raw.call('Runtime.evaluate', { expression: 'document.body ? document.body.textContent.length : 0', returnByValue: true });
        bodyLenViaCdp = r2.result?.result?.value;
        raw.ws.close();
      }
    }
    check(`(${site.key}) BiDi-navigated page readable via raw CDP Runtime.evaluate`,
      titleViaCdp === titleBidi && typeof bodyLenViaCdp === 'number' && bodyLenViaCdp > 0,
      `bidi title=${JSON.stringify(titleBidi)} cdp title=${JSON.stringify(titleViaCdp)} bodyLen=${bodyLenViaCdp} gotoMs=${gotoMs}`);
    await bidiPage.close();

    // Direction 2: CDP (Playwright's own page) navigates, raw BiDi reads.
    const cdpPage = await cdpContext.newPage();
    await cdpPage.goto(site.url, { timeout: 30_000 });
    const titleCdp = await cdpPage.title();
    const tree2 = bidiOk(await rawBidi.call('browsingContext.getTree', {}), 'getTree');
    const ctx2 = (tree2.contexts ?? []).find((c) => c.url === site.url);
    let titleViaBidi = null;
    if (ctx2) {
      const r = bidiOk(await rawBidi.call('script.evaluate', {
        expression: 'document.title', target: { context: ctx2.context }, awaitPromise: true,
      }), 'script.evaluate');
      titleViaBidi = r.result?.type === 'string' ? r.result.value : undefined;
    }
    check(`(${site.key}) CDP-navigated page readable via raw BiDi script.evaluate`,
      titleViaBidi === titleCdp, `cdp title=${JSON.stringify(titleCdp)} bidi title=${JSON.stringify(titleViaBidi)}`);
    await cdpPage.close();
  }
  rawBidi.ws.close();
  try { await Promise.race([bidiBrowser.close(), sleep(3000)]); } catch { /* socket dies with server */ }
} catch (error) {
  console.error(`[autocompat-both-live] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (server.exitCode === null) server.kill('SIGTERM');
  await waitForExit(server, 5000);
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
