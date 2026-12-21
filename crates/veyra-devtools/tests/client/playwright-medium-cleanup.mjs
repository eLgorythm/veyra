// Gate M220 Medium cleanup (Playwright CDP).
import { chromium } from 'playwright-core';

import http from 'node:http';
import zlib from 'node:zlib';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const seen = { ae: '', wsCookie: '', varyHits: 0 };
const bigScript = '/*' + 'x'.repeat(1200000) + '*/ window.__big = 42;';
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://127.0.0.1');
  const html = (body, extra = {}) => { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store', ...extra }); res.end(body); };
  if (u.pathname === '/gzip') {
    seen.ae = req.headers['accept-encoding'] || '';
    const body = zlib.gzipSync('<!doctype html><title>GZ</title><p id="g">zipped</p>');
    res.writeHead(200, { 'content-type': 'text/html', 'content-encoding': 'gzip', 'cache-control': 'no-store' });
    res.end(body); return;
  }
  if (u.pathname === '/echo') {
    let data = ''; req.on('data', (c) => { data += c; }); req.on('end', () => {
      res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
      res.end(JSON.stringify({ origin: req.headers.origin || '', referer: req.headers.referer || '', method: req.method }));
    }); return;
  }
  if (u.pathname === '/vary') {
    seen.varyHits += 1;
    res.writeHead(200, { 'content-type': 'text/plain', 'cache-control': 'max-age=60', 'vary': 'Accept-Language' });
    res.end('lang=' + (req.headers['accept-language'] || 'none')); return;
  }
  if (u.pathname === '/redir') {
    const n = Number(u.searchParams.get('n') || '0');
    if (n > 0) { res.writeHead(302, { location: '/redir?n=' + (n - 1) }); res.end(); return; }
    html('<!doctype html><title>REDIR</title><p>landed</p>'); return;
  }
  if (u.pathname === '/big.js') { res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' }); res.end(bigScript); return; }
  if (u.pathname === '/frame-plain') { res.writeHead(200, { 'content-type': 'text/plain', 'cache-control': 'no-store' }); res.end('<b id="x">plain</b>'); return; }
  if (u.pathname === '/frame-404') { res.writeHead(404, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end('<!doctype html><p id="y">notfound</p>'); return; }
  if (u.pathname === '/set-cookie') { html('<!doctype html><title>SC</title>', { 'set-cookie': 'm220=wscookie; Path=/' }); return; }
  if (u.pathname === '/target') { html('<!doctype html><title>TARGET</title><p>t</p>'); return; }
  html('<!doctype html><title>HOME</title><iframe id="fp" src="/frame-plain"></iframe><iframe id="f4" src="/frame-404"></iframe>');
});
srv.on('upgrade', (req, socket) => {
  seen.wsCookie = req.headers.cookie || '';
  socket.write('HTTP/1.1 426 Upgrade Required\r\n\r\n'); socket.destroy();
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const port = srv.address().port;
const origin = `http://127.0.0.1:${port}`;
const results = [];
const runCheck = async (name, fn) => {
  try { const r = await fn(); results.push({ name, ok: r?.ok === true }); console.error(`[medium-cleanup] ${r?.ok ? 'PASS' : 'FAIL'} ${name}`); }
  catch (e) { results.push({ name, ok: false }); console.error(`[medium-cleanup] FAIL ${name}: ${e?.message ?? e}`); }
};
let code = 0;

const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; }); proc.stderr.on('data', (d) => { err += d; });
const endpoint = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error('no endpoint: ' + err)), 10000);
  const check = () => { const m = out.match(/listening on 127\.0\.0\.1:(\d+)/); if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50); };
  check();
});
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${endpoint}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30000);

  await page.goto(origin + '/');
  const ev = (expr, arg) => page.evaluate(expr, arg);
  await runCheck('1 gzip document decoded + Accept-Encoding sent', async () => {
    await page.goto(origin + '/gzip');
    const t = await ev(() => document.title + ':' + document.getElementById('g').textContent);
    return { ok: t === 'GZ:zipped' && seen.ae.includes('gzip') };
  });
  await runCheck('2 same-origin POST carries Origin + Referer', async () => {
    await page.goto(origin + '/');
    const r = await ev(async () => { const resp = await fetch('/echo', { method: 'POST', body: 'x' }); return resp.json(); });
    return { ok: r.origin === origin && r.referer.startsWith(origin) };
  });
  await runCheck('3 cache Vary variant is not served wrong', async () => {
    const a = await ev(async () => (await fetch('/vary', { headers: { 'accept-language': 'en' } })).text());
    const b = await ev(async () => (await fetch('/vary', { headers: { 'accept-language': 'id' } })).text());
    return { ok: a === 'lang=en' && b === 'lang=id' };
  });
  await runCheck('4 redirect chain of 8 hops lands', async () => {
    await page.goto(origin + '/redir?n=8');
    return { ok: await ev(() => document.title) === 'REDIR' };
  });
  await runCheck('5 script over 1MiB executes', async () => {
    await page.goto(origin + '/');
    const v = await ev(async () => { await new Promise((resolve, reject) => { const s = document.createElement('script'); s.src = '/big.js'; s.onload = resolve; s.onerror = reject; document.head.appendChild(s); }); return window.__big; });
    return { ok: v === 42 };
  });
  await runCheck('6 frame text/plain not parsed as HTML, 404 HTML loads', async () => {
    await page.goto(origin + '/');
    await new Promise((r) => setTimeout(r, 300));
    const r = await ev(() => ({
      plain: document.getElementById('fp').contentDocument?.getElementById('x') != null,
      nf: document.getElementById('f4').contentDocument?.getElementById('y')?.textContent || '',
    }));
    return { ok: r.plain === false && r.nf === 'notfound' };
  });
  await runCheck('7 data: base64 document loads', async () => {
    const b64 = Buffer.from('<!doctype html><title>B64</title><p id="b">ok</p>').toString('base64');
    await page.goto('data:text/html;base64,' + b64);
    return { ok: await ev(() => document.title) === 'B64' };
  });
  await runCheck('8 bare host:port address resolves', async () => {
    await page.goto(`127.0.0.1:${port}/target`);
    return { ok: await ev(() => document.title) === 'TARGET' };
  });
  await runCheck('9 WebSocket handshake carries cookies', async () => {
    await page.goto(origin + '/set-cookie');
    await ev((o) => { try { new WebSocket(o.replace('http', 'ws') + '/ws'); } catch (e) {} }, origin);
    await new Promise((r) => setTimeout(r, 700));
    return { ok: seen.wsCookie.includes('m220=wscookie') };
  });

  await runCheck('10 Page.navigate failure is errorText result', async () => {
    const cdp = await ctx.newCDPSession(page);
    const r = await cdp.send('Page.navigate', { url: 'http://127.0.0.1:1/' });
    return { ok: typeof r.errorText === 'string' && r.errorText.startsWith('net::ERR_') };
  });
} catch (e) { console.error('[medium-cleanup] fatal', e); code = 1; }
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ ok: passed === 10 && code === 0, passed, total: 10, results }));
proc.kill(); srv.close();
process.exit(passed === 10 && code === 0 ? 0 : 1);
