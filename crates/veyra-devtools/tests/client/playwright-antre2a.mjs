// M203 ANTRE-2 batch A gate (Playwright CDP). Twin: puppeteer-antre2a-bidi.mjs.
import { chromium } from 'playwright-core';

import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const hits = {};
const hit = (k) => { hits[k] = (hits[k] || 0) + 1; };
const srv = http.createServer((req, res) => {
  const u = req.url;
  if (u.startsWith('/count')) { hit('count'); res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); return res.end('<body>count</body>'); }
  if (u.startsWith('/nav')) { hit('nav'); res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); return res.end('<body>nav</body>'); }
  if (u.startsWith('/css-deep')) { const deep = '@media all{'.repeat(5000) + 'body{color:red}' + '}'.repeat(5000);
    const calc = 'body{width:calc('.repeat(1) + '1px + '.repeat(2000) + '1px' + ')'.repeat(1) + '}';
    res.writeHead(200, {'content-type':'text/html'}); return res.end(`<head><title>deep</title><style>${deep}${calc}</style></head><body>x</body>`); }
  if (u.startsWith('/raster')) { let inner = '<div style="width:50px;height:50px;background:red"></div>';
    for (let i = 0; i < 2000; i++) inner = `<div style="opacity:0.99">${inner}</div>`;
    res.writeHead(200, {'content-type':'text/html'});
    return res.end(`<body style="margin:0"><div style="width:100000px;height:100000px;background-image:linear-gradient(red,red);background-size:1px 1px;background-repeat:repeat"></div>${inner}</body>`); }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<body>main</body>');
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const port = srv.address().port;
const origin = `http://127.0.0.1:${port}`;
const localOrigin = `http://localhost:${port}`;
const results = [];
const record = (name, ok, detail = '') => { results.push({ name, ok: !!ok });
  console.error(`[antre2a] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
const runCheck = async (name, fn) => { try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let code = 0;

const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; }); proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => { const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50); };
  check();
});
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30_000);
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 clipboard cross-origin read blocked', async () => {
    await page.goto(origin + '/main'); await sleep(200);
    await ev(async () => { await navigator.clipboard.writeText('secret-a'); });
    await page.goto(localOrigin + '/main'); await sleep(200);
    const v = await ev(async () => { try { return 'read:' + await navigator.clipboard.readText(); } catch (e) { return e.name; } });
    return { ok: v === 'NotAllowedError', v };
  });
  await runCheck('2 clipboard same-origin read works (control)', async () => {
    await page.goto(origin + '/main'); await sleep(200);
    const v = await ev(async () => { await navigator.clipboard.writeText('mine'); return await navigator.clipboard.readText(); });
    return { ok: v === 'mine', v };
  });
  await runCheck('3 reload coalesce', async () => {
    await page.goto(origin + '/count'); await sleep(200);
    const before = hits.count || 0;
    await ev(() => { for (let i = 0; i < 50; i++) location.reload(); }).catch(() => {});
    await sleep(1500);
    const delta = (hits.count || 0) - before;
    return { ok: delta >= 1 && delta <= 3, delta };
  });
  await runCheck('4 navigate queue cap, final destination wins', async () => {
    await page.goto(origin + '/main'); await sleep(200);
    const before = hits.nav || 0;
    await ev((o) => { for (let i = 0; i < 50; i++) location.href = o + '/nav?n=' + i; }, origin).catch(() => {});
    await sleep(2000);
    const delta = (hits.nav || 0) - before;
    const url = page.url();
    return { ok: delta <= 18 && url.includes('n=49'), delta, url };
  });
  await runCheck('5 history cap 1000', async () => {
    await page.goto(origin + '/main'); await sleep(200);
    const v = await ev(() => { let err = '';
      try { for (let i = 0; i < 1100; i++) history.pushState({}, '', '/h' + i); } catch (e) { err = e.name; }
      return history.length + '|' + err; });
    const len = Number(v.split('|')[0]);
    return { ok: len <= 1000, v };
  });
  await runCheck('6 blob URL cross-origin fetch blocked, same-origin ok', async () => {
    await ev(() => { document.body.innerHTML = ''; }).catch(() => {});
    await page.goto(origin + '/main'); await sleep(200);
    const blobUrl = await ev(() => URL.createObjectURL(new Blob(['blobsecret'], { type: 'text/plain' })));
    const same = await ev(async (u) => { try { return await (await fetch(u)).text(); } catch (e) { return 'ERR'; } }, blobUrl);
    await ev((u) => { location.href = u; }, localOrigin + '/main').catch(() => {}); await sleep(1500);
    const cross = await ev(async (u) => { try { return await (await fetch(u)).text(); } catch (e) { return 'ERR'; } }, blobUrl);
    return { ok: same === 'blobsecret' && cross === 'ERR', same, cross, blobUrl };
  });
  await runCheck('7 CSS recursion bounded, page survives', async () => {
    await page.goto(origin + '/css-deep'); await sleep(500);
    const v = await ev(() => document.title + '|' + getComputedStyle(document.body).color);
    return { ok: v.startsWith('deep|'), v };
  });
  await runCheck('8 background repeat huge + nested opacity screenshot completes', async () => {
    await page.goto(origin + '/raster'); await sleep(300);
    const shot = await page.screenshot();
    return { ok: shot.length > 100, len: shot.length };
  });
  await runCheck('9 M9 isSecureContext unified about:blank', async () => {
    await page.goto('about:blank'); await sleep(300);
    const v = await ev(() => [window.isSecureContext, typeof crypto.subtle, typeof crypto.randomUUID].join('|'));
    return { ok: v === 'true|object|function', v };
  });
  await runCheck('10 blob URL cap', async () => {
    await page.goto(origin + '/main'); await sleep(200);
    const v = await ev(() => { let n = 0, err = '';
      try { for (let i = 0; i < 10050; i++) { URL.createObjectURL(new Blob(['x'])); n++; } } catch (e) { err = e.name; }
      return n + '|' + err; });
    const n = Number(v.split('|')[0]);
    return { ok: n <= 10000, v };
  });

  await runCheck('11 frame cap 128', async () => {
    await page.goto(origin + '/main'); await sleep(200);
    const v = await ev(() => { let live = 0, dead = 0;
      for (let i = 0; i < 200; i++) { const f = document.createElement('iframe'); f.src = 'about:blank'; document.body.appendChild(f);
        if (f.contentWindow) live++; else dead++; }
      return live + '|' + dead; });
    const [live, dead] = v.split('|').map(Number);
    return { ok: live <= 128 && dead >= 72, v };
  });
  await browser.close();

} catch (e) { console.error(`[antre2a] ERROR ${e.message}`); code = 1; }
finally { proc.kill(); srv.close(); }
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, total: results.length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
