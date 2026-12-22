// Gate: dialog showModal M222 (Puppeteer BiDi). Twin: playwright-dialog.mjs. Usage: node puppeteer-dialog-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

import zlib from 'node:zlib';
function pngPixel(buf, x, y) {
  let off = 8, w = 0, h = 0, bitDepth = 8, colorType = 6; const idat = [];
  while (off < buf.length) {
    const len = buf.readUInt32BE(off); const type = buf.toString('ascii', off + 4, off + 8);
    const data = buf.subarray(off + 8, off + 8 + len);
    if (type === 'IHDR') { w = data.readUInt32BE(0); h = data.readUInt32BE(4); bitDepth = data[8]; colorType = data[9]; }
    if (type === 'IDAT') idat.push(data);
    off += 12 + len;
  }
  const raw = zlib.inflateSync(Buffer.concat(idat));
  const ch = colorType === 6 ? 4 : colorType === 2 ? 3 : 1;
  const stride = w * ch; const out = Buffer.alloc(h * stride);
  for (let row = 0; row < h; row++) {
    const filter = raw[row * (stride + 1)];
    const line = raw.subarray(row * (stride + 1) + 1, (row + 1) * (stride + 1));
    const prev = row ? out.subarray((row - 1) * stride, row * stride) : null;
    const cur = out.subarray(row * stride, (row + 1) * stride);
    for (let i = 0; i < stride; i++) {
      const a = i >= ch ? cur[i - ch] : 0, b = prev ? prev[i] : 0, c = prev && i >= ch ? prev[i - ch] : 0;
      let v = line[i];
      if (filter === 1) v += a; else if (filter === 2) v += b;
      else if (filter === 3) v += (a + b) >> 1;
      else if (filter === 4) { const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c); v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c; }
      cur[i] = v & 255;
    }
  }
  const i = (y * w + x) * ch;
  return { r: out[i], g: out[i + 1], b: out[i + 2], a: ch === 4 ? out[i + 3] : 255, w, h };
}


const pageHtml = `<!doctype html><title>Gate</title><style>
  body{margin:0;background:#ffffff}
  #overlay{position:fixed;left:0;top:0;width:100%;height:100%;background:#ff0000;z-index:9999}
  dialog{width:200px;height:100px;background:#0000ff}
  dialog::backdrop{background:rgba(0,0,255,0.5)}
</style><body><div id=overlay></div>
<dialog id=d><button id=b>ok</button>
<form method="dialog"><button id=fb value="formval">close</button></form></dialog>
<script>
window.__events=[];
const d=document.getElementById('d');
d.addEventListener('close',()=>window.__events.push('close:'+d.returnValue));
d.addEventListener('cancel',e=>{window.__events.push('cancel'); if(window.__preventCancel){e.preventDefault();window.__preventCancel=false;}});
document.getElementById('b').addEventListener('click',()=>window.__events.push('btnclick'));
</script></body>`;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;

