// Gate M238 (Puppeteer BiDi): AbortSignal statics (abort/timeout/any),
// reason/throwIfAborted/onabort, addEventListener {signal} removal.
// Twin: playwright-abort-signal.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body><div id="d">x</div></body>`;
const srv = http.createServer((req,res)=>{
 if(req.url==='/slow'){setTimeout(()=>{res.writeHead(200,{'content-type':'text/plain'});res.end('slow');},400);return;}
 res.writeHead(200,{'content-type':'text/html','cache-control':'no-store'});res.end(pageHtml);});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m238] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
let code=0,browser;
try{browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});const page=await browser.newPage();page.setDefaultTimeout(30000);
await page.goto(origin+'/');await sleep(600);
const ev=(fn,arg)=>page.evaluate(fn,arg);

await runCheck('1 AbortSignal.abort statics reason',async()=>{const r=await ev(()=>{const s=AbortSignal.abort();
 const r2=new Error('mine');const s2=AbortSignal.abort(r2);let thrown=null;try{s2.throwIfAborted();}catch(e){thrown=e;}
 let illegal=false;try{new AbortSignal();}catch(e){illegal=e instanceof TypeError;}
 return{inst:s instanceof AbortSignal,aborted:s.aborted,name:s.reason.name,dom:s.reason instanceof DOMException,
 custom:s2.reason===r2&&thrown===r2,illegal,statics:typeof AbortSignal.timeout==='function'&&typeof AbortSignal.any==='function'};});
 return{ok:r.inst&&r.aborted&&r.name==='AbortError'&&r.dom&&r.custom&&r.illegal&&r.statics,r};});

await runCheck('2 AbortSignal.any follows first abort',async()=>{const r=await ev(()=>{const a=new AbortController(),b=new AbortController();
 const s=AbortSignal.any([a.signal,b.signal]);const before=s.aborted;const reason=new Error('b');b.abort(reason);
 const pre=AbortSignal.any([new AbortController().signal,AbortSignal.abort('pre')]);
 const empty=AbortSignal.any([]);let threw=false;try{AbortSignal.any([{}]);}catch(e){threw=e instanceof TypeError;}
 let fired=0;const c=new AbortController();AbortSignal.any([c.signal]).addEventListener('abort',()=>fired++);c.abort();
 return{before,aborted:s.aborted,same:s.reason===reason,pre:pre.aborted&&pre.reason==='pre',empty:!empty.aborted,threw,fired};});
 return{ok:!r.before&&r.aborted&&r.same&&r.pre&&r.empty&&r.threw&&r.fired===1,r};});

await runCheck('3 AbortSignal.timeout TimeoutError',async()=>{
 const before=await ev(()=>{window.__s=AbortSignal.timeout(50);window.__fired=0;__s.addEventListener('abort',()=>__fired++);return __s.aborted;});
 await page.waitForFunction(()=>window.__s.aborted,{timeout:10000});
 const r=await ev(()=>({name:__s.reason.name,dom:__s.reason instanceof DOMException,fired:__fired}));
 return{ok:before===false&&r.name==='TimeoutError'&&r.dom&&r.fired===1,r:{before,...r}};});

await runCheck('4 {signal} removes node listener on abort',async()=>{const r=await ev(()=>{const c=new AbortController();let a=0,b=0;
 const d=document.getElementById('d');
 d.addEventListener('click',()=>a++,{signal:c.signal});d.addEventListener('click',()=>b++);
 d.dispatchEvent(new Event('click'));c.abort();d.dispatchEvent(new Event('click'));return{a,b};});
 return{ok:r.a===1&&r.b===2,r};});

await runCheck('5 already-aborted signal never adds + TypeError',async()=>{const r=await ev(()=>{let n=0;const d=document.getElementById('d');
 d.addEventListener('ping',()=>n++,{signal:AbortSignal.abort()});d.dispatchEvent(new Event('ping'));
 let threw=false;try{d.addEventListener('x',()=>{},{signal:{}});}catch(e){threw=e instanceof TypeError;}
 let nullOk=true;try{d.addEventListener('y',()=>{},{signal:null});}catch(e){nullOk=false;}
 return{n,threw,nullOk};});
 return{ok:r.n===0&&r.threw&&r.nullOk,r};});

await runCheck('6 {signal} window/document/EventTarget + re-add',async()=>{const r=await ev(()=>{const c=new AbortController();let n=0;const fn=()=>n++;
 window.addEventListener('ping2',fn,{signal:c.signal});document.addEventListener('ping2',fn,{signal:c.signal});
 const et=new EventTarget();et.addEventListener('ping2',fn,{signal:c.signal});
 c.abort();window.dispatchEvent(new Event('ping2'));document.dispatchEvent(new Event('ping2'));et.dispatchEvent(new Event('ping2'));
 const afterAbort=n;document.addEventListener('ping2',fn);document.dispatchEvent(new Event('ping2'));
 return{afterAbort,n};});
 return{ok:r.afterAbort===0&&r.n===1,r};});

await runCheck('7 onabort + abort event target/order',async()=>{const r=await ev(()=>{const c=new AbortController();const order=[];
 c.signal.addEventListener('abort',e=>order.push('listener:'+(e.target===c.signal)+':'+e.type));
 c.signal.onabort=()=>order.push('onabort');
 const dep=AbortSignal.any([c.signal]);dep.addEventListener('abort',()=>order.push('dependent'));
 c.abort();c.abort();return{order:order.join(','),onabortType:typeof c.signal.onabort};});
 return{ok:r.order==='listener:true:abort,onabort,dependent'&&r.onabortType==='function',r};});

await runCheck('8 fetch with timeout/any signal rejects',async()=>{const r=await ev(async()=>{
 let name1='',name2='';
 try{await fetch('/slow',{signal:AbortSignal.timeout(30)});}catch(e){name1=e.name;}
 const c=new AbortController();const p=fetch('/slow',{signal:AbortSignal.any([c.signal])}).catch(e=>{name2=e.name;});
 setTimeout(()=>c.abort(),30);await p;
 return{name1,name2};});
 return{ok:r.name1==='TimeoutError'&&r.name2==='AbortError',r};});

const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length&&results.length===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m238] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
