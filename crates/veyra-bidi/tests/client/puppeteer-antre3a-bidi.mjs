// M206 ANTRE-3 batch A gate (raw BiDi). Twin: playwright-antre3a.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import WebSocket from 'ws';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const nest='<div>'.repeat(120)+'<span id=deep>x</span>'+'</div>'.repeat(120);const sibs='<div>s</div>'.repeat(120);const PAGE='<!doctype html><body><div id=root>'+nest+'</div><div id=sibs>'+sibs+'</div></body>';
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end(PAGE); });
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre3a] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore','pipe','pipe'] });
let out='', err=''; proc.stdout.on('data', d=>out+=d); proc.stderr.on('data', d=>err+=d);
const wsUrl = await new Promise((resolve, reject) => { const t=setTimeout(()=>reject(new Error('no ws '+err)),10000);
  const check=()=>{ const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if(m){clearTimeout(t);resolve(m[1]);} else setTimeout(check,50); }; check(); });
const ws = new WebSocket(wsUrl);
await new Promise((r) => ws.on('open', r));
let id = 0; const pending = new Map(); const events = [];
ws.on('message', (d) => { const m = JSON.parse(d);
  if (m.id !== undefined && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
  else if (m.method) events.push(m); });
const send = (method, params = {}) => new Promise((resolve) => { const i = ++id; pending.set(i, resolve);
  ws.send(JSON.stringify({ id: i, method, params })); setTimeout(() => { if (pending.has(i)) { pending.delete(i); resolve({ error: 'timeout' }); } }, 15000); });
try {
  await send('session.new', { capabilities: {} });
  const tree = await send('browsingContext.getTree');
  const ctxId = tree.result.contexts[0].context;
  await send('browsingContext.navigate', { context: ctxId, url: origin + '/main', wait: 'complete' });
  await sleep(300);
  const ev = async (expr) => { const r = await send('script.evaluate', { expression: expr, target: { context: ctxId }, awaitPromise: false }); return r.result?.result?.value; };
  await runCheck('1 descendant no-match fast', async () => { const _t=Date.now(); const _r = await ev("(()=>{const t=performance.now();const n=document.querySelectorAll('section div div div div').length;return n;})()"); const v=_r+'/'+(Date.now()-_t); return { ok: (v=>{const[a,b]=v.split('/').map(Number);return a===0&&b<3000;})(v), v }; });
  await runCheck('2 sibling no-match fast', async () => { const _t=Date.now(); const _r = await ev("(()=>{const t=performance.now();const n=document.querySelectorAll('#sibs section ~ div ~ div ~ div ~ div').length;return n;})()"); const v=_r+'/'+(Date.now()-_t); return { ok: (v=>{const[a,b]=v.split('/').map(Number);return a===0&&b<3000;})(v), v }; });
  await runCheck('3 selector match correctness', async () => { const v = await ev("(()=>{const a=document.querySelectorAll('#root div div').length;const b=document.querySelector('#root div #deep')?1:0;const c=document.querySelectorAll('#sibs div ~ div').length;return (a>100)+'/'+b+'/'+(c>100);})()"); return { ok: (v=>v==='true/1/true')(v), v }; });
  await runCheck('4 history byte cap trims', async () => { const v = await ev("(()=>{const big='x'.repeat(100000);for(let i=0;i<50;i++){try{history.pushState(null,'','#'+big+i);}catch(e){return 'err/'+i;}}return 'len/'+history.length;})()"); return { ok: (v=>typeof v==='string'&&v.startsWith('len/'))(v), v }; });
  await runCheck('5 canvas imageData budget throws', async () => { const v = await ev("(()=>{const c=document.createElement('canvas').getContext('2d');try{c.createImageData(8192,8192);return 'no-throw';}catch(e){return e.name;}})()"); return { ok: (v=>v==='RangeError'||v==='TypeError')(v), v }; });
  await runCheck('6 canvas save/path excess survives', async () => { const v = await ev("(()=>{const cv=document.createElement('canvas');cv.width=10;cv.height=10;const c=cv.getContext('2d');for(let i=0;i<5000;i++)c.save();c.beginPath();for(let i=0;i<300000;i++)c.lineTo(i%10,i%10);c.fillStyle='rgb(255,0,0)';c.fillRect(0,0,10,10);const d=c.getImageData(5,5,1,1).data;return d[0]+'/'+d[3];})()"); return { ok: (v=>v==='255/255')(v), v }; });
  await runCheck('7 bogus font families render', async () => { const _t=Date.now(); const _r = await ev("(()=>{const d=document.createElement('div');d.textContent='hello';document.body.appendChild(d);const t=performance.now();let w=0;for(let i=0;i<100;i++){d.style.fontFamily='BogusFam'+i;w=d.getBoundingClientRect().height+d.textContent.length;}return Math.round(w);})()"); const v=_r+'/'+(Date.now()-_t); return { ok: (v=>{const[a,b]=String(v).split('/').map(Number);return a>0&&b<10000;})(v), v }; });
  await runCheck('8 evaluate control', async () => { const v = await ev('40+2'); return { ok: (v=>v===42)(v), v }; });
} finally { ws.close(); proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre3a-bidi', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
