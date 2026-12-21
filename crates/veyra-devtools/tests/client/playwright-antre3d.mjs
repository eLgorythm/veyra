// M208 ANTRE-3 batch D gate (Playwright CDP). Twin: puppeteer-antre3d-bidi.mjs.
import { chromium } from 'playwright-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

let cur=0, maxCur=0;
const srv = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  const delay = Number(u.searchParams.get('d') || 0);
  cur++; maxCur = Math.max(maxCur, cur);
  setTimeout(() => { cur--;
    if (u.pathname === '/main') { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end('<!doctype html><title>main</title>main'); return; }
    if (u.pathname === '/slow-page') { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end('<!doctype html><title>slowdone</title>slow'); return; }
    if (u.pathname === '/setcookie') { res.writeHead(200, {'content-type':'text/plain','set-cookie':'k=v; Path=/','cache-control':'no-store'}); res.end('set'); return; }
    if (u.pathname === '/echo-cookie') { res.writeHead(200, {'content-type':'text/plain','cache-control':'no-store'}); res.end(req.headers.cookie || 'none'); return; }
    res.writeHead(200, {'content-type':'text/plain','cache-control':'no-store'});
    res.end(u.searchParams.get('body') || 'ok');
  }, delay);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre3d] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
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

  await runCheck('1 slow fetch nonblocking', async () => { const t0=Date.now(); await ev("window.__p=fetch('/api?d=4000&body=slowbody').then(r=>r.text()); 'started'"); const startMs=Date.now()-t0; const t1=Date.now(); const v=await ev("1+1"); const evalMs=Date.now()-t1; return { ok: startMs<1500 && evalMs<1500 && v===2, startMs, evalMs, v }; });
  await runCheck('2 abort in-flight fast', async () => { const t0=Date.now(); const v=await ev("(async()=>{const c=new AbortController();const p=fetch('/api?d=4000',{signal:c.signal});setTimeout(()=>c.abort(),200);try{await p;return 'resolved';}catch(e){return e.name+':'+e.message;}})()"); const ms=Date.now()-t0; return { ok: v.startsWith('AbortError') && ms<2000, v, ms }; });
  await runCheck('3 parallel order', async () => { const t0=Date.now(); const v=await ev("(async()=>{const o=[];const a=fetch('/api?d=1200&body=slow').then(r=>r.text()).then(t=>o.push(t));const b=fetch('/api?d=100&body=fast').then(r=>r.text()).then(t=>o.push(t));await Promise.all([a,b]);return o.join(',');})()"); const ms=Date.now()-t0; return { ok: v==='fast,slow' && ms<2500, v, ms }; });
  await runCheck('4 XHR slow nonblocking', async () => { const t0=Date.now(); await ev("window.__x='pending';const x=new XMLHttpRequest();x.open('GET','/api?d=2500&body=xhrbody');x.onload=()=>{window.__x=x.responseText;};x.send();'sent'"); const sendMs=Date.now()-t0; const t1=Date.now(); await ev("2+2"); const evalMs=Date.now()-t1; let v=''; for(let i=0;i<40;i++){ v=await ev("window.__x"); if(v==='xhrbody')break; await sleep(150);} return { ok: sendMs<1500 && evalMs<1500 && v==='xhrbody', sendMs, evalMs, v }; });
  await runCheck('5 concurrency cap 6', async () => { cur=0; maxCur=0; const t0=Date.now(); const v=await ev("(async()=>{const ps=[];for(let i=0;i<12;i++)ps.push(fetch('/api?d=700&body=b'+i).then(r=>r.text()));const all=await Promise.all(ps);return all.length;})()"); const ms=Date.now()-t0; return { ok: v===12 && maxCur<=6 && ms<3500, v, maxCur, ms }; });

  await runCheck('6 other tab evaluate during slow fetch', async () => { const page2 = await ctx.newPage(); await page2.goto(origin + '/main'); await ev("window.__p2=fetch('/api?d=3000&body=x').then(r=>r.text());'s'"); const t0=Date.now(); const v=await page2.evaluate("3+3"); const ms=Date.now()-t0; await page2.close().catch(()=>{}); return { ok: v===6 && ms<1500, v, ms }; });
  await runCheck('7 context cookie isolation', async () => { await ev("fetch('/setcookie').then(r=>r.text())"); const ctx2 = await browser.newContext(); const p2 = await ctx2.newPage(); await p2.goto(origin + '/main'); const v = await p2.evaluate("fetch('/echo-cookie').then(r=>r.text())"); await ctx2.close().catch(()=>{}); return { ok: v==='none', v }; });
  await runCheck('8 slow fetch body settles', async () => { const v = await ev("window.__p"); return { ok: v==='slowbody', v }; });
  await browser.close().catch(()=>{});
} finally { proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre3d-pw', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
