// Gate (M186, BiDi): cloneNode/append/prepend. Twin of playwright-clonenode.mjs. nd: nd1, nd2.
import puppeteer from 'puppeteer-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const fixture = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end('<!doctype html><title>Clone Main</title><body><div id=src data-x=7><b>bold</b>tail</div><div id=a><span id=kid>k</span></div><div id=b></div></body>');});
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

    await check('nd1 title', async () => page.title(), 'Clone Main');
    await check('1 shallow clone attrs no children', async () => page.evaluate(() => { const s=document.querySelector('#src').cloneNode(false); return [s.id,s.getAttribute('data-x'),s.childNodes.length,s.parentNode===null].join('|'); }), 'src|7|0|true');
    await check('2 deep clone independent', async () => page.evaluate(() => { const s=document.querySelector('#src'); const c=s.cloneNode(true); c.querySelector('b').textContent='changed'; return [c.childNodes.length,c.textContent,s.textContent].join('|'); }), '2|changedtail|boldtail');
    await check('3 clone listeners not copied', async () => page.evaluate(() => { const s=document.querySelector('#src'); let n=0; s.addEventListener('click',()=>n++); const c=s.cloneNode(true); document.body.appendChild(c); c.dispatchEvent(new Event('click')); s.dispatchEvent(new Event('click')); return n; }), 1);
    await check('4 append node and string order', async () => page.evaluate(() => { const d=document.createElement('div'); const e=document.createElement('em'); e.textContent='E'; d.append('a',e,'z'); return d.innerHTML; }), 'a<em>E</em>z');
    await check('5 prepend order', async () => page.evaluate(() => { const d=document.createElement('div'); d.append('mid'); const e=document.createElement('em'); e.textContent='E'; d.prepend('a',e); return d.innerHTML; }), 'a<em>E</em>mid');
    await check('6 append moves node', async () => page.evaluate(() => { const a=document.querySelector('#a'),b=document.querySelector('#b'),k=document.querySelector('#kid'); b.append(k); return [a.childNodes.length,b.firstChild.id,k.parentNode.id].join('|'); }), '0|kid|b');
    await check('7 fragment append prepend', async () => page.evaluate(() => { const f=document.createDocumentFragment(); f.append('x'); f.prepend('y'); const d=document.createElement('div'); d.append(f); return [d.textContent,f.childNodes.length].join('|'); }), 'yx|0');
    await check('8 text and fragment clone deep', async () => page.evaluate(() => { const t=document.createTextNode('hi').cloneNode(true); const f=document.createDocumentFragment(); f.append('q'); const c=f.cloneNode(true); return [t.nodeType,t.data,c.nodeType,c.textContent].join('|'); }), '3|hi|11|q');
    await check('nd2 appendChild baseline', async () => page.evaluate(() => { const d=document.createElement('div'); d.appendChild(document.createTextNode('ok')); return d.textContent; }), 'ok');
  } finally { await page.close().catch(()=>{}); }
  await browser.close().catch(()=>{});
} catch(e){ failures.push('fatal: '+e.message); }
console.log(JSON.stringify({ok:failures.length===0,passed,failures}));
server.kill(); fixture.close();
process.exit(failures.length===0?0:1);
