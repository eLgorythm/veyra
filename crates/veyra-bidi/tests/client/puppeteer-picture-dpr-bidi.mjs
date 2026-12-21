// Gate M215 (Puppeteer BiDi): picture/source + devicePixelRatio.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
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
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; }); proc.stderr.on('data', (d) => { err += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws: ${err}`)), 10_000);
  const check = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50); };
  check();
});
const results = [];
const record = (name, ok, detail='') => { results.push({name, ok:!!ok}); console.error(`[picture-dpr-bidi] ${ok?'PASS':'FAIL'} ${name}${ok?'':': '+detail}`); };
const runCheck = async (name, fn) => { try { const r = await fn(); record(name, r?.ok===true, JSON.stringify(r)); } catch(e) { record(name,false,String(e?.message??e)); } };
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  await page.setViewport({width:500,height:600});
  await page.goto(origin + '/'); await new Promise(r=>setTimeout(r,700));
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
  await runCheck('4 setViewport dsf2: dpr2 + srcset 2x', async () => {
    await page.setViewport({width:500,height:600,deviceScaleFactor:2});
    await page.reload(); await new Promise(r=>setTimeout(r,700));
    const v = await page.evaluate(() => [window.devicePixelRatio, document.getElementById('ximg').currentSrc, document.getElementById('pimg').currentSrc]);
    return { ok: v[0]===2 && v[1].endsWith('/a2.png') && v[2].endsWith('/small2.png') && hits.includes('/a2.png'), v };
  });
  await runCheck('5 source after img ignored', async () => {
    const v = await page.evaluate(() => document.getElementById('late').currentSrc);
    return { ok: v.endsWith('/late-fallback.png') && !hits.includes('/late.png'), v };
  });
  await runCheck('6 wide viewport picture big', async () => {
    await page.setViewport({width:1200,height:800});
    await page.reload(); await new Promise(r=>setTimeout(r,700));
    const v = await page.evaluate(() => document.getElementById('pimg').currentSrc);
    return { ok: v.endsWith('/big.png') && hits.includes('/big.png'), v };
  });
  await runCheck('7 dynamic picture loads chosen', async () => {
    await page.evaluate(() => { const d=document.createElement('div');
      d.innerHTML='<picture><source srcset="/dyn.png"><img id="dyn" src="/dyn-fallback.png"></picture>';
      document.body.appendChild(d); });
    await new Promise(r=>setTimeout(r,900));
    const v = await page.evaluate(() => document.getElementById('dyn').currentSrc);
    return { ok: v.endsWith('/dyn.png') && hits.includes('/dyn.png'), v: v+' hits='+hits.join(',') };
  });
  await runCheck('8 source reflected setters', async () => {
    const v = await page.evaluate(() => { const s=document.createElement('source');
      s.srcset='/z.png 2x'; s.media='(min-width: 1px)'; s.type='image/png'; s.width=640;
      return [s.srcset, s.media, s.type, s.width]; });
    return { ok: v[0].includes('z.png')&&v[1].includes('min-width')&&v[2]==='image/png'&&v[3]===640, v };
  });
  const passed = results.filter(r=>r.ok).length;
  console.log(JSON.stringify({ ok: passed===results.length, passed, failed: results.filter(r=>!r.ok).map(r=>r.name) }));
  if (passed!==results.length) code=1;
  await browser.close().catch(()=>{});
} catch(e) { console.error(`[picture-dpr-bidi] ${e.message}`); code=1; }
finally { proc.kill(); srv.close(); }
process.exit(code);
