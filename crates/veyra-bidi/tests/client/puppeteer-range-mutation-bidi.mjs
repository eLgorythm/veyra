// Gate (M189): Range mutation + setBaseAndExtent. Twin gate, same checks both drivers. nd: nd1, nd2.
import puppeteer from 'puppeteer-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const fixture = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end('<!doctype html><title>Range Mutation</title><body><p id=a>hello world</p><div id=b>x<b>y</b>z</div><p id=c>hello <b>world</b></p><div id=d>a<b>b</b><i>c</i></div><p id=e>hello world</p><p id=f>hello world</p><p id=g>hello <b>world</b></p></body>');});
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

    await check('nd1 title', async () => page.title(), 'Range Mutation');
    await check('1 cloneContents partial text', async () => page.evaluate(() => { const p=document.querySelector('#a'); const r=document.createRange(); r.setStart(p.firstChild,2); r.setEnd(p.firstChild,5); const f=r.cloneContents(); return [f.nodeType, f.textContent, p.textContent, r.collapsed].join('|'); }), '11|llo|hello world|false');
    await check('2 cloneContents across elements', async () => page.evaluate(() => { const d=document.querySelector('#b'); const r=document.createRange(); r.selectNodeContents(d); const f=r.cloneContents(); const div=document.createElement('div'); div.appendChild(f); return [div.innerHTML, d.innerHTML].join('|'); }), 'x<b>y</b>z|x<b>y</b>z');
    await check('3 extractContents partial', async () => page.evaluate(() => { const p=document.querySelector('#c'); const r=document.createRange(); r.setStart(p.firstChild,2); r.setEnd(p.querySelector('b').firstChild,1); const f=r.extractContents(); const div=document.createElement('div'); div.appendChild(f); return [div.innerHTML, p.innerHTML, r.collapsed].join('|'); }), 'llo <b>w</b>|he<b>orld</b>|true');
    await check('4 deleteContents contained', async () => page.evaluate(() => { const d=document.querySelector('#d'); const r=document.createRange(); r.setStart(d,1); r.setEnd(d,2); r.deleteContents(); return [d.innerHTML, r.collapsed, r.startOffset].join('|'); }), 'a<i>c</i>|true|1');
    await check('5 insertNode split text', async () => page.evaluate(() => { const p=document.querySelector('#e'); const r=document.createRange(); r.setStart(p.firstChild,5); r.collapse(true); const s=document.createElement('span'); s.textContent='!'; r.insertNode(s); return [p.innerHTML, r.collapsed, r.toString()].join('|'); }), 'hello<span>!</span> world|false|!');
    await check('6 surroundContents text', async () => page.evaluate(() => { const p=document.querySelector('#f'); const r=document.createRange(); r.setStart(p.firstChild,6); r.setEnd(p.firstChild,11); const em=document.createElement('em'); r.surroundContents(em); return [p.innerHTML, r.toString()].join('|'); }), 'hello <em>world</em>|world');
    await check('7 surroundContents invalid partial', async () => page.evaluate(() => { const p=document.querySelector('#g'); const r=document.createRange(); r.setStart(p.firstChild,2); r.setEnd(p.querySelector('b').firstChild,1); try { r.surroundContents(document.createElement('em')); return 'no-throw'; } catch(e) { return e.name; } }), 'InvalidStateError');
    await check('8 setBaseAndExtent forward', async () => page.evaluate(() => { const p=document.querySelector('#a'); const s=getSelection(); s.setBaseAndExtent(p.firstChild,0,p.firstChild,5); return [s.anchorOffset, s.focusOffset, s.toString(), s.rangeCount].join('|'); }), '0|5|hello|1');
    await check('9 setBaseAndExtent backward', async () => page.evaluate(() => { const p=document.querySelector('#a'); const s=getSelection(); s.setBaseAndExtent(p.firstChild,5,p.firstChild,0); return [s.anchorOffset, s.focusOffset, s.toString(), s.getRangeAt(0).startOffset].join('|'); }), '5|0|hello|0');
    await check('10 setBaseAndExtent index error', async () => page.evaluate(() => { const p=document.querySelector('#a'); try { getSelection().setBaseAndExtent(p.firstChild,0,p.firstChild,999); return 'no-throw'; } catch(e) { return e.name; } }), 'IndexSizeError');
    await check('nd2 createRange exists', async () => page.evaluate(() => typeof document.createRange), 'function');
  } finally { await page.close().catch(()=>{}); }
  await browser.close().catch(()=>{});
} catch(e){ failures.push('fatal: '+e.message); }
console.log(JSON.stringify({ok:failures.length===0,passed,failures}));
server.kill(); fixture.close();
process.exit(failures.length===0?0:1);
