// Gate M256 (Puppeteer BiDi): canvas tier 2.
// Twin: playwright-m256-canvas.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  if (req.url === '/worker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    return res.end("self.onmessage=()=>self.postMessage(new Intl.NumberFormat('id-ID').format(1234567.89))");
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body>x</body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m256] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 shadow pixel probe', async () => ev(() => {
    const c = document.createElement('canvas'); c.width = 60; c.height = 60;
    const x = c.getContext('2d');
    x.shadowColor = 'rgb(0,0,255)'; x.shadowOffsetX = 12; x.shadowOffsetY = 12; x.shadowBlur = 0;
    x.fillStyle = 'rgb(255,0,0)'; x.fillRect(5, 5, 20, 20);
    const px = (a, b) => [...x.getImageData(a, b, 1, 1).data];
    const rect = px(10, 10), shadow = px(32, 32), empty = px(50, 50);
    return { ok: rect[0] > 200 && shadow[2] > 200 && shadow[0] < 60 && empty[3] === 0
      && x.shadowOffsetX === 12, rect, shadow, empty };
  }));

  await runCheck('2 filter applied + invalid ignored', async () => ev(() => {
    const c = document.createElement('canvas'); c.width = 40; c.height = 20;
    const x = c.getContext('2d');
    x.filter = 'grayscale(1)';
    x.fillStyle = 'rgb(255,0,0)'; x.fillRect(0, 0, 10, 10);
    const g = [...x.getImageData(5, 5, 1, 1).data];
    x.filter = 'invert(1)';
    x.fillStyle = 'rgb(0,0,0)'; x.fillRect(20, 0, 10, 10);
    const inv = [...x.getImageData(25, 5, 1, 1).data];
    x.filter = 'url(#x)';
    const afterBad = x.filter;
    x.filter = 'blur(2px) brightness(0.5)';
    const raw = x.filter;
    x.filter = 'none';
    return { ok: Math.abs(g[0] - g[1]) < 12 && Math.abs(g[1] - g[2]) < 12 && g[0] > 30
      && inv[0] > 200 && afterBad === 'invert(1)' && raw.includes('blur')
      && x.filter === 'none', g, inv, afterBad, raw };
  }));

  await runCheck('3 conic gradient pixels', async () => ev(() => {
    const c = document.createElement('canvas'); c.width = 60; c.height = 60;
    const x = c.getContext('2d');
    const grad = x.createConicGradient(0, 30, 30);
    grad.addColorStop(0, 'rgb(255,0,0)');
    grad.addColorStop(0.5, 'rgb(0,0,255)');
    grad.addColorStop(1, 'rgb(255,0,0)');
    x.fillStyle = grad; x.fillRect(0, 0, 60, 60);
    const px = (a, b) => [...x.getImageData(a, b, 1, 1).data];
    const right = px(55, 30), left = px(5, 30), top = px(30, 5);
    return { ok: right[0] > 180 && left[2] > 180 && top[0] > 60 && top[2] > 60, right, left, top };
  }));

  await runCheck('4 Path2D fill/svg/addPath/isPoint/clip', async () => ev(() => {
    const c = document.createElement('canvas'); c.width = 80; c.height = 40;
    const x = c.getContext('2d');
    const p = new Path2D();
    p.rect(2, 2, 16, 16);
    const svg = new Path2D('M30 2 H46 V18 H30 Z');
    p.addPath(svg);
    x.fillStyle = 'rgb(0,200,0)'; x.fill(p);
    const px = (a, b) => [...x.getImageData(a, b, 1, 1).data];
    const inA = x.isPointInPath(p, 10, 10), inB = x.isPointInPath(p, 38, 10);
    const out = x.isPointInPath(p, 70, 35);
    const copy = new Path2D(p);
    x.save(); x.beginPath(); x.rect(60, 2, 16, 16); x.clip();
    x.fillStyle = 'rgb(0,0,200)'; x.fillRect(0, 0, 80, 40); x.restore();
    return { ok: px(10, 10)[1] > 150 && px(38, 10)[1] > 150 && inA && inB && !out
      && copy instanceof Path2D && px(68, 10)[2] > 150 && px(10, 30)[3] === 0,
      a: px(10, 10), b: px(38, 10), inA, inB, out };
  }));

  await runCheck('5 state props + spacing + direction', async () => ev(() => {
    const c = document.createElement('canvas'); c.width = 100; c.height = 40;
    const x = c.getContext('2d');
    x.font = '20px sans-serif';
    const plain = x.measureText('hello').width;
    x.letterSpacing = '5px';
    const spaced = x.measureText('hello').width;
    x.direction = 'rtl'; x.imageSmoothingQuality = 'high';
    x.fontKerning = 'none'; x.fontStretch = 'condensed';
    x.fontVariantCaps = 'small-caps'; x.textRendering = 'optimizeLegibility';
    x.wordSpacing = '3px';
    const bad = (x.direction = 'sideways', x.direction);
    return { ok: spaced > plain + 15 && x.letterSpacing === '5px' && x.wordSpacing === '3px'
      && bad === 'rtl' && x.imageSmoothingQuality === 'high' && x.fontKerning === 'none'
      && x.fontStretch === 'condensed' && x.fontVariantCaps === 'small-caps'
      && x.textRendering === 'optimizeLegibility', plain, spaced, bad };
  }));

  await runCheck('6 TextMetrics honest fields', async () => ev(() => {
    const c = document.createElement('canvas'); c.width = 100; c.height = 40;
    const x = c.getContext('2d');
    x.font = '20px sans-serif';
    const m = x.measureText('Hello');
    const empty = x.measureText('');
    return { ok: m instanceof TextMetrics && m.width > 20
      && m.actualBoundingBoxRight > 10 && m.actualBoundingBoxAscent > 5
      && m.fontBoundingBoxAscent >= m.actualBoundingBoxAscent - 1
      && m.fontBoundingBoxDescent > 0 && empty.width === 0,
      w: m.width, r: m.actualBoundingBoxRight, a: m.actualBoundingBoxAscent,
      fa: m.fontBoundingBoxAscent, fd: m.fontBoundingBoxDescent };
  }));

  await runCheck('7 createImageBitmap sources + draw + close', async () => ev(async () => {
    const c = document.createElement('canvas'); c.width = 20; c.height = 10;
    const x = c.getContext('2d');
    x.fillStyle = 'rgb(200,100,0)'; x.fillRect(0, 0, 20, 10);
    const bmp = await createImageBitmap(c);
    const resized = await createImageBitmap(c, { resizeWidth: 10, resizeHeight: 5 });
    const cropped = await createImageBitmap(c, 0, 0, 8, 6);
    const fromData = await createImageBitmap(x.getImageData(0, 0, 20, 10));
    const blob = await new Promise(r => c.toBlob(r, 'image/png'));
    const fromBlob = await createImageBitmap(blob);
    const c2 = document.createElement('canvas'); c2.width = 20; c2.height = 10;
    const x2 = c2.getContext('2d');
    x2.drawImage(bmp, 0, 0);
    const px = [...x2.getImageData(5, 5, 1, 1).data];
    bmp.close();
    let rejected = false;
    try { await createImageBitmap(new Blob(['nope'], { type: 'text/plain' })); }
    catch { rejected = true; }
    return { ok: bmp.width === 0 && resized.width === 10 && resized.height === 5
      && cropped.width === 8 && cropped.height === 6
      && fromData.width === 20 && fromBlob.width === 20 && fromBlob.height === 10
      && px[0] > 150 && rejected && bmp instanceof ImageBitmap, px, rejected };
  }));

  await runCheck('8 OffscreenCanvas + transfer + honest absent', async () => ev(async () => {
    const off = new OffscreenCanvas(30, 20);
    const ox = off.getContext('2d');
    ox.fillStyle = 'rgb(0,0,200)'; ox.fillRect(0, 0, 30, 20);
    const bmp = off.transferToImageBitmap();
    const blob = await off.convertToBlob();
    const c = document.createElement('canvas'); c.width = 24; c.height = 12;
    const transferred = c.transferControlToOffscreen();
    const tx = transferred.getContext('2d');
    tx.fillStyle = 'rgb(200,0,0)'; tx.fillRect(0, 0, 24, 12);
    let getCtxThrew = false;
    try { c.getContext('2d'); } catch { getCtxThrew = true; }
    const jpeg = (() => {
      const d = document.createElement('canvas'); d.width = 4; d.height = 4;
      return d.toDataURL('image/jpeg');
    })();
    return { ok: bmp.width === 30 && bmp.height === 20 && blob.type === 'image/png'
      && transferred instanceof OffscreenCanvas && getCtxThrew
      && c.getContext('webgl') === null && c.getContext('webgl2') === null
      && typeof c.captureStream === 'undefined'
      && jpeg.startsWith('data:image/png;base64,'),
      bmpW: bmp.width, blobType: blob.type, getCtxThrew, jpeg: jpeg.slice(0, 30) };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m256] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
