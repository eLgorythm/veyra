// Gate M218 offline emulation (Playwright CDP setOffline).
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end('<!doctype html><title>G</title><body>page</body>'); });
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
  try { const r = await fn(); results.push({ name, ok: r?.ok === true }); console.error(`[offline] ${r?.ok ? 'PASS' : 'FAIL'} ${name}`); }
  catch (e) { results.push({ name, ok: false }); console.error(`[offline] FAIL ${name}: ${e?.message ?? e}`); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${endpoint}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  const setOff = (v) => ctx.setOffline(v);
  page.setDefaultTimeout(30000);
  await page.goto(origin + '/');

  const ev = (expr, arg) => page.evaluate(expr, arg);
  await ev(() => { window.__ev = []; addEventListener('offline', () => window.__ev.push('offline')); addEventListener('online', () => window.__ev.push('online')); });
  await runCheck('1 navigator.onLine true default', async () => ({ ok: await ev(() => navigator.onLine === true) }));
  await runCheck('2 setOffline true -> onLine false', async () => { await setOff(true); return { ok: await ev(() => navigator.onLine === false) }; });
  await runCheck('3 offline event fired', async () => ({ ok: await ev(() => window.__ev.includes('offline')) }));
  await runCheck('4 fetch rejects offline', async () => ({ ok: await ev(async () => { try { await fetch('/x'); return false; } catch { return true; } }) }));
  await runCheck('5 XHR errors offline', async () => ({ ok: await ev(() => new Promise((res) => { const x = new XMLHttpRequest(); x.open('GET', '/x'); x.onload = () => res(false); x.onerror = () => res(true); x.send(); setTimeout(() => res(false), 5000); })) }));
  await runCheck('6 goto fails offline', async () => { try { await page.goto(origin + '/other', { timeout: 10000 }); return { ok: false }; } catch { return { ok: true }; } });
  await runCheck('7 setOffline false -> onLine true + online event', async () => { await setOff(false); return { ok: await ev(() => navigator.onLine === true && window.__ev.includes('online')) }; });
  await runCheck('8 fetch ok again online', async () => ({ ok: await ev(async () => (await fetch('/x')).ok) }));

} catch (e) { console.error('[offline] fatal', e); code = 1; }
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ ok: passed === 8 && code === 0, passed, total: 8, results }));
proc.kill(); srv.close();
process.exit(passed === 8 && code === 0 ? 0 : 1);
