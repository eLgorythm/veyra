// M207 ANTRE-3 batch B gate (Playwright CDP). Twin: puppeteer-antre3b-bidi.mjs.
import { chromium } from 'playwright-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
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
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore','pipe','pipe'] });
let out='', err=''; proc.stdout.on('data', d=>out+=d); proc.stderr.on('data', d=>err+=d);
const cdpPort = await new Promise((resolve, reject) => { const t=setTimeout(()=>reject(new Error('no port '+err)),10000);
  const check=()=>{ const m=out.match(/listening on 127\.0\.0\.1:(\d+)/); if(m){clearTimeout(t);resolve(Number(m[1]));} else setTimeout(check,50); }; check(); });
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/main'); await sleep(300);
  const ev = (expr) => page.evaluate(expr);
  await runCheck('1 replaceChild same-node + fragment atomic', async () => { const v = await ev("(()=>{const p=document.createElement('div');const a=document.createElement('span');const b=document.createElement('span');p.append(a,b);const r=p.replaceChild(a,a);const same=(r===a&&p.children.length===2&&p.children[0]===a);const f=document.createDocumentFragment();const c=document.createElement('i');f.append(c,p);let threw=false;try{p.appendChild(f);}catch(e){threw=true;}return same+'/'+threw+'/'+p.children.length+'/'+f.children.length;})()"); return { ok: (v=>v==='true/true/2/2')(v), v }; });
  await runCheck('2 viewBox case', async () => { const v = await ev("(()=>{const s=document.createElementNS('http://www.w3.org/2000/svg','svg');s.setAttribute('viewBox','0 0 10 10');s.setAttribute('viewBox','0 0 20 20');const n=s.attributes.length;const v=s.getAttribute('viewBox');s.removeAttribute('viewBox');return n+'/'+v+'/'+s.attributes.length;})()"); return { ok: (v=>v==='1/0 0 20 20/0')(v), v }; });
  await runCheck('3 textarea newline CRLF NCR', async () => { const v = await ev("(()=>{const t=document.getElementById('ta').value;const d=document.getElementById('crlf').textContent;const e=document.getElementById('ncr').textContent;return JSON.stringify(t)+'/'+d.charCodeAt(1)+'/'+e.charCodeAt(0).toString(16);})()"); return { ok: (v=>v==='"hello"/10/fffd')(v), v }; });
  await runCheck('4 script double-escape', async () => { const v = await ev("(()=>{const s=document.getElementById('ds');return s.textContent.includes('-->')+'/'+document.getElementById('after').textContent;})()"); return { ok: (v=>v==='true/after')(v), v }; });
  await runCheck('5 var case + cycle', async () => { const v = await ev("(()=>{const d=document.getElementById('vc');const cs=getComputedStyle(d);return cs.getPropertyValue('color')+'/'+cs.getPropertyValue('background-color');})()"); return { ok: (v=>v==='#ff0000/#0000ff')(v), v }; });
  await runCheck('6 style media/disabled', async () => { const v = await ev("(()=>getComputedStyle(document.getElementById('md')).getPropertyValue('color'))()"); return { ok: (v=>v==='#008000')(v), v }; });
  await runCheck('7 grid definite overlap', async () => { const v = await ev("(()=>{const a=document.getElementById('g1').getBoundingClientRect();const b=document.getElementById('g2').getBoundingClientRect();return Math.round(a.x-b.x)+'/'+Math.round(a.y-b.y);})()"); return { ok: (v=>v==='0/0')(v), v }; });
  await runCheck('8 css serialization escape+var', async () => { const v = await ev("(()=>{const d=document.createElement('div');d.style.setProperty('width','var(--w, 10px)');const w=d.style.getPropertyValue('width');d.style.setProperty('--x','\"a\\\\\"b\"');const x=d.style.getPropertyValue('--x');return w+'|'+x;})()"); return { ok: (v=>v==='var(--w, 10px)|"a\\"b"')(v), v }; });
  await browser.close().catch(()=>{});
} finally { proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre3b-pw', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
