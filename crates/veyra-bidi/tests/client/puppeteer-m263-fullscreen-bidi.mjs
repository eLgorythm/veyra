// Gate M263 (Puppeteer BiDi): Fullscreen.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = '<!doctype html><title>Gate</title><style>\n#box{width:120px;height:60px;background:#ff0000}\n#box:fullscreen{background:#008000}\n#inner{width:50px;height:30px;background:#0000ff}\n#pop{width:100px;height:50px;background:#ff00ff}\n</style><body>\n<div id=box>box<div id=inner>inner</div></div>\n<div id=pop popover>pop</div>\n</body>';
const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m263] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);

  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 defaults: enabled, null element, exit resolves', async () => ev(async () => {
    const r = document.exitFullscreen();
    const isPromise = r instanceof Promise;
    await r;
    return { ok: document.fullscreenEnabled === true && document.fullscreenElement === null && isPromise
      && typeof document.getElementById('box').requestFullscreen === 'function' };
  }));
  await runCheck('2 request: promise, element, :fullscreen, fills viewport', async () => ev(async () => {
    const box = document.getElementById('box');
    const p = box.requestFullscreen();
    const isPromise = p instanceof Promise;
    await p;
    const r = box.getBoundingClientRect();
    const cs = getComputedStyle(box);
    return { ok: isPromise && document.fullscreenElement === box && box.matches(':fullscreen')
      && cs.position === 'fixed' && r.left === 0 && r.top === 0
      && r.width >= innerWidth - 1 && r.height >= innerHeight - 1,
      w: r.width, h: r.height, iw: innerWidth, ih: innerHeight, pos: cs.position };
  }));
  await runCheck('3 fullscreenchange queued task bubbles to document', async () => ev(async () => {
    await document.exitFullscreen();
    await new Promise(res => setTimeout(res, 80));
    const log = [];
    document.addEventListener('fullscreenchange', e => log.push(e.target.id + ':' + (document.fullscreenElement?.id ?? 'null')));
    const box = document.getElementById('box');
    await box.requestFullscreen();
    const sync = log.length;
    await new Promise(res => setTimeout(res, 80));
    return { ok: sync === 0 && log.join(',') === 'box:box', sync, log };
  }));
  await runCheck('4 screenshot fullscreen differs + covers', async () => {
    const shotFs = await page.screenshot();
    await ev(async () => { await document.exitFullscreen(); });
    await new Promise(r => setTimeout(r, 80));
    const shotNormal = await page.screenshot();
    return { ok: !shotFs.equals(shotNormal) && shotFs.length > 0, differs: !shotFs.equals(shotNormal) };
  });
  await runCheck('5 Esc exits fullscreen', async () => {
    await ev(async () => { await document.getElementById('box').requestFullscreen(); });
    await page.keyboard.press('Escape');
    await new Promise(r => setTimeout(r, 80));
    const after = await ev(() => document.fullscreenElement);
    return { ok: after === null, after: String(after) };
  });
  await runCheck('6 disconnected rejects TypeError + fullscreenerror', async () => ev(async () => {
    const log = [];
    const orphan = document.createElement('div');
    orphan.addEventListener('fullscreenerror', () => log.push('error'));
    let name = '';
    try { await orphan.requestFullscreen(); } catch (e) { name = e.name; }
    await new Promise(res => setTimeout(res, 80));
    return { ok: name === 'TypeError' && log.join(',') === 'error' && document.fullscreenElement === null, name, log };
  }));
  await runCheck('7 request hides auto popover outside; stack + exit pops', async () => ev(async () => {
    const pop = document.getElementById('pop');
    pop.showPopover();
    const box = document.getElementById('box');
    await box.requestFullscreen();
    const popClosed = !pop.matches(':popover-open');
    const inner = document.getElementById('inner');
    await inner.requestFullscreen();
    const topInner = document.fullscreenElement === inner;
    await document.exitFullscreen();
    const backBox = document.fullscreenElement === box;
    await document.exitFullscreen();
    return { ok: popClosed && topInner && backBox && document.fullscreenElement === null, popClosed, topInner, backBox };
  }));
  await runCheck('8 author :fullscreen style + re-request same resolves', async () => ev(async () => {
    const box = document.getElementById('box');
    await box.requestFullscreen();
    await box.requestFullscreen();
    const bg = getComputedStyle(box).backgroundColor;
    const still = document.fullscreenElement === box;
    await document.exitFullscreen();
    await new Promise(res => setTimeout(res, 80));
    const bgAfter = getComputedStyle(box).backgroundColor;
    return { ok: still && (bg === 'rgb(0, 128, 0)' || bg === '#008000') && bgAfter !== bg, bg, bgAfter };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m263] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
