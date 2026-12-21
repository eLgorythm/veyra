// Gate (M188): corrected small batch. Twin gate, same checks both drivers. nd: nd1, nd2.
import puppeteer from 'puppeteer-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const fixture = http.createServer((req,res)=>{ if(req.url==='/w.js'){res.writeHead(200,{'content-type':'text/javascript'});res.end("postMessage(typeof isSecureContext+'|'+isSecureContext)");return;} res.writeHead(200,{'content-type':'text/html'});res.end('<!doctype html><title>Small Batch</title><style>#b{color:rgb(9,9,9)} @supports (display: grid) { #a { color: rgb(1,2,3) } } @supports (nope-prop: x) { #b { color: rgb(5,5,5) } }</style><body><div id=a>A</div><div id=b>B</div><div id=t><p>vis1</p><p style="display:none">hid1</p><p style="visibility:hidden">hid2</p><p>vis2</p></div></body>');});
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

    await check('nd1 title', async () => page.title(), 'Small Batch');
    await check('1 isSecureContext loopback', async () => page.evaluate(() => [typeof isSecureContext, isSecureContext, window.isSecureContext].join('|')), 'boolean|true|true');
    await check('2 timeline currentTime number', async () => page.evaluate(() => [typeof document.timeline, typeof document.timeline.currentTime, document.timeline.currentTime >= 0].join('|')), 'object|number|true');
    await check('3 currentTime monotonic near performance.now', async () => page.evaluate(() => { const a=document.timeline.currentTime; const p=performance.now(); const b=document.timeline.currentTime; return [b>=a, Math.abs(b-p)<5000].join('|'); }), 'true|true');
    await check('4 timeline identity originTime', async () => page.evaluate(() => [document.timeline===document.timeline, document.timeline.originTime].join('|')), 'true|0');
    await check('5 supports applied and false skipped', async () => page.evaluate(() => { const a=document.querySelector('#a'),b=document.querySelector('#b'); return [getComputedStyle(a).getPropertyValue('color'), getComputedStyle(b).getPropertyValue('color')].join('|'); }), '#010203|#090909');
    await check('6 CSS.supports logic', async () => page.evaluate(() => [CSS.supports('(display: grid)'), CSS.supports('(display: grid) and (color: red)'), CSS.supports('not (display: grid)'), CSS.supports('(nope-prop: x) or (display: flex)'), CSS.supports('selector(div > p)')].join('|')), 'true|true|false|true|true');
    await check('7 innerText hidden excluded', async () => page.evaluate(() => document.querySelector('#t').innerText.replace(/\n/g,'/')), 'vis1/vis2');
    await check('8 worker isSecureContext', async () => page.evaluate(async (url) => { const w=new Worker(url); const r=await new Promise(res=>{ w.onmessage=e=>res(e.data); setTimeout(()=>res('timeout'),8000); }); w.terminate(); return r; }, `${base}/w.js`), 'boolean|true');
    await check('nd2 performance.now number', async () => page.evaluate(() => typeof performance.now()), 'number');
  } finally { await page.close().catch(()=>{}); }
  await browser.close().catch(()=>{});
} catch(e){ failures.push('fatal: '+e.message); }
console.log(JSON.stringify({ok:failures.length===0,passed,failures}));
server.kill(); fixture.close();
process.exit(failures.length===0?0:1);