const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const endpoint = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no endpoint: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[m222] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  const pressEscape = () => page.keyboard.press('Escape');
  const mouseClick = (x, y) => page.mouse.click(x, y);
  const screenshotPng = async () => Buffer.from(await page.screenshot({ type: 'png' }));

  await page.goto(origin + '/');
  await runCheck('1 showModal open display focus', async () => {
    const r = await page.evaluate(() => {
      const d = document.getElementById('d');
      d.showModal();
      return { open: d.open, active: document.activeElement.id };
    });
    const disp = await page.evaluate(() => getComputedStyle(document.getElementById('d')).display);
    return { ok: r.open === true && r.active === 'b' && disp === 'block', r, disp };
  });
  await runCheck('2 InvalidStateError cases', async () => {
    const r = await page.evaluate(() => {
      const d = document.getElementById('d');
      const errs = [];
      try { d.showModal(); } catch (e) { errs.push(e.name); }
      try { d.show(); } catch (e) { errs.push(e.name); }
      try { document.createElement('dialog').showModal(); } catch (e) { errs.push(e.name); }
      return errs;
    });
    return { ok: r.join() === 'InvalidStateError,InvalidStateError,InvalidStateError', r };
  });
  await runCheck('3 close returnValue close event show', async () => {
    const r = await page.evaluate(() => {
      const d = document.getElementById('d');
      window.__events.length = 0;
      d.close('yes');
      const after = { open: d.open, rv: d.returnValue, ev: [...window.__events] };
      // M227: close event is a queued task, not synchronous.
      after.evSync = after.ev.length;
      d.show();
      after.reshown = d.open;
      d.close();
      return after;
    });
    return { ok: r.open === false && r.rv === 'yes' && r.evSync === 0 && r.reshown === true, r };
  });
  await runCheck('4 Esc cancel preventDefault then close', async () => {
    await page.evaluate(() => { window.__events.length = 0; window.__preventCancel = true; document.getElementById('d').showModal(); });
    await pressEscape();
    const mid = await page.evaluate(() => ({ open: document.getElementById('d').open, ev: [...window.__events] }));
    await pressEscape();
    const end = await page.evaluate(() => ({ open: document.getElementById('d').open, ev: [...window.__events] }));
    return { ok: mid.open === true && mid.ev.includes('cancel') && end.open === false && end.ev.filter(e=>e==='cancel').length === 2, mid, end };
  });
  await runCheck('5 form method=dialog returnValue', async () => {
    await page.evaluate(() => { window.__events.length = 0; document.getElementById('d').showModal(); });
    await page.evaluate(() => document.getElementById('fb').click());
    // M227: close event is a queued task.
    await page.waitForFunction(() => window.__events.includes('close:formval'), { timeout: 5000 }).catch(() => {});
    const r = await page.evaluate(() => { const d = document.getElementById('d'); return { open: d.open, rv: d.returnValue, ev: [...window.__events] }; });
    return { ok: r.open === false && r.rv === 'formval' && r.ev.includes('close:formval'), r };
  });
  await runCheck('6 top layer above z-index overlay click', async () => {
    await page.evaluate(() => { window.__events.length = 0; document.getElementById('d').showModal(); });
    const pt = await page.evaluate(() => {
      const b = document.getElementById('b').getBoundingClientRect();
      const x = b.left + b.width / 2, y = b.top + b.height / 2;
      const el = document.elementFromPoint(x, y);
      return { x, y, hit: el ? el.id : null };
    });
    await mouseClick(pt.x, pt.y);
    const ev = await page.evaluate(() => [...window.__events]);
    return { ok: pt.hit === 'b' && ev.includes('btnclick'), pt, ev };
  });
  await runCheck('7 backdrop author color screenshot pixel', async () => {
    const shot = await screenshotPng();
    const px = pngPixel(shot, 5, 5);
    // rgba(0,0,255,0.5) over red overlay => purple-ish: b high, r mid
    return { ok: px.b > 100 && px.r > 80 && px.r < 200 && px.g < 80, px };
  });
  await runCheck('8 open attribute returnValue setter ctor', async () => {
    const r = await page.evaluate(() => {
      const d = document.getElementById('d');
      d.close();
      d.setAttribute('open', '');
      const a = { open: d.open, ctor: d.constructor.name, inst: d instanceof HTMLDialogElement };
      d.returnValue = 'manual';
      a.rv = d.returnValue;
      d.removeAttribute('open');
      a.after = d.open;
      return a;
    });
    return { ok: r.open === true && r.ctor === 'HTMLDialogElement' && r.inst === true && r.rv === 'manual' && r.after === false, r };
  });

} catch (e) {
  console.error('[m222] FATAL', e);
  code = 1;
} finally {
  const passed = results.filter(r => r.ok).length;
  console.log(JSON.stringify({ ok: passed === 8, passed, failed: results.filter(r => !r.ok).map(r => r.name) }));
  if (passed !== 8) code = 1;
  proc.kill();
  srv.close();
  process.exit(code);
}
