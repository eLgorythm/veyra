// Gate: pin deviasi M184 frame Tier 1 (Puppeteer BiDi).
// Twin of playwright-frame-deviation-pins.mjs (same checks; transport differs).
// Build 12 tes re-run 8 (El 2026-12-12), T8-03 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. PIN checks assert the
// documented deviation as-is, labeled explicitly.
// Usage: node puppeteer-frame-deviation-pins-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/ext.css') {
    res.writeHead(200, { 'content-type': 'text/css' });
    return res.end('#x{color:rgb(7,7,7);width:123px}');
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  if (url.pathname === '/child.html') {
    return res.end(`<!doctype html><title>Child</title>
      <link rel=stylesheet href="/ext.css"><style>#z{width:77px}</style>
      <body style="background:rgb(255,0,0)">
      <div id=x>X</div><div id=y style="width:55px">Y</div><div id=z>Z</div>
      <script>window.__wheel=0;window.__touch=0;
      addEventListener('wheel',()=>window.__wheel++);
      addEventListener('touchstart',()=>window.__touch++);</script>
      </body>`);
  }
  res.end(`<!doctype html><title>Main</title><body>
    <iframe id=child src="/child.html" width="400" height="200"></iframe>
  </body>`);
});

// Minimal PNG pixel scan (zlib inflate + unfilter), no deps.
import zlib from 'node:zlib';
function countRedPixels(buf) {
  let pos = 8; const idat = []; let w = 0; let h = 0; let ctype = 6;
  while (pos < buf.length) {
    const ln = buf.readUInt32BE(pos); const typ = buf.toString('ascii', pos + 4, pos + 8);
    if (typ === 'IHDR') { w = buf.readUInt32BE(pos + 8); h = buf.readUInt32BE(pos + 12); ctype = buf[pos + 17]; }
    if (typ === 'IDAT') idat.push(buf.subarray(pos + 8, pos + 8 + ln));
    pos += 12 + ln;
  }
  const raw = zlib.inflateSync(Buffer.concat(idat));
  const bpp = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[ctype];
  const stride = w * bpp;
  let prev = Buffer.alloc(stride); let i = 0; let red = 0;
  for (let y = 0; y < h; y++) {
    const f = raw[i++]; const cur = Buffer.from(raw.subarray(i, i + stride)); i += stride;
    for (let x = 0; x < stride; x++) {
      const a = x >= bpp ? cur[x - bpp] : 0; const b = prev[x]; const c = x >= bpp ? prev[x - bpp] : 0;
      if (f === 1) cur[x] = (cur[x] + a) & 255;
      else if (f === 2) cur[x] = (cur[x] + b) & 255;
      else if (f === 3) cur[x] = (cur[x] + ((a + b) >> 1)) & 255;
      else if (f === 4) { const p = a + b - c; const pa = Math.abs(p - a); const pb = Math.abs(p - b); const pc = Math.abs(p - c); cur[x] = (cur[x] + (pa <= pb && pa <= pc ? a : pb <= pc ? b : c)) & 255; }
    }
    for (let x = 0; x < w; x++) { const o = x * bpp; if (cur[o] === 255 && cur[o + 1] === 0 && cur[o + 2] === 0) red++; }
    prev = cur;
  }
  return red;
}
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, r) => {
  const ok = r?.ok === true;
  results.push({ name, ok });
  console.error(`[frame-pins] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(1000);
    const child = page.frames().find((fr) => fr.url().includes('/child.html'));
    const widths = child ? await child.evaluate(() => {
      const w = (id) => document.getElementById(id).getBoundingClientRect().width;
      return { x: w('x'), y: w('y'), z: w('z') };
    }).catch(() => null) : null;
    record('1 PIN stylesheet eksternal anak tidak diterapkan (width 123px diabaikan)', { ok: !!widths && widths.x !== 123 && widths.x > 300, detail: JSON.stringify(widths) });
    record('2 inline + style element anak diterapkan (55/77)', { ok: !!widths && widths.y === 55 && widths.z === 77, detail: JSON.stringify(widths) });
    const box = await page.evaluate(() => { const r = document.getElementById('child').getBoundingClientRect(); return { x: r.x, y: r.y }; }).catch(() => null);
    if (box) {
      await page.mouse.move(box.x + 50, box.y + 50).catch(() => {});
      await page.mouse.wheel({ deltaY: 300 }).catch(() => {});
      await sleep(400);
    }
    const wheel = child ? await child.evaluate(() => window.__wheel).catch(() => 'err') : 'no-child';
    record('3 PIN wheel tidak frame-routed', { ok: wheel === 0, detail: 'wheel=' + wheel });
    if (box) { await page.touchscreen.tap(box.x + 50, box.y + 50).catch(() => {}); await sleep(400); }
    const touch = child ? await child.evaluate(() => window.__touch).catch(() => 'err') : 'no-child';
    record('4 PIN touch tidak frame-routed', { ok: touch === 0, detail: 'touch=' + touch });
    const shot = await page.screenshot().catch(() => null);
    const red = shot ? countRedPixels(Buffer.from(shot)) : -1;
    record('5 PIN paint anak tidak dikomposit (0 pixel merah background anak)', { ok: red === 0, detail: 'red=' + red });
    const border = await page.evaluate(() => {
      const el = document.createElement('div');
      el.style.cssText = 'border-style:solid;border-left-width:2px;border-right-width:9px;border-top-width:3px;border-bottom-width:11px';
      document.body.appendChild(el);
      const cs = getComputedStyle(el);
      const out = [cs.borderLeftWidth, cs.borderRightWidth, cs.borderTopWidth, cs.borderBottomWidth].join('|');
      el.remove();
      return out;
    }).catch((e) => 'err:' + e.message);
    record('6 PIN computed border widths 0px (aproksimasi shorthand)', { ok: border === '0px|0px|0px|0px', detail: border });
} catch (e) {
  console.error(`[frame-pins] ERROR ${e.message}`);
  code = 1;
} finally {
  if (browser) await Promise.race([browser.disconnect().catch(() => {}), sleep(5000)]);
  server.kill();
  fixture.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
