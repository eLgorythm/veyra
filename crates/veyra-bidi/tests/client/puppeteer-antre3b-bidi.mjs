// M207 ANTRE-3 batch B gate (raw BiDi). Twin: playwright-antre3b.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import WebSocket from 'ws';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE=`<!doctype html><head>
<style>#vc{--MyColor:#ff0000;color:var(--MyColor);--a:var(--b, #ff0000);--b:var(--a);background-color:var(--a, #0000ff);} #md{color:#008000;} .grid{display:grid;grid-template-columns:50px 50px;grid-template-rows:20px 20px;} #g1{grid-column:1;grid-row:1;} #g2{grid-column:1;grid-row:1;}</style>
<style media="print">#md{color:#ff0000;}</style>
<style disabled>#md{color:#0000ff;}</style>
</head><body>
<textarea id="ta">
hello</textarea>
<div id="crlf">a\r\nb</div>
<div id="ncr">&#999999999;</div>
<script id="ds"><!--<script>var q=1;</script>-->var z=2;</script>
<div id="after">after</div>
<div id="vc">x</div><div id="md">y</div>
<div class="grid"><div id="g1">1</div><div id="g2">2</div></div>
</body>`;
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end(PAGE); });
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre3b] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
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
  await runCheck('1 replaceChild same-node + fragment atomic', async () => { const v = await ev("(()=>{const p=document.createElement('div');const a=document.createElement('span');const b=document.createElement('span');p.append(a,b);const r=p.replaceChild(a,a);const same=(r===a&&p.children.length===2&&p.children[0]===a);const f=document.createDocumentFragment();const c=document.createElement('i');f.append(c,p);let threw=false;try{p.appendChild(f);}catch(e){threw=true;}return same+'/'+threw+'/'+p.children.length+'/'+f.children.length;})()"); return { ok: (v=>v==='true/true/2/2')(v), v }; });
  await runCheck('2 viewBox case', async () => { const v = await ev("(()=>{const s=document.createElementNS('http://www.w3.org/2000/svg','svg');s.setAttribute('viewBox','0 0 10 10');s.setAttribute('viewBox','0 0 20 20');const n=s.attributes.length;const v=s.getAttribute('viewBox');s.removeAttribute('viewBox');return n+'/'+v+'/'+s.attributes.length;})()"); return { ok: (v=>v==='1/0 0 20 20/0')(v), v }; });
  await runCheck('3 textarea newline CRLF NCR', async () => { const v = await ev("(()=>{const t=document.getElementById('ta').value;const d=document.getElementById('crlf').textContent;const e=document.getElementById('ncr').textContent;return JSON.stringify(t)+'/'+d.charCodeAt(1)+'/'+e.charCodeAt(0).toString(16);})()"); return { ok: (v=>v==='"hello"/10/fffd')(v), v }; });
  await runCheck('4 script double-escape', async () => { const v = await ev("(()=>{const s=document.getElementById('ds');return s.textContent.includes('-->')+'/'+document.getElementById('after').textContent;})()"); return { ok: (v=>v==='true/after')(v), v }; });
  await runCheck('5 var case + cycle', async () => { const v = await ev("(()=>{const d=document.getElementById('vc');const cs=getComputedStyle(d);return cs.getPropertyValue('color')+'/'+cs.getPropertyValue('background-color');})()"); return { ok: (v=>v==='#ff0000/#0000ff')(v), v }; });
  await runCheck('6 style media/disabled', async () => { const v = await ev("(()=>getComputedStyle(document.getElementById('md')).getPropertyValue('color'))()"); return { ok: (v=>v==='#008000')(v), v }; });
  await runCheck('7 grid definite overlap', async () => { const v = await ev("(()=>{const a=document.getElementById('g1').getBoundingClientRect();const b=document.getElementById('g2').getBoundingClientRect();return Math.round(a.x-b.x)+'/'+Math.round(a.y-b.y);})()"); return { ok: (v=>v==='0/0')(v), v }; });
  await runCheck('8 css serialization escape+var', async () => { const v = await ev("(()=>{const d=document.createElement('div');d.style.setProperty('width','var(--w, 10px)');const w=d.style.getPropertyValue('width');d.style.setProperty('--x','\"a\\\\\"b\"');const x=d.style.getPropertyValue('--x');return w+'|'+x;})()"); return { ok: (v=>v==='var(--w, 10px)|"a\\"b"')(v), v }; });
} finally { ws.close(); proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre3b-bidi', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
