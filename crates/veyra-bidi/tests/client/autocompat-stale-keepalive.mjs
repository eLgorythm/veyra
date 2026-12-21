// Automation-compat audit, Finding 2 repro (testing #2).
// Deterministic stale keep-alive pool reuse: after an idle gap the
// FIRST navigation to the same host fails with
// `network error: I/O error: client error (SendRequest)`; a different
// host works immediately, and the immediate retry to the same host
// works. Two parts: (1) BiDi on `veyra both`, (2) CDP on plain
// `veyra devtools`. Idle gap 25 s (Node's fixture server closes idle
// keep-alive connections after 5 s; hyper's pool holds them with no
// configured idle timeout — client.rs:547 — and no retry on send).
// Exit 0 = the finding reproduced exactly as expected on both parts;
// exit 1 = anything else (summary JSON on stdout).
// Usage: node autocompat-stale-keepalive.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const IDLE_MS = 25_000;

const mkFixture = (title) => {
  const s = http.createServer((req, res) => {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html><html><head><title>${title}</title></head><body>hi</body></html>`);
  });
  return s;
};
const f1 = mkFixture('K1');
const f2 = mkFixture('K2');
await new Promise((r) => f1.listen(0, '127.0.0.1', r));
await new Promise((r) => f2.listen(0, '127.0.0.1', r));
const u1 = `http://127.0.0.1:${f1.address().port}/`;
const u2 = `http://127.0.0.1:${f2.address().port}/`;

const results = [];
const check = (name, cond, detail = '') => {
  results.push({ name, ok: !!cond, detail: cond ? '' : String(detail) });
  console.error(`[autocompat-stale-keepalive] ${cond ? 'PASS' : 'FAIL'} ${name}${cond ? '' : ': ' + detail}`);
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
    const timer = setTimeout(() => reject(new Error(`server did not print both ws URLs in 10s: ${serverErr}`)), 10_000);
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
    server.on('exit', (c) => { clearTimeout(timer); reject(new Error(`server exited early with code ${c}: ${serverErr}`)); });
  });
  return { server, bidiWs: urls.bidi };
}

let code = 0;
try {
  // Part 1 — BiDi on `veyra both`.
  const { server, bidiWs } = await startBoth();
  try {
    const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
    const page = await browser.newPage();
    await page.goto(u1, { timeout: 30_000 });
    check('(bidi) first goto succeeds', true);
    await sleep(IDLE_MS);
    let failedAsExpected = false;
    try {
      const page2 = await browser.newPage();
      await page2.goto(u1, { timeout: 30_000 });
    } catch (e) {
      failedAsExpected = String(e?.message ?? e).includes('SendRequest');
      check('(bidi) goto after 25 s idle fails with SendRequest', failedAsExpected, String(e?.message ?? e).slice(0, 160));
    }
    if (!failedAsExpected) check('(bidi) goto after 25 s idle fails with SendRequest', false, 'goto unexpectedly succeeded');
    const page3 = await browser.newPage();
    await page3.goto(u1, { timeout: 30_000 });
    check('(bidi) immediate retry to the same host succeeds', true);
    await browser.close().catch(() => {});
  } finally {
    if (server.exitCode === null) server.kill('SIGTERM');
    await waitForExit(server, 5000);
  }

  // Part 2 — CDP on plain `veyra devtools`.
  const server2 = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let out2 = '';
  server2.stdout.on('data', (d) => { out2 += d.toString(); });
  const port2 = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('no port in 10s')), 10_000);
    const on = () => {
      const m = out2.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    };
    server2.stdout.on('data', on); on();
  });
  try {
    const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port2}`, { timeout: 10_000 });
    const page = await browser.contexts()[0].newPage();
    await page.goto(u1, { timeout: 30_000 });
    check('(cdp) first goto succeeds', true);
    await sleep(IDLE_MS);
    let failedAsExpected = false;
    try {
      await page.goto(u1, { timeout: 30_000 });
    } catch (e) {
      failedAsExpected = String(e?.message ?? e).includes('SendRequest');
      check('(cdp) goto after 25 s idle fails with SendRequest', failedAsExpected, String(e?.message ?? e).slice(0, 160));
    }
    if (!failedAsExpected) check('(cdp) goto after 25 s idle fails with SendRequest', false, 'goto unexpectedly succeeded');
    await page.goto(u2, { timeout: 30_000 });
    check('(cdp) goto to a different host right after succeeds', true);
    await page.goto(u1, { timeout: 30_000 });
    check('(cdp) immediate retry to the same host succeeds', true);
    await browser.close().catch(() => {});
  } finally {
    if (server2.exitCode === null) server2.kill('SIGTERM');
    await waitForExit(server2, 5000);
  }
} catch (error) {
  console.error(`[autocompat-stale-keepalive] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  f1.close();
  f2.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
