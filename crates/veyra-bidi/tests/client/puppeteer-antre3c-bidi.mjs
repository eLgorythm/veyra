// M209 ANTRE-3 batch C gate (raw BiDi). Twin: playwright-antre3c.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import WebSocket from 'ws';
import zlib from 'node:zlib';
function decodePng(buf) {
  let off = 8, w = 0, h = 0, bitDepth = 8, colorType = 6; const idat = [];
  while (off < buf.length) { const len = buf.readUInt32BE(off); const type = buf.toString('ascii', off + 4, off + 8);
    const data = buf.subarray(off + 8, off + 8 + len);
    if (type === 'IHDR') { w = data.readUInt32BE(0); h = data.readUInt32BE(4); bitDepth = data[8]; colorType = data[9]; }
    if (type === 'IDAT') idat.push(data);
    off += 12 + len; }
  const raw = zlib.inflateSync(Buffer.concat(idat));
  const ch = colorType === 6 ? 4 : colorType === 2 ? 3 : 1;
  const stride = w * ch; const out = Buffer.alloc(h * stride); let p = 0;
  for (let y = 0; y < h; y++) { const f = raw[p++]; const row = raw.subarray(p, p + stride); p += stride;
    const prev = y ? out.subarray((y - 1) * stride, y * stride) : null;
    for (let x = 0; x < stride; x++) { const a = x >= ch ? out[y * stride + x - ch] : 0; const b = prev ? prev[x] : 0; const c = prev && x >= ch ? prev[x - ch] : 0;
      let v = row[x];
      if (f === 1) v = (v + a) & 255; else if (f === 2) v = (v + b) & 255; else if (f === 3) v = (v + ((a + b) >> 1)) & 255;
      else if (f === 4) { const pa = Math.abs(b - c), pb = Math.abs(a - c), pc = Math.abs(a + b - 2 * c); v = (v + (pa <= pb && pa <= pc ? a : pb <= pc ? b : c)) & 255; }
      out[y * stride + x] = v; } }
  return { w, h, ch, px: (x, y) => { const i = (y * w + x) * ch; return [out[i], out[i + 1], out[i + 2]]; } };
}
const near = (px, rgb) => px.every((v, i) => Math.abs(v - rgb[i]) < 40);

const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end('<!doctype html><title>main</title>main'); });
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre3c] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore','pipe','pipe'] });
let out='', err=''; proc.stdout.on('data', d=>out+=d); proc.stderr.on('data', d=>err+=d);
const wsUrl = await new Promise((resolve, reject) => { const t=setTimeout(()=>reject(new Error('no ws '+err)),10000);
  const check=()=>{ const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if(m){clearTimeout(t);resolve(m[1]);} else setTimeout(check,50); }; check(); });
const ws = new WebSocket(wsUrl);
await new Promise((r) => ws.on('open', r));
let id = 0; const pending = new Map();
ws.on('message', (d) => { const m = JSON.parse(d);
  if (m.id !== undefined && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } });
const send = (method, params = {}) => new Promise((resolve) => { const i = ++id; pending.set(i, resolve);
  ws.send(JSON.stringify({ id: i, method, params })); setTimeout(() => { if (pending.has(i)) { pending.delete(i); resolve({ error: 'timeout' }); } }, 20000); });
