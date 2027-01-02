// Gate M274 (CDP): embed facade surface via extension + isolation sanity.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv=http.createServer((q,r)=>{r.writeHead(200,{'content-type':'text/html'});r.end('<title>T</title><h1 id=x>hi</h1>')});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['devtools','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((res,rej)=>{const t=setTimeout(()=>rej(new Error(err)),10000);const c=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);res(m[1]);}else setTimeout(c,50);};c();});
const browser=await chromium.connectOverCDP(endpoint);
const page=await browser.newPage();page.setDefaultTimeout(60000);
const bcdp=await browser.newBrowserCDPSession();
const results=[];const record=(n,ok,d='')=>{results.push(!!ok);console.error(`[m274] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
try{
  await page.goto(origin+'/');
  const f=await bcdp.send('Veyra.getEmbedFacade').catch(e=>({error:String(e.message)}));
  await runCheck('1 facade extension present',async()=>({ok:Array.isArray(f.methods),f}));
  await runCheck('2 method count 30-50',async()=>({ok:f.methods?.length>=30&&f.methods?.length<=50,n:f.methods?.length}));
  await runCheck('3 core methods present',async()=>({ok:['create_context','create_page','navigate','evaluate','screenshot_png','dispose_context'].every(m=>f.methods?.includes(m))}));
  await runCheck('4 no internal names',async()=>({ok:!f.methods?.some(m=>/node|layout_tree|display_list|browser_mut/i.test(m))}));
  await runCheck('5 version present',async()=>({ok:typeof f.version==='string'&&f.version.length>0}));
  await runCheck('6 page still works',async()=>({ok:(await page.evaluate(()=>document.getElementById('x').textContent))==='hi'}));
  const ctx=await browser.newContext();const p2=await ctx.newPage();await p2.goto(origin+'/');
  await p2.evaluate(()=>localStorage.setItem('k','ctx2'));
  await page.evaluate(()=>localStorage.setItem('k','ctx1'));
  await runCheck('7 two-context storage isolation',async()=>({ok:(await page.evaluate(()=>localStorage.getItem('k')))==='ctx1'&&(await p2.evaluate(()=>localStorage.getItem('k')))==='ctx2'}));
  await runCheck('8 screenshot works',async()=>{const s=await page.screenshot();return{ok:s.length>100};});
  await runCheck('9 title',async()=>({ok:(await page.title())==='T'}));
}finally{await browser.close().catch(()=>{});proc.kill();srv.close();}
console.error(`[m274] ${results.filter(Boolean).length}/${results.length} passed`);
process.exit(results.length===9&&results.every(Boolean)?0:1);
