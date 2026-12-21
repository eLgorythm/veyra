// Gate M215 (Playwright CDP): picture/source + devicePixelRatio.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const hits = [];
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII=', 'base64');
const srv = http.createServer((req, res) => {
  hits.push(req.url);
  if (req.url.endsWith('.png') || req.url.endsWith('.jxl')) { res.writeHead(200, {'content-type':'image/png'}); return res.end(PNG); }
  res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'});
  res.end(`<!doctype html><body>
  <picture id="pic">
    <source type="image/jxl" srcset="/j.jxl">
    <source id="snarrow" media="(max-width: 600px)" srcset="/small.png 1x, /small2.png 2x">
    <source srcset="/big.png">
    <img id="pimg" src="/fallback.png">
  </picture>
  <img id="ximg" src="/a1.png" srcset="/a1.png 1x, /a2.png 2x">
  <picture><img id="late" src="/late-fallback.png"><source srcset="/late.png"></picture>
  </body>`);
});

await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; }); proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => { const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50); };
  check();
});
const results = [];
const record = (name, ok, detail='') => { results.push({name, ok:!!ok}); console.error(`[picture-dpr] ${ok?'PASS':'FAIL'} ${name}${ok?'':': '+detail}`); };
const runCheck = async (name, fn) => { try { const r = await fn(); record(name, r?.ok===true, JSON.stringify(r)); } catch(e) { record(name,false,String(e?.message??e)); } };
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  page.setDefaultTimeout(15_000);
  await page.setViewportSize({width:500,height:600});
  await page.goto(origin + '/'); await page.waitForTimeout(700);
  await runCheck('1 dpr default 1 + picture media narrow', async () => {
    const v = await page.evaluate(() => [window.devicePixelRatio, document.getElementById('pimg').currentSrc]);
    return { ok: v[0]===1 && v[1].endsWith('/small.png'), v };
  });
  await runCheck('2 source/picture IDL + type skip', async () => {
    const v = await page.evaluate(() => { const s=document.getElementById('snarrow');
      return [s instanceof HTMLSourceElement, document.getElementById('pic') instanceof HTMLPictureElement,
        s.media, s.srcset.includes('small2'), document.querySelector('source').type]; });
    return { ok: v[0]&&v[1]&&v[2].includes('max-width')&&v[3]&&v[4]==='image/jxl', v };
  });
  await runCheck('3 network: small fetched, jxl/big not', async () =>
    ({ ok: hits.includes('/small.png') && !hits.includes('/j.jxl') && !hits.includes('/big.png'), v: hits.join(',') }));
  const ctx2 = await browser.newContext({ viewport:{width:500,height:600}, deviceScaleFactor:2 });
  const page2 = await ctx2.newPage(); page2.setDefaultTimeout(15_000);
  await page2.goto(origin + '/'); await page2.waitForTimeout(700);
  await runCheck('4 dsf2 devicePixelRatio===2', async () => {
    const v = await page2.evaluate(() => window.devicePixelRatio);
    return { ok: v===2, v };
  });
  await runCheck('5 dsf2 srcset 2x chosen+fetched', async () => {
    const v = await page2.evaluate(() => document.getElementById('ximg').currentSrc);
    return { ok: v.endsWith('/a2.png') && hits.includes('/a2.png'), v };
  });
  await runCheck('6 dsf2 picture density small2', async () => {
    const v = await page2.evaluate(() => document.getElementById('pimg').currentSrc);
    return { ok: v.endsWith('/small2.png') && hits.includes('/small2.png'), v };
  });
  await runCheck('7 wide viewport picture big', async () => {
    await page.setViewportSize({width:1200,height:800});
    await page.reload(); await page.waitForTimeout(700);
    const v = await page.evaluate(() => document.getElementById('pimg').currentSrc);
    return { ok: v.endsWith('/big.png') && hits.includes('/big.png'), v };
  });
  await runCheck('8 dynamic picture loads chosen', async () => {
    await page.evaluate(() => { const d=document.createElement('div');
      d.innerHTML='<picture><source srcset="/dyn.png"><img id="dyn" src="/dyn-fallback.png"></picture>';
      document.body.appendChild(d); });
    await page.waitForTimeout(900);
    const v = await page.evaluate(() => document.getElementById('dyn').currentSrc);
    return { ok: v.endsWith('/dyn.png') && hits.includes('/dyn.png'), v: v+' hits='+hits.join(',') };
  });
  const passed = results.filter(r=>r.ok).length;
  console.log(JSON.stringify({ ok: passed===results.length, passed, failed: results.filter(r=>!r.ok).map(r=>r.name) }));
  if (passed!==results.length) code=1;
  await browser.close().catch(()=>{});
} catch(e) { console.error(`[picture-dpr] ${e.message}`); code=1; }
finally { proc.kill(); srv.close(); }
process.exit(code);