try {
  await send('session.new', { capabilities: {} });
  const tree = await send('browsingContext.getTree');
  const ctxId = tree.result.contexts[0].context;
  await send('browsingContext.navigate', { context: ctxId, url: origin + '/main', wait: 'complete' });
  await sleep(300);
  const ev = async (expr) => { const r = await send('script.evaluate', { expression: expr, target: { context: ctxId }, awaitPromise: true }); return r.result?.result?.value; };
  const shot = async () => { const r = await send('browsingContext.captureScreenshot', { context: ctxId }); return Buffer.from(r.result.data, 'base64'); };

  const setup = async (html) => { await ev(`document.body.style.margin='0';document.body.innerHTML=${JSON.stringify(html)};'ok'`); await sleep(150); };

  await runCheck('1 template display none no box', async () => { await setup(`<template><div style="height:90px"></div></template><div id="a" style="height:10px"></div>`); const v = await ev(`getComputedStyle(document.querySelector('template')).display+'/'+Math.round(document.getElementById('a').getBoundingClientRect().y)`); return { ok: v === 'none/0', v }; });
  await runCheck('2 hidden aside strong UA defaults', async () => { await setup(`<div id="h" hidden style="height:50px"></div><aside id="as">x</aside><strong id="s">y</strong>`); const v = await ev(`getComputedStyle(document.getElementById('h')).display+'/'+getComputedStyle(document.getElementById('as')).display+'/'+getComputedStyle(document.getElementById('s')).getPropertyValue('font-weight')+'/'+Math.round(document.getElementById('as').getBoundingClientRect().y)`); return { ok: v === 'none/block/700/0', v }; });
  await runCheck('3 shadow tree lays out slot assigned only', async () => { await setup(`<div id="host"><span id="light" style="display:block;height:70px"></span><span id="un" style="display:block;height:70px"></span></div><div id="after" style="height:5px"></div>`);
    await ev(`(()=>{const h=document.getElementById('host');const r=h.attachShadow({mode:'open'});r.innerHTML='<div style="height:30px"></div><slot></slot>';document.getElementById('un').remove();const u=document.createElement('span');u.style.cssText='display:block;height:70px';u.setAttribute('slot','nope');h.appendChild(u);return 'ok';})()`); await sleep(150);
    const v = await ev(`Math.round(document.getElementById('host').getBoundingClientRect().height)+'/'+Math.round(document.getElementById('after').getBoundingClientRect().y)`); return { ok: v === '100/100', v }; });
  await runCheck('4 shadow style encapsulation', async () => { await setup(`<style>span{color:rgb(255,0,0)}</style><div id="host"></div><span id="light">x</span>`);
    await ev(`(()=>{const r=document.getElementById('host').attachShadow({mode:'open'});r.innerHTML='<style>span{color:rgb(0,255,0)}</style><span id="s">y</span>';window.__sr=r;return 'ok';})()`); await sleep(150);
    const v = await ev(`document.getElementById('host').getBoundingClientRect();getComputedStyle(window.__sr.getElementById('s')).getPropertyValue('color')+'/'+getComputedStyle(document.getElementById('light')).getPropertyValue('color')`); return { ok: v === '#00ff00/#ff0000', v }; });
  await runCheck('5 visibility visible child paints', async () => { await setup(`<div style="visibility:hidden;background:#ff0000;width:100px;height:100px"><div style="visibility:visible;background:#00ff00;width:50px;height:50px"></div></div>`); const img = decodePng(await shot()); const a = img.px(25, 25), b = img.px(75, 75); return { ok: near(a, [0,255,0]) && !near(b, [255,0,0]), a, b, w: img.w, h: img.h }; });
  await runCheck('6 positioned descendant over later sibling', async () => { await setup(`<div style="background:#ff0000;width:100px;height:100px"><div style="position:absolute;left:0;top:0;background:#0000ff;width:50px;height:50px"></div></div><div style="background:#00ff00;width:100px;height:100px;margin-top:-100px"></div>`); const img = decodePng(await shot()); const a = img.px(25, 25); return { ok: near(a, [0,0,255]), a }; });
  await runCheck('7 negative z behind inflow', async () => { await setup(`<div style="background:#ff0000;width:100px;height:100px"><div style="position:absolute;z-index:-1;left:0;top:0;background:#0000ff;width:50px;height:50px"></div></div>`); const img = decodePng(await shot()); const a = img.px(25, 25); return { ok: near(a, [255,0,0]), a }; });
  await runCheck('8 relative sibling after opacity group', async () => { await setup(`<div style="opacity:0.5;background:#0000ff;width:100px;height:100px"></div><div style="position:relative;background:#00ff00;width:100px;height:100px;margin-top:-100px"></div>`); const img = decodePng(await shot()); const a = img.px(50, 50); return { ok: near(a, [0,255,0]), a }; });

} finally { ws.close(); proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre3c-bidi', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
