// Gate M274 (BiDi): embed facade surface via extension.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
import WebSocket from 'ws';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv=http.createServer((q,r)=>{r.writeHead(200,{'content-type':'text/html'});r.end('<title>T</title><h1 id=x>hi</h1>')});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((res,rej)=>{const t=setTimeout(()=>rej(new Error(err)),10000);const c=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);res(m[1]);}else setTimeout(c,50);};c();});
const browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});
const page=await browser.newPage();page.setDefaultTimeout(60000);
const ws=new WebSocket(endpoint);await new Promise(r=>ws.on('open',r));
let seq=0;const pending=new Map();
ws.on('message',d=>{const m=JSON.parse(d);if(pending.has(m.id)){pending.get(m.id)(m);pending.delete(m.id);}});
const raw=(method,params={})=>new Promise(res=>{const id=++seq;pending.set(id,res);ws.send(JSON.stringify({id,method,params}));});
await raw('session.new',{capabilities:{}});
const results=[];const record=(n,ok,d='')=>{results.push(!!ok);console.error(`[m274] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
try{
  await page.goto(origin+'/');
  const f=await raw('veyra.getEmbedFacade');
  const methods=f.result?.methods;
  await runCheck('1 facade extension present',async()=>({ok:Array.isArray(methods),f}));
  await runCheck('2 method count 30-50',async()=>({ok:methods?.length>=30&&methods?.length<=50,n:methods?.length}));
  await runCheck('3 core methods present',async()=>({ok:['create_context','create_page','navigate','evaluate','screenshot_png'].every(m=>methods?.includes(m))}));
  await runCheck('4 no internal names',async()=>({ok:!methods?.some(m=>/node|layout_tree|display_list/i.test(m))}));
  await runCheck('5 version present',async()=>({ok:typeof f.result?.version==='string'}));
  await runCheck('6 page works',async()=>({ok:(await page.evaluate(()=>document.getElementById('x').textContent))==='hi'}));
  await runCheck('7 title',async()=>({ok:(await page.title())==='T'}));
  await runCheck('8 screenshot',async()=>{const s=await page.screenshot({encoding:'binary'});return{ok:s.length>100};});
  await runCheck('9 evaluate',async()=>({ok:(await page.evaluate(()=>1+1))===2}));
}finally{await browser.close().catch(()=>{});proc.kill();srv.close();}
console.error(`[m274] ${results.filter(Boolean).length}/${results.length} passed`);
process.exit(results.length===9&&results.every(Boolean)?0:1);
