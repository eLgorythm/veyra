// Gate: Target.activateTarget kedalaman (Playwright CDP) (T9-06).
// Twin konsep: puppeteer-background-page-bidi.mjs (jalur BiDi).
// Usage: node playwright-activate-target-depth.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>${req.url}</title><body>${req.url}<script>window.__visAtLoad=document.visibilityState;</script></body>`);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[activate-depth] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const a = await ctx.newPage(); a.setDefaultTimeout(30_000);
  await a.goto(origin + '/a');
  const b = await ctx.newPage({ background: true }); b.setDefaultTimeout(30_000);
  await b.goto(origin + '/b');
  const cdp = await browser.newBrowserCDPSession();
  const targets = await cdp.send('Target.getTargets');
  const bId = targets.targetInfos.find((t) => t.url.endsWith('/b'))?.targetId;
  const vis = (p) => p.evaluate(() => document.visibilityState).catch((e) => 'err:' + e.message);
  const tryActivate = async (params) => {
    try { await cdp.send('Target.activateTarget', params); return 'ok'; }
    catch (e) { return e.message; }
  };

  await runCheck('1 activateTarget background -> visible, foreground hidden', async () => {
    const r = await tryActivate({ targetId: bId });
    await sleep(250);
    const vb = await vis(b); const va = await vis(a);
    return { ok: r === 'ok' && vb === 'visible' && va === 'hidden', r, vb, va };
  });
  await runCheck('2 activateTarget target sudah foreground = ok idempoten', async () => {
    const r = await tryActivate({ targetId: bId });
    await sleep(250);
    const vb = await vis(b);
    return { ok: r === 'ok' && vb === 'visible', r, vb };
  });
  await runCheck('3 PIN activateTarget id tak dikenal error bentuknya', async () => {
    const r = await tryActivate({ targetId: 'nope-123' });
    return { ok: r.includes('activateTarget needs targetId'), r };
  });
  await runCheck('4 activateTarget tanpa targetId error', async () => {
    const r = await tryActivate({});
    return { ok: r.includes('activateTarget needs targetId'), r };
  });
  await runCheck('5 close foreground -> page lain visible lagi', async () => {
    await b.close();
    await sleep(350);
    const va = await vis(a);
    return { ok: va === 'visible', va };
  });
  await runCheck('6 activateTarget target tertutup error No target', async () => {
    const r = await tryActivate({ targetId: bId });
    return { ok: r.includes('No target with given id'), r };
  });
  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
