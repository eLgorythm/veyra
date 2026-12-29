// Gate (M187): event deviations bundle. Twin gate, same checks both drivers. nd: nd1, nd2.
import puppeteer from 'puppeteer-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const fixture = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end('<!doctype html><title>Event Main</title><body><div id=host><button id=leaf>L</button></div></body>');});
await new Promise(r=>fixture.listen(0,'127.0.0.1',r));
const base=`http://127.0.0.1:${fixture.address().port}`;
const server = spawn(veyraBin, ['bidi','--port','0'], {stdio:['ignore','pipe','pipe']});
let serverOut=''; server.stdout.on('data',d=>{serverOut+=d;}); server.stderr.on('data',()=>{});
const wsUrl = await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error('no ws: '+serverOut)),10000);const poll=()=>{const m=serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(poll,50);};poll();});
let passed=0;const failures=[];
const check=async(step,fn,expected)=>{try{const got=await fn();if(got!==expected){failures.push(step);console.error(`FAIL ${step}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(got)}`);return;}passed+=1;console.error(`${step} OK`);}catch(e){failures.push(step);console.error(`FAIL ${step}: ${e.message}`);}};
try {
  const browser = await puppeteer.connect({browserWSEndpoint:wsUrl,protocol:'webDriverBiDi'});
  const page = await browser.newPage();
  try {
    await page.goto(`${base}/`, { timeout: 30_000 });

    await check('nd1 title', async () => page.title(), 'Event Main');
    await check('1 eventPhase and constants', async () => page.evaluate(() => { const h=document.querySelector('#host'),l=document.querySelector('#leaf'); const p=[]; h.addEventListener('click',e=>p.push(e.eventPhase),true); l.addEventListener('click',e=>p.push(e.eventPhase)); h.addEventListener('click',e=>p.push(e.eventPhase)); const ev=new Event('click',{bubbles:true}); l.dispatchEvent(ev); return [...p,ev.eventPhase,Event.NONE,Event.CAPTURING_PHASE,Event.AT_TARGET,Event.BUBBLING_PHASE,ev.AT_TARGET].join('|'); }), '1|2|3|0|0|1|2|3|2');
    await check('2 stopPropagation same-object runs parent skipped', async () => page.evaluate(() => { const h=document.querySelector('#host'),l=document.querySelector('#leaf'); const o=[]; l.addEventListener('x2',e=>{o.push('a');e.stopPropagation();}); l.addEventListener('x2',()=>o.push('b')); h.addEventListener('x2',()=>o.push('host')); l.dispatchEvent(new Event('x2',{bubbles:true})); return o.join(','); }), 'a,b');
    await check('3 stopImmediatePropagation skips same-object', async () => page.evaluate(() => { const h=document.querySelector('#host'),l=document.querySelector('#leaf'); const o=[]; l.addEventListener('x3',e=>{o.push('a');e.stopImmediatePropagation();}); l.addEventListener('x3',()=>o.push('b')); h.addEventListener('x3',()=>o.push('host')); l.dispatchEvent(new Event('x3',{bubbles:true})); return o.join(','); }), 'a');
    await check('4 passive preventDefault no-op', async () => page.evaluate(() => { const l=document.querySelector('#leaf'); let seen=null; l.addEventListener('x4',e=>{e.preventDefault();seen=e.defaultPrevented;},{passive:true}); const r1=l.dispatchEvent(new Event('x4',{cancelable:true})); l.addEventListener('x4b',e=>e.preventDefault()); const r2=l.dispatchEvent(new Event('x4b',{cancelable:true})); return [seen,r1,r2].join('|'); }), 'false|true|false');
    await check('5 composedPath window target', async () => page.evaluate(() => { let out=''; window.addEventListener('x5',e=>{out=[e.composedPath().length,e.composedPath()[0]===window,e.eventPhase,e.target===window].join('|');},{once:true}); window.dispatchEvent(new Event('x5')); return out; }), '1|true|2|true');
    await check('6 composedPath non-node AbortSignal', async () => page.evaluate(() => { const c=new AbortController(); let out=''; c.signal.addEventListener('abort',e=>{out=[e.composedPath().length,e.composedPath()[0]===c.signal,e.eventPhase,e.isTrusted,e.target===c.signal].join('|');}); c.abort(); return out; }), '1|true|2|true|true');
    await check('7 isTrusted constructed vs UA', async () => page.evaluate(() => { const l=document.querySelector('#leaf'); const ev=new Event('x7'); let during=null; l.addEventListener('x7',e=>{during=e.isTrusted;},{once:true}); l.dispatchEvent(ev); let clickTrusted=null; l.addEventListener('click',e=>{clickTrusted=e.isTrusted;},{once:true}); l.click(); return [ev.isTrusted,during,clickTrusted].join('|'); }), 'false|false|false');
    await check('8 timeStamp numeric monotonic', async () => page.evaluate(() => { const a=new Event('a'),b=new Event('b'); return [typeof a.timeStamp,a.timeStamp>=0,b.timeStamp>=a.timeStamp].join('|'); }), 'number|true|true');
    await check('9 legacy srcElement cancelBubble returnValue', async () => page.evaluate(() => { const h=document.querySelector('#host'),l=document.querySelector('#leaf'); const o=[]; let seen=''; l.addEventListener('x9',e=>{seen=[e.srcElement===l,e.cancelBubble,e.returnValue].join('|'); e.returnValue=false; seen+='|'+e.defaultPrevented+'|'+e.returnValue; e.cancelBubble=true; seen+='|'+e.cancelBubble;}); l.addEventListener('x9',()=>o.push('same')); h.addEventListener('x9',()=>o.push('host')); const r=l.dispatchEvent(new Event('x9',{bubbles:true,cancelable:true})); return seen+'|'+o.join(',')+'|'+r; }), 'true|false|true|true|false|true|same|false');
    await check('10 capture stopPropagation same-object target skipped', async () => page.evaluate(() => { const h=document.querySelector('#host'),l=document.querySelector('#leaf'); const o=[]; h.addEventListener('x10',e=>{o.push('cap-a');e.stopPropagation();},true); h.addEventListener('x10',()=>o.push('cap-b'),true); l.addEventListener('x10',()=>o.push('target')); l.dispatchEvent(new Event('x10',{bubbles:true})); return o.join(','); }), 'cap-a,cap-b');
    await check('11 redispatch after stopPropagation', async () => page.evaluate(() => { const l=document.querySelector('#leaf'); let n=0; l.addEventListener('x11',e=>{n++;e.stopPropagation();}); const ev=new Event('x11',{bubbles:true}); l.dispatchEvent(ev); l.dispatchEvent(ev); return n; }), 2);
    await check('12 window stopPropagation same-object node skipped', async () => page.evaluate(() => { const l=document.querySelector('#leaf'); const o=[]; window.addEventListener('x12',e=>{o.push('win-a');e.stopPropagation();},true); window.addEventListener('x12',()=>o.push('win-b'),true); l.addEventListener('x12',()=>o.push('leaf')); l.dispatchEvent(new Event('x12',{bubbles:true})); return o.join(','); }), 'win-a,win-b');
    await check('nd2 baseline bubble order', async () => page.evaluate(() => { const h=document.querySelector('#host'),l=document.querySelector('#leaf'); const o=[]; l.addEventListener('nd',()=>o.push('leaf')); h.addEventListener('nd',()=>o.push('host')); l.dispatchEvent(new Event('nd',{bubbles:true})); return o.join(','); }), 'leaf,host');
  } finally { await page.close().catch(()=>{}); }
  await browser.close().catch(()=>{});
} catch(e){ failures.push('fatal: '+e.message); }
console.log(JSON.stringify({ok:failures.length===0,passed,failures}));
server.kill(); fixture.close();
process.exit(failures.length===0?0:1);
