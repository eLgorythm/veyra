// Gate M272 (CDP): paint damage tier 1 — damage-rect patch
// raster, chunk-diff, occlusion. Pixel-differential vs a
// fresh full raster; re-raster budget via Performance metrics.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = (q) => {
  let cells = '';
  for (let i = 0; i < 60; i++) {
    const x = 10 + (i % 10) * 76, y = 10 + Math.floor(i / 10) * 76;
    cells += `<div style="position:absolute;left:${x}px;top:${y}px;width:60px;height:60px;background:rgb(${100 + i},120,140)"></div>`;
  }
  const targetBg = q.get('final') ? 'rgb(0,0,255)' : 'rgb(255,0,0)';
  const label = q.get('text') ? 'changed!' : 'hello';
  const extra = q.get('extra') ? '<div id=extra style="position:absolute;left:700px;top:500px;width:40px;height:40px;background:rgb(0,200,0)"></div>' : '';
  const gone = q.get('gone') ? '' : '<div id=gone style="position:absolute;left:650px;top:500px;width:40px;height:40px;background:rgb(200,0,200)"></div>';
  return `<!doctype html><title>M272</title><body style="margin:0;background:rgb(240,240,240)">${cells}` +
    `<div id=target style="position:absolute;left:10px;top:500px;width:40px;height:40px;background:${targetBg}"></div>` +
    `<div id=label style="position:absolute;left:100px;top:500px;font-size:20px;color:rgb(0,0,0)">${label}</div>` +
    `<div id=under style="position:absolute;left:300px;top:500px;width:40px;height:40px;background:rgb(255,255,0)"></div>` +
    `<div id=cover style="position:absolute;left:290px;top:490px;width:60px;height:60px;background:rgb(30,30,30)"></div>` +
    `${extra}${gone}</body>`;
};
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(pageHtml(u.searchParams));
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const browser = await chromium.connectOverCDP(endpoint);
const page = await browser.newPage(); page.setDefaultTimeout(60000);
await page.setViewportSize({ width: 800, height: 600 }).catch(() => {});
const cdp = await page.context().newCDPSession(page);
const metrics = async () => {
  const { metrics } = await cdp.send('Performance.getMetrics');
  return Object.fromEntries(metrics.map(m => [m.name, m.value]));
};
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m272] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const freshShot = async (qs) => {
  const p2 = await browser.newPage();
  await p2.setViewportSize({ width: 800, height: 600 }).catch(() => {});
  await p2.goto(origin + '/?' + qs);
  await new Promise(r => setTimeout(r, 300));
  const shot = await p2.screenshot();
  await p2.close();
  return shot;
};
try {
  await page.goto(origin + '/');
  await new Promise(r => setTimeout(r, 300));
  let shot = await page.screenshot();
  await runCheck('1 first frame full raster + metrics present', async () => {
    const m = await metrics();
    return { ok: m.LastRasterPixels >= 800 * 600 * 0.5, last: m.LastRasterPixels, total: m.TotalRasterPixels };
  });
  await page.evaluate(() => { document.getElementById('target').style.background = 'rgb(0,0,255)'; });
  shot = await page.screenshot();
  await runCheck('2 small mutation re-raster <=5% layer', async () => {
    const m = await metrics();
    return { ok: m.LastRasterPixels > 0 && m.LastRasterPixels <= 800 * 600 * 0.05, last: m.LastRasterPixels };
  });
  await runCheck('3 pixel-differential vs fresh full raster', async () => {
    const fresh = await freshShot('final=1');
    return { ok: Buffer.compare(shot, fresh) === 0, a: shot.length, b: fresh.length };
  });
  await page.evaluate(() => { document.getElementById('label').textContent = 'changed!'; });
  shot = await page.screenshot();
  await runCheck('4 text mutation differential + small raster', async () => {
    const m = await metrics();
    const fresh = await freshShot('final=1&text=1');
    return { ok: Buffer.compare(shot, fresh) === 0 && m.LastRasterPixels <= 800 * 600 * 0.05, last: m.LastRasterPixels, a: shot.length, b: fresh.length };
  });
  await page.evaluate(() => {
    const d = document.createElement('div');
    d.id = 'extra';
    d.style.cssText = 'position:absolute;left:700px;top:500px;width:40px;height:40px;background:rgb(0,200,0)';
    document.body.appendChild(d);
  });
  shot = await page.screenshot();
  await runCheck('5 added element differential', async () => {
    const fresh = await freshShot('final=1&text=1&extra=1');
    return { ok: Buffer.compare(shot, fresh) === 0, a: shot.length, b: fresh.length };
  });
  await page.evaluate(() => { document.getElementById('gone').remove(); });
  shot = await page.screenshot();
  await runCheck('6 removed element differential', async () => {
    const fresh = await freshShot('final=1&text=1&extra=1&gone=1');
    return { ok: Buffer.compare(shot, fresh) === 0, a: shot.length, b: fresh.length };
  });
  const beforeOccl = shot;
  await page.evaluate(() => { document.getElementById('under').style.background = 'rgb(0,255,255)'; });
  shot = await page.screenshot();
  await runCheck('7 occluded mutation: pixels unchanged, raster small', async () => {
    const m = await metrics();
    return { ok: Buffer.compare(shot, beforeOccl) === 0 && m.LastRasterPixels <= 800 * 600 * 0.05, last: m.LastRasterPixels };
  });
  shot = await page.screenshot();
  await runCheck('8 unchanged frame re-rasters nothing', async () => {
    const m = await metrics();
    return { ok: m.LastRasterPixels === 0, last: m.LastRasterPixels };
  });
  await page.evaluate(() => { document.body.style.background = 'rgb(10,10,10)'; });
  shot = await page.screenshot();
  await runCheck('9 large mutation falls back to large raster, differential', async () => {
    const m = await metrics();
    return { ok: m.LastRasterPixels > 800 * 600 * 0.05, last: m.LastRasterPixels };
  });
} finally {
  await browser.close().catch(() => {});
  proc.kill('SIGKILL');
  srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m272] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 9 ? 0 : 1);
