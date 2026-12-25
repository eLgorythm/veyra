// Gate M240 (Puppeteer BiDi): canvas2d core completion — paths/clip,
// transforms, line style/dash/alpha/composite (incl. whole-bitmap
// copy/destination-in), gradients/patterns, drawImage/ImageData/toBlob,
// text, isPointInPath/Stroke/reset/save-restore, spec errors + absent
// surface. Every check asserts real pixels via getImageData.
// Twin: playwright-canvas2d.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body style="margin:0"></body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push({ name: n, ok: !!ok }); console.error(`[m240] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let code = 0, browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await ev(() => {
    window.__mk = (w = 100, h = 100) => {
      const c = document.createElement('canvas'); c.width = w; c.height = h;
      document.body.appendChild(c); return [c, c.getContext('2d')];
    };
    window.__px = (x, a, b) => [...x.getImageData(a, b, 1, 1).data];
    window.__eq = (p, r, g, b, a = 255) => p[0] === r && p[1] === g && p[2] === b && p[3] === a;
    window.__clear = p => p[3] === 0;
  });

  await runCheck('1 arc/ellipse/curves/arcTo/roundRect/clip/evenodd/strokeRect pixels', async () => {
    const r = await ev(() => {
      const [c, x] = window.__mk(120, 90); const px = (a, b) => window.__px(x, a, b);
      x.fillStyle = '#ff0000'; x.beginPath(); x.arc(30, 30, 15, 0, Math.PI * 2); x.fill();
      const arcIn = px(30, 30), arcOut = px(30, 10);
      x.fillStyle = '#00ff00'; x.beginPath(); x.ellipse(80, 25, 20, 10, 0, 0, Math.PI * 2); x.fill();
      const ellIn = px(95, 25), ellOut = px(80, 40);
      x.beginPath(); x.ellipse(110, 70, 18, 8, Math.PI / 2, 0, Math.PI * 2); x.fill();
      const ellRotIn = px(110, 84), ellRotOut = px(124 - 4, 70);
      x.fillStyle = '#0000ff'; x.beginPath(); x.roundRect(5, 55, 35, 25, 8); x.fill();
      const rrIn = px(22, 67), rrCorner = px(6, 56);
      x.strokeStyle = '#ff00ff'; x.lineWidth = 5; x.beginPath();
      x.moveTo(5, 85); x.quadraticCurveTo(30, 55, 55, 85); x.stroke();
      const quad = px(30, 70);
      x.strokeStyle = '#00ffff'; x.beginPath();
      x.moveTo(60, 85); x.bezierCurveTo(70, 55, 90, 55, 100, 85); x.stroke();
      const bez = px(80, 62);
      x.fillStyle = '#ffa500'; x.beginPath();
      x.moveTo(60, 45); x.arcTo(105, 45, 105, 80, 15); x.lineTo(105, 80); x.lineTo(60, 80); x.closePath(); x.fill();
      const arcToIn = px(95, 65), arcToCorner = px(103, 47);
      const [, x2] = window.__mk(60, 60);
      x2.beginPath(); x2.rect(10, 10, 40, 40); x2.clip();
      x2.fillStyle = '#ff0000'; x2.fillRect(0, 0, 60, 60);
      const clipIn = window.__px(x2, 20, 20), clipOut = window.__px(x2, 5, 5);
      const [, x3] = window.__mk(60, 60);
      x3.fillStyle = '#0000ff'; x3.beginPath();
      x3.arc(30, 30, 20, 0, Math.PI * 2); x3.arc(30, 30, 10, 0, Math.PI * 2); x3.fill('evenodd');
      const donutHole = window.__px(x3, 30, 30), donutRing = window.__px(x3, 30, 15);
      const [, x4] = window.__mk(60, 60);
      x4.strokeStyle = '#000000'; x4.lineWidth = 4; x4.strokeRect(10, 10, 40, 30);
      const srEdge = window.__px(x4, 30, 10), srSide = window.__px(x4, 10, 25), srMid = window.__px(x4, 30, 25);
      const [, x5] = window.__mk(50, 40);
      x5.fillStyle = '#ff0000'; x5.beginPath(); x5.roundRect(5, 5, 40, 30, { x: 12, y: 6 }); x5.fill();
      const rrObjIn = window.__px(x5, 25, 20), rrObjCorner = window.__px(x5, 6, 6);
      const ok = window.__eq(rrObjIn, 255, 0, 0) && window.__clear(rrObjCorner)
        && window.__eq(arcIn, 255, 0, 0) && window.__clear(arcOut)
        && window.__eq(ellIn, 0, 255, 0) && window.__clear(ellOut)
        && window.__eq(ellRotIn, 0, 255, 0) && window.__clear(ellRotOut)
        && window.__eq(rrIn, 0, 0, 255) && window.__clear(rrCorner)
        && quad[0] > 200 && quad[2] > 200 && quad[1] < 80
        && bez[1] > 200 && bez[2] > 200 && bez[0] < 80
        && arcToIn[0] > 200 && arcToIn[1] > 100 && arcToIn[1] < 200 && window.__clear(arcToCorner)
        && window.__eq(clipIn, 255, 0, 0) && window.__clear(clipOut)
        && window.__clear(donutHole) && window.__eq(donutRing, 0, 0, 255)
        && window.__eq(srEdge, 0, 0, 0) && window.__eq(srSide, 0, 0, 0) && window.__clear(srMid);
      return { ok, rrObjIn, rrObjCorner, arcIn, arcOut, ellIn, ellOut, ellRotIn, ellRotOut, rrIn, rrCorner, quad, bez, arcToIn, arcToCorner, clipIn, clipOut, donutHole, donutRing, srEdge, srMid };
    });
    return r;
  });

  await runCheck('2 transform/setTransform/getTransform/resetTransform pixels', async () => {
    const r = await ev(() => {
      const [, x] = window.__mk(120, 100); const px = (a, b) => window.__px(x, a, b);
      x.setTransform(2, 0, 0, 2, 5, 5);
      x.fillStyle = '#ff0000'; x.fillRect(10, 10, 10, 10);
      const scaled = px(35, 35), scaledOut = px(15, 15);
      x.transform(1, 0, 0, 1, 10, 0);
      const m1 = x.getTransform();
      const cum = [m1.a, m1.b, m1.c, m1.d, m1.e, m1.f, m1 instanceof DOMMatrix];
      x.resetTransform();
      const m2 = x.getTransform();
      x.fillStyle = '#0000ff'; x.fillRect(0, 0, 5, 5);
      const identityPx = px(2, 2);
      x.setTransform({ a: 1, b: 0, c: 0, d: 1, e: 50, f: 50 });
      x.fillStyle = '#00ff00'; x.fillRect(0, 0, 10, 10);
      const dictPx = px(55, 55);
      x.setTransform(new DOMMatrix([1, 0, 0, 1, 80, 10]));
      x.fillStyle = '#ffff00'; x.fillRect(0, 0, 10, 10);
      const matrixPx = px(85, 15);
      x.setTransform();
      const m3 = x.getTransform();
      x.translate(20, 80); x.rotate(Math.PI / 2);
      const m4 = x.getTransform();
      const rot = [m4.a, m4.b, m4.c, m4.d];
      x.resetTransform(); x.setTransform(0, 1, -1, 0, 120, 70);
      x.fillStyle = '#ff00ff'; x.fillRect(0, 0, 10, 20);
      const rotPx = px(110, 75), rotOut = px(95, 75);
      x.setTransform(1, 0, 0, 1, 0, 0); x.scale(2, 1);
      x.fillStyle = '#00ffff'; x.fillRect(0, 90, 10, 5);
      const scalePx = px(18, 92);
      const ok = window.__eq(scaled, 255, 0, 0) && window.__clear(scaledOut)
        && cum.join() === '2,0,0,2,25,5,true'
        && m2.a === 1 && m2.e === 0 && window.__eq(identityPx, 0, 0, 255)
        && window.__eq(dictPx, 0, 255, 0) && window.__eq(matrixPx, 255, 255, 0)
        && m3.a === 1 && m3.d === 1 && m3.e === 0 && m3.f === 0
        && Math.abs(rot[0]) < 0.001 && Math.abs(rot[1] - 1) < 0.001
        && Math.abs(rot[2] + 1) < 0.001 && Math.abs(rot[3]) < 0.001
        && window.__eq(rotPx, 255, 0, 255) && window.__clear(rotOut)
        && window.__eq(scalePx, 0, 255, 255);
      return { ok, scaled, scaledOut, cum, identityPx, dictPx, matrixPx, rot, rotPx, rotOut, scalePx };
    });
    return r;
  });

  await runCheck('3 line style/dash/alpha/composite whole-bitmap pixels', async () => {
    const r = await ev(() => {
      const [, x] = window.__mk(100, 90); const px = (a, b) => window.__px(x, a, b);
      x.strokeStyle = '#ff0000'; x.lineWidth = 10; x.lineCap = 'butt'; x.lineJoin = 'miter'; x.miterLimit = 2;
      x.beginPath(); x.moveTo(20, 15); x.lineTo(80, 15); x.stroke();
      const buttIn = px(21, 15), buttOut = px(14, 15);
      x.lineCap = 'square'; x.beginPath(); x.moveTo(20, 35); x.lineTo(80, 35); x.stroke();
      const squareIn = px(16, 35);
      x.lineCap = 'bogus'; x.lineWidth = 0; x.lineWidth = -3; x.miterLimit = 0;
      const kept = [x.lineCap, x.lineWidth, x.miterLimit];
      x.strokeStyle = '#0000ff'; x.lineWidth = 6; x.setLineDash([10, 10]);
      const dashRead = x.getLineDash().join();
      x.beginPath(); x.moveTo(0, 55); x.lineTo(100, 55); x.stroke();
      const dashOn = px(5, 55), dashOff = px(15, 55);
      x.clearRect(0, 50, 100, 12); x.lineDashOffset = 10;
      x.beginPath(); x.moveTo(0, 55); x.lineTo(100, 55); x.stroke();
      const dashShiftOff = px(5, 55), dashShiftOn = px(15, 55);
      x.setLineDash([]);
      const [, xa] = window.__mk(40, 40);
      xa.fillStyle = '#ff0000'; xa.fillRect(0, 0, 40, 40);
      xa.globalAlpha = 0.5; xa.fillStyle = '#0000ff'; xa.fillRect(0, 0, 40, 40);
      const alphaPx = window.__px(xa, 20, 20);
      xa.globalAlpha = 2; const alphaKept = xa.globalAlpha;
      xa.globalAlpha = 1; xa.globalCompositeOperation = 'destination-out';
      xa.fillRect(0, 0, 20, 40);
      const erased = window.__px(xa, 10, 20), keptPx = window.__px(xa, 30, 20);
      xa.globalCompositeOperation = 'bogus';
      const compKept = xa.globalCompositeOperation;
      const [, xc] = window.__mk(40, 40);
      xc.fillStyle = '#ff0000'; xc.fillRect(0, 0, 40, 40);
      xc.globalCompositeOperation = 'copy'; xc.fillStyle = '#0000ff'; xc.fillRect(10, 10, 10, 10);
      const copyIn = window.__px(xc, 15, 15), copyOut = window.__px(xc, 2, 2);
      const [, xd] = window.__mk(40, 40);
      xd.fillStyle = '#ff0000'; xd.fillRect(0, 0, 40, 40);
      xd.globalCompositeOperation = 'destination-in'; xd.fillStyle = '#0000ff'; xd.fillRect(10, 10, 10, 10);
      const destIn = window.__px(xd, 15, 15), destInOut = window.__px(xd, 2, 2);
      const [, xl] = window.__mk(20, 20);
      xl.fillStyle = '#000000'; xl.fillRect(0, 0, 20, 20);
      xl.globalCompositeOperation = 'lighter'; xl.fillStyle = '#ff0000'; xl.fillRect(0, 0, 20, 20);
      xl.fillStyle = '#00ff00'; xl.fillRect(0, 0, 20, 20);
      const lighter = window.__px(xl, 10, 10);
      xl.globalCompositeOperation = 'multiply'; xl.fillStyle = '#0000ff'; xl.fillRect(0, 0, 20, 20);
      const multiply = window.__px(xl, 10, 10);
      const ok = window.__eq(buttIn, 255, 0, 0) && window.__clear(buttOut) && window.__eq(squareIn, 255, 0, 0)
        && kept.join() === 'square,10,2' && dashRead === '10,10'
        && window.__eq(dashOn, 0, 0, 255) && window.__clear(dashOff)
        && window.__clear(dashShiftOff) && window.__eq(dashShiftOn, 0, 0, 255)
        && alphaPx[0] > 100 && alphaPx[0] < 160 && alphaPx[2] > 100 && alphaPx[2] < 160 && alphaPx[3] === 255
        && alphaKept === 0.5 && window.__clear(erased) && keptPx[3] === 255
        && compKept === 'destination-out'
        && window.__eq(copyIn, 0, 0, 255) && window.__clear(copyOut)
        && window.__eq(destIn, 255, 0, 0) && window.__clear(destInOut)
        && window.__eq(lighter, 255, 255, 0) && window.__eq(multiply, 0, 0, 0);
      return { ok, buttIn, buttOut, squareIn, kept, dashRead, dashOn, dashOff, dashShiftOff, dashShiftOn, alphaPx, alphaKept, erased, keptPx, compKept, copyIn, copyOut, destIn, destInOut, lighter, multiply };
    });
    return r;
  });

  await runCheck('4 linear/radial gradient + pattern pixels and identity', async () => {
    const r = await ev(() => {
      const [, x] = window.__mk(100, 60); const px = (a, b) => window.__px(x, a, b);
      const g = x.createLinearGradient(0, 0, 100, 0);
      x.fillStyle = g;
      x.fillRect(0, 0, 100, 20);
      const emptyGrad = px(50, 10);
      g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff');
      x.fillRect(0, 0, 100, 20);
      const gradLeft = px(4, 10), gradMid = px(50, 10), gradRight = px(95, 10);
      const gradIdentity = x.fillStyle === g && g instanceof CanvasGradient;
      const rg = x.createRadialGradient(50, 40, 0, 50, 40, 18);
      rg.addColorStop(0, '#ffffff'); rg.addColorStop(1, '#000000');
      x.fillStyle = rg; x.fillRect(25, 22, 50, 36);
      const radCenter = px(50, 40), radEdge = px(66, 40);
      const [src, sx] = window.__mk(10, 10);
      sx.fillStyle = '#ff0000'; sx.fillRect(0, 0, 5, 10);
      sx.fillStyle = '#0000ff'; sx.fillRect(5, 0, 5, 10);
      const [, xp] = window.__mk(50, 40); const ppx = (a, b) => window.__px(xp, a, b);
      const pat = xp.createPattern(src, 'repeat');
      xp.fillStyle = pat; xp.fillRect(0, 0, 50, 40);
      const patA = ppx(2, 5), patB = ppx(7, 5), patC = ppx(12, 5), patD = ppx(32, 25);
      const patIdentity = xp.fillStyle === pat && pat instanceof CanvasPattern;
      xp.fillStyle = { toString: () => '#00ff00' };
      const objStyle = xp.fillStyle;
      xp.fillRect(0, 30, 10, 10);
      const objStylePx = ppx(5, 35);
      const [, xn] = window.__mk(50, 40);
      xn.fillStyle = xn.createPattern(src, 'no-repeat'); xn.fillRect(0, 0, 50, 40);
      const noRepIn = window.__px(xn, 2, 5), noRepOut = window.__px(xn, 25, 5);
      const [, xr] = window.__mk(50, 40);
      xr.fillStyle = xr.createPattern(src, 'repeat-x'); xr.fillRect(0, 0, 50, 40);
      const repXIn = window.__px(xr, 32, 5), repXOut = window.__px(xr, 32, 25);
      const ok = window.__clear(emptyGrad)
        && gradLeft[0] > 200 && gradLeft[2] < 70
        && gradMid[0] > 90 && gradMid[0] < 170 && gradMid[2] > 90 && gradMid[2] < 170
        && gradRight[2] > 200 && gradRight[0] < 70 && gradIdentity
        && radCenter[0] > 220 && radEdge[0] < 90
        && window.__eq(patA, 255, 0, 0) && window.__eq(patB, 0, 0, 255)
        && window.__eq(patC, 255, 0, 0) && window.__eq(patD, 255, 0, 0) && patIdentity
        && window.__eq(noRepIn, 255, 0, 0) && window.__clear(noRepOut)
        && window.__eq(repXIn, 255, 0, 0) && window.__clear(repXOut)
        && objStyle === '#00ff00' && window.__eq(objStylePx, 0, 255, 0);
      return { ok, emptyGrad, gradLeft, gradMid, gradRight, gradIdentity, radCenter, radEdge, patA, patB, patC, patD, patIdentity, noRepIn, noRepOut, repXIn, repXOut };
    });
    return r;
  });

  await runCheck('5 drawImage 3/5/9 + img + ImageData + toBlob', async () => {
    const first = await ev(() => {
      const [src, sx] = window.__mk(20, 20);
      sx.fillStyle = '#ff0000'; sx.fillRect(0, 0, 10, 10);
      sx.fillStyle = '#00ff00'; sx.fillRect(10, 0, 10, 10);
      sx.fillStyle = '#0000ff'; sx.fillRect(0, 10, 10, 10);
      sx.fillStyle = '#ffff00'; sx.fillRect(10, 10, 10, 10);
      const [c, x] = window.__mk(120, 110); const px = (a, b) => window.__px(x, a, b);
      window.__src = src; window.__c = c; window.__x = x;
      x.imageSmoothingEnabled = false;
      const smoothing = x.imageSmoothingEnabled;
      x.drawImage(src, 0, 0);
      const d3a = px(5, 5), d3b = px(15, 15);
      x.drawImage(src, 30, 0, 40, 40);
      const d5a = px(35, 5), d5b = px(65, 35);
      x.drawImage(src, 10, 0, 10, 10, 0, 50, 20, 20);
      const d9 = px(10, 60);
      x.drawImage(src, 100, 50, -20, 20);
      const flipLeft = px(85, 55), flipRight = px(95, 55);
      const img = new Image();
      window.__img = img;
      // Dynamic loading scans the document (M211): a detached
      // Image is a recorded remainder, so insert it (hidden).
      img.style.display = 'none';
      document.body.appendChild(img);
      img.src = src.toDataURL();
      return { smoothing, d3a, d3b, d5a, d5b, d9, flipLeft, flipRight };
    });
    // Dynamic image load completes on an engine tick between
    // evaluates — poll rather than awaiting onload inside one
    // evaluate (which would block the tick that loads it).
    let imgState = { complete: false, nw: 0 };
    for (let i = 0; i < 50 && !(imgState.complete && imgState.nw > 0); i++) {
      await sleep(100);
      imgState = await ev(() => ({ complete: window.__img.complete, nw: window.__img.naturalWidth }));
    }
    const r = await ev(async () => {
      const c = window.__c, x = window.__x, img = window.__img;
      const px = (a, b) => window.__px(x, a, b);
      x.drawImage(img, 30, 50, 20, 20);
      const imgPx = px(35, 55), imgPx2 = px(45, 65);
      const created = x.createImageData(4, 3);
      const createdOk = created.width === 4 && created.height === 3 && created.data.length === 48 && created instanceof ImageData;
      const fromExisting = x.createImageData(created);
      const data = new Uint8ClampedArray(16);
      for (let i = 0; i < 16; i += 4) { data[i] = 255; data[i + 3] = 255; }
      const manual = new ImageData(data, 2, 2);
      const manualOk = manual.data === data && manual.width === 2 && manual.height === 2 && manual instanceof ImageData;
      x.putImageData(manual, 60, 60);
      const putPx = px(60, 60), putPx2 = px(61, 61);
      const dirty = new ImageData(4, 4);
      for (let i = 0; i < dirty.data.length; i += 4) { dirty.data[i + 1] = 255; dirty.data[i + 3] = 255; }
      x.putImageData(dirty, 70, 60, 1, 1, 2, 2);
      const dirtyIn = px(71, 61), dirtyOut = px(70, 60);
      x.fillStyle = '#ff0000'; x.fillRect(90, 90, 10, 10);
      const flipped = x.getImageData(100, 100, -10, -10);
      const flippedOk = flipped.width === 10 && flipped.height === 10 && flipped.data[0] === 255 && flipped.data[3] === 255;
      const blob = await new Promise(resolve => c.toBlob(resolve));
      const blobOk = blob instanceof Blob && blob.type === 'image/png' && blob.size > 50;
      const [zero] = window.__mk(0, 10);
      const zeroBlob = await new Promise(resolve => zero.toBlob(resolve));
      let toBlobErr = 'none';
      try { c.toBlob(); } catch (e) { toBlobErr = e.name; }
      return { imgPx, imgPx2, createdOk, fromExistingW: fromExisting.width, manualOk, putPx, putPx2, dirtyIn, dirtyOut, flippedOk, blobOk, blobSize: blob && blob.size, zeroBlob, toBlobErr };
    });
    const ok = first.smoothing === false;
    const pixelsOk = JSON.stringify(first.d3a) === '[255,0,0,255]'
      && JSON.stringify(first.d3b) === '[255,255,0,255]'
      && JSON.stringify(first.d5a) === '[255,0,0,255]'
      && JSON.stringify(first.d5b) === '[255,255,0,255]'
      && JSON.stringify(first.d9) === '[0,255,0,255]'
      && JSON.stringify(first.flipLeft) === '[0,255,0,255]'
      && JSON.stringify(first.flipRight) === '[255,0,0,255]'
      && JSON.stringify(r.imgPx) === '[255,0,0,255]'
      && JSON.stringify(r.imgPx2) === '[255,255,0,255]'
      && JSON.stringify(r.putPx) === '[255,0,0,255]'
      && JSON.stringify(r.putPx2) === '[255,0,0,255]'
      && JSON.stringify(r.dirtyIn) === '[0,255,0,255]'
      && r.dirtyOut[3] === 0;
    return { ok: ok && pixelsOk && imgState.complete && imgState.nw === 20
      && r.createdOk && r.fromExistingW === 4 && r.manualOk && r.flippedOk
      && r.blobOk && r.zeroBlob === null && r.toBlobErr === 'TypeError',
      first, imgState, r };
  });

  await runCheck('6 measureText/fillText/strokeText/font/align/baseline pixels', async () => {
    const r = await ev(() => {
      const [, x] = window.__mk(200, 120);
      x.font = '32px sans-serif';
      const wHello = x.measureText('Hello').width;
      const wI = x.measureText('i').width;
      const wW = x.measureText('W').width;
      const wEmpty = x.measureText('').width;
      const fontRead = x.font;
      x.font = 'bogus';
      const fontKept = x.font;
      x.font = '20 sans-serif';
      const fontUnitlessKept = x.font;
      const count = (x2, pred) => {
        const img = x2.getImageData(0, 0, x2.canvas.width, x2.canvas.height);
        let n = 0, minX = 1e9, maxX = -1, minY = 1e9, maxY = -1;
        for (let yy = 0; yy < img.height; yy++) for (let xx = 0; xx < img.width; xx++) {
          const i = (yy * img.width + xx) * 4;
          if (pred(img.data[i], img.data[i + 1], img.data[i + 2], img.data[i + 3])) {
            n++; if (xx < minX) minX = xx; if (xx > maxX) maxX = xx;
            if (yy < minY) minY = yy; if (yy > maxY) maxY = yy;
          }
        }
        return { n, minX, maxX, minY, maxY, w: maxX - minX + 1, cx: (minX + maxX) / 2 };
      };
      x.fillStyle = '#ff0000'; x.textAlign = 'left'; x.textBaseline = 'top';
      x.fillText('H', 10, 10);
      const filled = count(x, (rr, g, b, a) => rr > 150 && g < 100 && a > 100);
      const [, xc] = window.__mk(200, 80);
      xc.font = '32px sans-serif'; xc.fillStyle = '#ff0000';
      xc.textAlign = 'center'; xc.textBaseline = 'top';
      xc.fillText('Hello', 100, 10);
      const centered = count(xc, (rr, g, b, a) => rr > 150 && g < 100 && a > 100);
      const [, xs] = window.__mk(200, 80);
      xs.font = '32px sans-serif'; xs.strokeStyle = '#0000ff'; xs.lineWidth = 2;
      xs.textAlign = 'left'; xs.textBaseline = 'top';
      xs.strokeText('H', 10, 10);
      const stroked = count(xs, (rr, g, b, a) => b > 120 && rr < 120 && a > 80);
      const [, xm] = window.__mk(200, 80);
      xm.font = '32px sans-serif'; xm.fillStyle = '#ff0000';
      xm.textAlign = 'left'; xm.textBaseline = 'top';
      xm.fillText('HelloHello', 10, 10, 40);
      const condensed = count(xm, (rr, g, b, a) => rr > 150 && g < 100 && a > 100);
      const ok = wHello > 40 && wHello < 160 && wI > 0 && wI < wW && wEmpty === 0
        && fontRead.includes('32px') && fontKept === fontRead && fontUnitlessKept === fontRead
        && filled.n > 60 && filled.minX >= 8 && filled.minX <= 16 && filled.minY >= 8 && filled.minY <= 20
        && centered.n > 200 && Math.abs(centered.cx - 100) <= 12
        && stroked.n > 30
        && condensed.n > 40 && condensed.w <= 48;
      return { ok, wHello, wI, wW, wEmpty, fontRead, fontKept, filled, centered, stroked, condensed };
    });
    return r;
  });

  await runCheck('7 isPointInPath/Stroke + save/restore + reset + backref', async () => {
    const r = await ev(() => {
      const [c, x] = window.__mk(100, 100);
      const backref = x.canvas === c && c.getContext('2d') === x && x instanceof CanvasRenderingContext2D;
      x.beginPath(); x.rect(10, 10, 40, 40);
      const inPath = x.isPointInPath(20, 20);
      const outPath = x.isPointInPath(60, 20);
      x.translate(50, 50);
      const inPathTransformed = x.isPointInPath(20, 20);
      x.resetTransform();
      x.beginPath(); x.arc(30, 30, 20, 0, Math.PI * 2); x.arc(30, 30, 10, 0, Math.PI * 2);
      const donutEven = x.isPointInPath(30, 30, 'evenodd');
      const donutNonzero = x.isPointInPath(30, 30);
      x.lineWidth = 10; x.setLineDash([1, 100]);
      x.beginPath(); x.moveTo(0, 80); x.lineTo(100, 80);
      const inStroke = x.isPointInStroke(50, 83);
      const outStroke = x.isPointInStroke(50, 92);
      x.setLineDash([]);
      const grad = x.createLinearGradient(0, 0, 10, 0);
      grad.addColorStop(0, '#ff0000'); grad.addColorStop(1, '#0000ff');
      x.fillStyle = grad; x.lineWidth = 3; x.globalAlpha = 0.7;
      x.globalCompositeOperation = 'multiply'; x.font = '20px sans-serif';
      x.textAlign = 'center'; x.setLineDash([4, 2]); x.lineDashOffset = 1;
      x.save();
      x.fillStyle = '#00ff00'; x.lineWidth = 9; x.globalAlpha = 0.2;
      x.globalCompositeOperation = 'screen'; x.font = '10px sans-serif';
      x.textAlign = 'left'; x.setLineDash([]); x.translate(30, 30);
      x.beginPath(); x.rect(0, 0, 10, 100); x.clip();
      x.restore();
      const restored = {
        style: x.fillStyle === grad, lineWidth: x.lineWidth, alpha: x.globalAlpha,
        comp: x.globalCompositeOperation, font: x.font, align: x.textAlign,
        dash: x.getLineDash().join(), offset: x.lineDashOffset,
        e: x.getTransform().e,
      };
      x.setLineDash([]); x.globalAlpha = 1; x.globalCompositeOperation = 'source-over';
      x.fillStyle = '#ff0000'; x.fillRect(60, 10, 20, 20);
      const clipRestored = window.__px(x, 70, 20);
      x.reset();
      const afterReset = {
        px: window.__px(x, 70, 20), fill: x.fillStyle, lineWidth: x.lineWidth,
        alpha: x.globalAlpha, comp: x.globalCompositeOperation,
        a: x.getTransform().a, path: x.isPointInPath(20, 20), w: c.width,
      };
      x.fillStyle = '#ff0000'; x.fillRect(0, 0, 50, 50);
      c.width = c.width;
      const sameWidthClear = window.__px(x, 10, 10);
      const sameWidthStyle = x.fillStyle;
      const grad2 = x.createLinearGradient(0, 0, 10, 0);
      x.fillStyle = grad2; x.translate(40, 0);
      c.setAttribute('width', '120');
      const resizeStyle = x.fillStyle;
      const resizeTransformE = x.getTransform().e;
      const ok = backref && inPath && !outPath && inPathTransformed
        && donutEven === false && donutNonzero === true
        && inStroke && !outStroke
        && restored.style && restored.lineWidth === 3 && restored.alpha === 0.7
        && restored.comp === 'multiply' && restored.font.includes('20px')
        && restored.align === 'center' && restored.dash === '4,2'
        && restored.offset === 1 && restored.e === 0
        && window.__eq(clipRestored, 255, 0, 0)
        && window.__clear(afterReset.px) && afterReset.fill === '#000000'
        && afterReset.lineWidth === 1 && afterReset.alpha === 1
        && afterReset.comp === 'source-over' && afterReset.a === 1
        && afterReset.path === false && afterReset.w === 100
        && window.__clear(sameWidthClear) && sameWidthStyle === '#000000'
        && resizeStyle === '#000000' && resizeTransformE === 0;
      return { ok, backref, inPath, outPath, inPathTransformed, donutEven, donutNonzero, inStroke, outStroke, restored, clipRestored, afterReset, sameWidthClear, sameWidthStyle, resizeStyle, resizeTransformE };
    });
    return r;
  });

  await runCheck('8 spec errors, invalid setters silent, absent surface', async () => {
    const r = await ev(() => {
      const [c, x] = window.__mk(60, 60);
      const name = fn => { try { fn(); return 'none'; } catch (e) { return e.name; } };
      x.fillStyle = '#ff0000'; x.fillRect(0, 0, 60, 60);
      const before = window.__px(x, 30, 30);
      x.fillRect(NaN, 0, 10, 10); x.arc(10, 10, NaN, 0, 1); x.lineTo(Infinity, 0);
      const afterNonFinite = window.__px(x, 30, 30);
      const dashCopy = (() => { x.setLineDash([3, 3]); const d = x.getLineDash(); d.push(99); return x.getLineDash().join(); })();
      const zeroSrc = document.createElement('canvas'); zeroSrc.width = 0; zeroSrc.height = 10;
      const out = {
        arcNeg: name(() => x.arc(10, 10, -1, 0, 1)),
        ellipseNeg: name(() => x.ellipse(10, 10, -1, 5, 0, 0, 1)),
        arcToNeg: name(() => x.arcTo(0, 0, 10, 10, -1)),
        radialNeg: name(() => x.createRadialGradient(0, 0, -1, 0, 0, 10)),
        linearInf: name(() => x.createLinearGradient(0, 0, Infinity, 0)),
        stopLow: name(() => x.createLinearGradient(0, 0, 1, 0).addColorStop(-0.1, 'red')),
        stopHigh: name(() => x.createLinearGradient(0, 0, 1, 0).addColorStop(1.1, 'red')),
        stopColor: name(() => x.createLinearGradient(0, 0, 1, 0).addColorStop(0, 'not-a-color')),
        dashNeg: name(() => x.setLineDash([-1])),
        dashNaN: name(() => x.setLineDash([NaN])),
        roundNeg: name(() => { x.beginPath(); x.roundRect(0, 0, 10, 10, -2); }),
        roundMany: name(() => { x.beginPath(); x.roundRect(0, 0, 10, 10, [1, 2, 3, 4, 5]); }),
        drawZeroSrc: name(() => x.drawImage(c, 0, 0, 0, 10, 0, 0, 10, 10)),
        drawArgCount: name(() => x.drawImage(c, 0)),
        getZero: name(() => x.getImageData(0, 0, 0, 10)),
        patternBad: name(() => x.createPattern(c, 'bogus')),
        patternZero: x.createPattern(zeroSrc, 'repeat'),
        imageDataZero: name(() => new ImageData(0, 10)),
        imageDataMismatch: name(() => new ImageData(new Uint8ClampedArray(12), 2, 2)),
        imageDataWrongType: name(() => new ImageData(new Uint8Array(16), 2, 2)),
        absent: [
          typeof x.filter, typeof x.shadowBlur, typeof x.createConicGradient,
          typeof c.captureStream, typeof c.transferControlToOffscreen,
          typeof window.Path2D, typeof window.OffscreenCanvas,
          typeof x.letterSpacing,
        ].join(),
      };
      const ok = window.__eq(before, 255, 0, 0) && window.__eq(afterNonFinite, 255, 0, 0)
        && dashCopy === '3,3'
        && out.arcNeg === 'IndexSizeError' && out.ellipseNeg === 'IndexSizeError'
        && out.arcToNeg === 'IndexSizeError' && out.radialNeg === 'IndexSizeError'
        && out.linearInf === 'NotSupportedError'
        && out.stopLow === 'IndexSizeError' && out.stopHigh === 'IndexSizeError'
        && out.stopColor === 'SyntaxError'
        && out.dashNeg === 'NotSupportedError' && out.dashNaN === 'NotSupportedError'
        && out.roundNeg === 'RangeError' && out.roundMany === 'RangeError'
        && out.drawZeroSrc === 'IndexSizeError' && out.drawArgCount === 'TypeError'
        && out.getZero === 'IndexSizeError' && out.patternBad === 'SyntaxError'
        && out.patternZero === null
        && out.imageDataZero === 'IndexSizeError'
        && out.imageDataMismatch === 'IndexSizeError'
        && out.imageDataWrongType === 'TypeError'
        && out.absent === 'undefined,undefined,undefined,undefined,undefined,undefined,undefined,undefined';
      return { ok, before, afterNonFinite, dashCopy, out };
    });
    return r;
  });

  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length && results.length === 8, passed, failed: results.filter(r => !r.ok).map(r => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) { console.error('[m240] ' + e.message); code = 1; } finally { proc.kill(); srv.close(); }
process.exit(code);
