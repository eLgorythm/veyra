// Gate: Playwright 1.66 background page (M192, CDP).
// newPage({background:true}) must not steal foreground:
// observable = document.visibilityState/document.hidden.
// Usage: node playwright-background-page.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const server = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>${req.url}</title><body>${req.url}<script>window.__visAtLoad=document.visibilityState;</script></body>`);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${server.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => { const m = out.match(/listening on 127\.0\.0\.1:(\d+)/); if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50); };
  check();
});
const results = [];
const record = (name, ok, detail) => { results.push({ name, ok }); console.error(`[bg-page] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
const vis = (page) => page.evaluate(() => ({ vs: document.visibilityState, hidden: document.hidden, atLoad: window.__visAtLoad })).catch((e) => ({ error: e.message }));
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const a = await ctx.newPage(); a.setDefaultTimeout(30_000);
  await a.goto(origin + '/a');
  let va = await vis(a);
  record('1 foreground page visible', va.vs === 'visible' && va.hidden === false, JSON.stringify(va));

  const b = await ctx.newPage({ background: true }); b.setDefaultTimeout(30_000);
  await b.goto(origin + '/b');
  const vb = await vis(b); va = await vis(a);
  record('2 background page hidden (incl. at load)', vb.vs === 'hidden' && vb.hidden === true && vb.atLoad === 'hidden', JSON.stringify(vb));
  record('3 foreground page stays visible', va.vs === 'visible' && va.hidden === false, JSON.stringify(va));
  record('4 background page functional', (await b.evaluate(() => document.title).catch(() => '')) === '/b', '');

  await b.bringToFront(); await sleep(200);
  const vb2 = await vis(b); const va2 = await vis(a);
  record('5 bringToFront background -> visible, other hidden', vb2.vs === 'visible' && va2.vs === 'hidden', JSON.stringify({ vb2, va2 }));

  await a.bringToFront(); await sleep(200);
  record('6 bringToFront back flips again', (await vis(a)).vs === 'visible' && (await vis(b)).vs === 'hidden', '');

  const c = await ctx.newPage(); await c.goto(origin + '/c');
  record('7 plain newPage steals foreground', (await vis(c)).vs === 'visible' && (await vis(a)).vs === 'hidden', '');
  record('8 pages() lists all', ctx.pages().length >= 3, String(ctx.pages().length));
  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
}
proc.kill(); server.close();
const passed = results.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok).map((r) => r.name);
console.log(JSON.stringify({ ok: failed.length === 0, passed, failed }));
process.exit(failed.length === 0 ? 0 : 1);
