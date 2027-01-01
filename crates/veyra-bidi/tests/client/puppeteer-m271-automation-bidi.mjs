// Gate M271 (BiDi): SW subresources + print + setBypassCSP.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const hits = {};
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP4z8DwHwyBNBAw/AcAR8oI+ItOQ4UAAAAASUVORK5CYII=', 'base64');
const SW = `
const dests = [];
self.addEventListener('activate', e => { e.waitUntil(clients.claim()); });
self.addEventListener('fetch', e => {
  const u = new URL(e.request.url);
  dests.push(u.pathname + ':' + e.request.destination);
  if (u.pathname === '/sub.js') e.respondWith(new Response("window.__sub='sw-script'", {headers:{'content-type':'text/javascript'}}));
  else if (u.pathname === '/dyn.js') e.respondWith(new Response("window.__dyn='sw-dyn'", {headers:{'content-type':'text/javascript'}}));
  else if (u.pathname === '/sub.css') e.respondWith(new Response('body { color: rgb(9, 8, 7); }', {headers:{'content-type':'text/css'}}));
  else if (u.pathname === '/img.png') e.respondWith(fetch('/real.png'));
  else if (u.pathname === '/dests') e.respondWith(new Response(dests.join(','), {headers:{'content-type':'text/plain'}}));
});
`;
const PAGE = `<!doctype html><title>M271</title><link rel=stylesheet href=/sub.css>
<script src=/sub.js></script><script src=/plain.js></script>
<body><h1 id=v>m271</h1><img id=im src=/img.png></body>`;
const CSP_PAGE = `<!doctype html><title>CSP</title><script src=/plain.js></script><body><h1>csp</h1></body>`;
const srv = http.createServer((req, res) => {
  hits[req.url] = (hits[req.url] || 0) + 1;
  const send = (type, body, extra = {}) => { res.writeHead(200, { 'content-type': type, ...extra }); res.end(body); };
  if (req.url === '/sw.js') send('text/javascript', SW);
  else if (req.url === '/sub.js') send('text/javascript', "window.__sub='network'");
  else if (req.url === '/dyn.js') send('text/javascript', "window.__dyn='network'");
  else if (req.url === '/plain.js') send('text/javascript', "window.__plain='network'");
  else if (req.url === '/sub.css') send('text/css', 'body { color: rgb(1, 2, 3); }');
  else if (req.url === '/img.png' || req.url === '/real.png') send('image/png', PNG);
  else if (req.url === '/csp') send('text/html', CSP_PAGE, { 'content-security-policy': "script-src 'none'" });
  else send('text/html', PAGE);
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' });
const page = await browser.newPage(); page.setDefaultTimeout(60000);
// Raw BiDi connection for print/setBypassCSP.
const ws = new WebSocket(endpoint);
let nextId = 1; const pending = new Map();
ws.onmessage = msg => { const v = JSON.parse(msg.data); if (v.type === 'event') return; const e = pending.get(v.id); if (e) { pending.delete(v.id); e(v); } };
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; setTimeout(() => reject(new Error('ws timeout')), 10000); });
const send = (method, params) => new Promise(resolve => { const id = nextId++; pending.set(id, resolve); ws.send(JSON.stringify({ id, method, params })); });
await send('session.new', { capabilities: {} });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m271] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
try {
  await page.goto(origin + '/');
  await new Promise(r => setTimeout(r, 300));
  await runCheck('1 register + controller', async () => page.evaluate(async () => {
    const reg = await navigator.serviceWorker.register('/sw.js');
    await navigator.serviceWorker.ready;
    return { ok: !!reg.active && !!navigator.serviceWorker.controller, state: reg.active?.state };
  }));
  for (const k of Object.keys(hits)) delete hits[k];
  await page.goto(origin + '/');
  await new Promise(r => setTimeout(r, 500));
  await runCheck('2 script subresource via SW', async () => {
    const v = await page.evaluate(() => window.__sub);
    return { ok: v === 'sw-script' && !hits['/sub.js'], v, hits: hits['/sub.js'] || 0 };
  });
  await runCheck('3 stylesheet subresource via SW', async () => {
    const v = await page.evaluate(() => getComputedStyle(document.body).color);
    return { ok: (v === 'rgb(9, 8, 7)' || v === '#090807') && !hits['/sub.css'], v, hits: hits['/sub.css'] || 0 };
  });
  await runCheck('4 image subresource via SW', async () => {
    const v = await page.evaluate(() => document.getElementById('im').naturalWidth);
    return { ok: v === 2 && !hits['/img.png'], v, hits: hits['/img.png'] || 0 };
  });
  await runCheck('5 dynamic script via SW', async () => {
    await page.evaluate(() => { const s = document.createElement('script'); s.src = '/dyn.js'; document.body.appendChild(s); });
    await page.waitForFunction(() => window.__dyn, null, { timeout: 10000 }).catch(() => {});
    const v = await page.evaluate(() => window.__dyn);
    return { ok: v === 'sw-dyn' && !hits['/dyn.js'], v, hits: hits['/dyn.js'] || 0 };
  });
  await runCheck('6 destinations + fallthrough', async () => {
    const dests = await page.evaluate(async () => (await fetch('/dests')).text());
    const plain = await page.evaluate(() => window.__plain);
    return {
      ok: dests.includes('/sub.js:script') && dests.includes('/sub.css:style') &&
        dests.includes('/img.png:image') && plain === 'network' && hits['/plain.js'] >= 1,
      dests, plain,
    };
  });
  const tree = await send('browsingContext.getTree', {});
  const ctx = tree.result.contexts.find(c => c.url.startsWith(origin))?.context;
  await runCheck('7 print returns real PDF', async () => {
    const r = await send('browsingContext.print', { context: ctx, background: true });
    const pdf = r.result?.data ? Buffer.from(r.result.data, 'base64') : Buffer.alloc(0);
    const bad = await send('browsingContext.print', { context: ctx, scale: 5 });
    return {
      ok: pdf.subarray(0, 5).toString() === '%PDF-' && pdf.includes('/Subtype /Image') &&
        pdf.includes('%%EOF') && pdf.length > 1000 && bad.error === 'invalid argument',
      len: pdf.length, head: pdf.subarray(0, 5).toString(), badError: bad.error,
    };
  });
  await runCheck('8 setBypassCSP off: CSP blocks script', async () => {
    await page.goto(origin + '/csp');
    await new Promise(r => setTimeout(r, 500));
    const v = await page.evaluate(() => window.__plain);
    return { ok: v === undefined, v: String(v) };
  });
  await runCheck('9 setBypassCSP on: script runs; invalid rejected', async () => {
    const bad = await send('browsingContext.setBypassCSP', { context: ctx, bypass: 'yes' });
    const set = await send('browsingContext.setBypassCSP', { context: ctx, bypass: true });
    await page.goto(origin + '/csp');
    await new Promise(r => setTimeout(r, 500));
    const v = await page.evaluate(() => window.__plain);
    await send('browsingContext.setBypassCSP', { context: ctx, bypass: null });
    return { ok: v === 'network' && set.type === 'success' && bad.error === 'invalid argument', v, badError: bad.error };
  });
} finally {
  ws.close();
  await browser.close().catch(() => {});
  proc.kill('SIGKILL');
  srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m271] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 9 ? 0 : 1);
