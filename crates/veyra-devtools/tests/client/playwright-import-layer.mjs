// Gate M219 @import supports/layer + dynamic style (Playwright CDP).
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const hits = { no: 0 };
const mainCss = `@layer low, high;
@import url('/imp-layer.css') layer(low);
@import url('/imp-sup.css') supports((display: grid));
@import url('/imp-no.css') supports((nope-prop: x));
@layer high { #i { color: #444444; } }
#u { color: #555555; }
@layer high { #u { color: #666666; } }`;
const fixtureHtml = `<!doctype html><html><head><title>G</title><link rel="stylesheet" href="/main.css"><style>@layer a, b; @layer a { #imp { color: #111111 !important; } } @layer b { #imp { color: #222222 !important; } }</style></head><body><div id="i">i</div><div id="s">s</div><div id="n">n</div><div id="u">u</div><div id="imp">imp</div><div id="dyn">dyn</div><div id="d">d</div></body></html>`;
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://127.0.0.1');
  const css = { '/main.css': mainCss, '/imp-layer.css': '#i { color: #111111; }', '/imp-sup.css': '#s { color: #222222; }', '/imp-no.css': '#n { color: #333333; }', '/dyn.css': '#d { color: #070809; }' }[u.pathname];
  if (u.pathname === '/imp-no.css') hits.no += 1;
  if (css) { res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'no-store' }); res.end(css); return; }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end(fixtureHtml);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;

const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const endpoint = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error('no endpoint: ' + err)), 10000);
  const check = () => { const m = out.match(/listening on 127\.0\.0\.1:(\d+)/); if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50); };
  check();
});
const results = [];
const runCheck = async (name, fn) => {
  try { const r = await fn(); results.push({ name, ok: r?.ok === true }); console.error(`[import-layer] ${r?.ok ? 'PASS' : 'FAIL'} ${name}`); }
  catch (e) { results.push({ name, ok: false }); console.error(`[import-layer] FAIL ${name}: ${e?.message ?? e}`); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${endpoint}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30000);
  await page.goto(origin + '/');
  const ev = (expr, arg) => page.evaluate(expr, arg);

  const col = (id) => ev((i) => getComputedStyle(document.getElementById(i)).getPropertyValue('color'), id);
  await runCheck('1 import layer(low) loses to later @layer high', async () => ({ ok: await col('i') === '#444444' }));
  await runCheck('2 import supports(true) applies', async () => ({ ok: await col('s') === '#222222' }));
  await runCheck('3 import supports(false) skipped, never fetched', async () => ({ ok: await col('n') === '#000000' && hits.no === 0 }));
  await runCheck('4 unlayered beats layered', async () => ({ ok: await col('u') === '#555555' }));
  await runCheck('5 important layer order reversed', async () => ({ ok: await col('imp') === '#111111' }));
  await runCheck('6 dynamic style insertion restyles same-evaluate', async () => ({ ok: await ev(() => { const st = document.createElement('style'); st.textContent = '#dyn { color: #010203; }'; document.head.appendChild(st); window.__dyn = st; return getComputedStyle(document.getElementById('dyn')).getPropertyValue('color'); }) === '#010203' }));
  await runCheck('7 dynamic style update + remove restyle', async () => { await ev(() => { window.__dyn.textContent = '#dyn { color: #040506; }'; }); const upd = await col('dyn'); await ev(() => window.__dyn.remove()); const rem = await col('dyn'); return { ok: upd === '#040506' && rem === '#000000' }; });
  await runCheck('8 dynamic style @import layer+supports applies', async () => { await ev(() => { const st = document.createElement('style'); st.textContent = "@import url('/dyn.css') layer(dyn) supports((display: grid));"; document.head.appendChild(st); }); return { ok: await col('d') === '#070809' }; });

} catch (e) { console.error('[import-layer] fatal', e); code = 1; }
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ ok: passed === 8 && code === 0, passed, total: 8, results }));
proc.kill(); srv.close();
process.exit(passed === 8 && code === 0 ? 0 : 1);
