// Gate M237 (Puppeteer BiDi): form validation Tier 1 — ValidityState
// flags, barred controls, custom validity, invalid events, blocked
// submit, novalidate/formnovalidate/form.submit() bypasses.
// Twin: playwright-form-validation.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body>
<form id="f" action="/submitted">
<input id="req" name="req" required>
<input id="email" name="email" type="email">
<input id="url" name="url" type="url">
<input id="pat" name="pat" pattern="[0-9]{3}">
<input id="num" name="num" type="number" min="2" max="10" step="2">
<input id="date" name="date" type="date" min="2026-01-10">
<input id="len" name="len" minlength="3" maxlength="5">
<input id="hid" type="hidden" required>
<input id="dis" required disabled>
<input id="ro" required readonly>
<button id="btn" type="button">b</button>
<fieldset id="fs"><input id="infs" required></fieldset>
<output id="out"></output>
<button id="sub" type="submit">go</button>
<button id="subnv" type="submit" formnovalidate>go nv</button>
</form>
<form id="nv" action="/submitted" novalidate><input id="nvreq" name="nvreq" required><button id="nvsub" type="submit">go</button></form>
<script>
window.__invalid=[];window.__submit=0;
document.addEventListener('invalid',e=>window.__invalid.push(e.target.id),true);
document.getElementById('f').addEventListener('submit',()=>window.__submit++);
</script></body>`;
const srv = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html','cache-control':'no-store'});res.end(pageHtml);});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m237] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
let code=0,browser;
try{browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});const page=await browser.newPage();page.setDefaultTimeout(30000);
await page.goto(origin+'/');await sleep(600);
const ev=(fn,arg)=>page.evaluate(fn,arg);

await runCheck('1 valueMissing willValidate message ValidityState',async()=>{const r=await ev(()=>{const el=document.getElementById('req');
 return{wv:el.willValidate,vm:el.validity.valueMissing,valid:el.validity.valid,msg:el.validationMessage.length>0,
 inst:el.validity instanceof ValidityState,check:el.checkValidity()};});
 return{ok:r.wv&&r.vm&&!r.valid&&r.msg&&r.inst&&!r.check,r};});

await runCheck('2 typeMismatch email/url patternMismatch',async()=>{const r=await ev(()=>{const e=document.getElementById('email');e.value='nope';
 const emailBad=e.validity.typeMismatch;e.value='a@b.co';const emailGood=e.validity.valid;
 const u=document.getElementById('url');u.value='example.com';const urlBad=u.validity.typeMismatch;u.value='https://example.com/';const urlGood=u.validity.valid;
 const p=document.getElementById('pat');p.value='12';const patBad=p.validity.patternMismatch;p.value='123';const patGood=p.validity.valid;p.value='1234';
 return{emailBad,emailGood,urlBad,urlGood,patBad,patGood,patAnchor:p.validity.patternMismatch};});
 return{ok:r.emailBad&&r.emailGood&&r.urlBad&&r.urlGood&&r.patBad&&r.patGood&&r.patAnchor,r};});

await runCheck('3 range step length badInput',async()=>{const r=await ev(()=>{const n=document.getElementById('num');n.value='1';const under=n.validity.rangeUnderflow;
 n.value='12';const over=n.validity.rangeOverflow;n.value='5';const step=n.validity.stepMismatch;n.value='6';const numGood=n.validity.valid;
 const l=document.getElementById('len');l.value='ab';const short=l.validity.tooShort;l.value='abcdef';const long=l.validity.tooLong;l.value='abcd';
 const d=document.getElementById('date');d.value='2026-01-05';const dUnder=d.validity.rangeUnderflow;d.value='junk';
 return{under,over,step,numGood,short,long,lenGood:l.validity.valid,dUnder,bad:d.validity.badInput};});
 return{ok:r.under&&r.over&&r.step&&r.numGood&&r.short&&r.long&&r.lenGood&&r.dUnder&&r.bad,r};});

await runCheck('4 custom validity invalid event reportValidity focus',async()=>{const r=await ev(()=>{const el=document.getElementById('req');el.value='x';
 el.setCustomValidity('nope');const custom=el.validity.customError&&el.validationMessage==='nope';
 let fired=0,cancelable=false,bubbles=true;el.addEventListener('invalid',e=>{fired++;cancelable=e.cancelable;bubbles=e.bubbles;});
 const check=el.checkValidity();const report=el.reportValidity();const focused=document.activeElement===el;
 el.setCustomValidity('');return{custom,check,report,fired,cancelable,bubbles,focused,cleared:el.validity.valid};});
 return{ok:r.custom&&!r.check&&!r.report&&r.fired===2&&r.cancelable&&!r.bubbles&&r.focused&&r.cleared,r};});

await runCheck('5 barred controls',async()=>{const r=await ev(()=>{const fs=document.getElementById('fs');fs.disabled=true;
 const barredInFieldset=!document.getElementById('infs').willValidate;fs.disabled=false;
 return{hid:!document.getElementById('hid').willValidate,dis:!document.getElementById('dis').willValidate&&document.getElementById('dis').checkValidity(),
 ro:!document.getElementById('ro').willValidate,btn:!document.getElementById('btn').willValidate,
 fs:!fs.willValidate&&fs instanceof HTMLFieldSetElement,out:!document.getElementById('out').willValidate,
 barredInFieldset,back:document.getElementById('infs').willValidate};});
 return{ok:r.hid&&r.dis&&r.ro&&r.btn&&r.fs&&r.out&&r.barredInFieldset&&r.back,r};});

await runCheck('6 form checkValidity fires invalid per control',async()=>{const r=await ev(()=>{window.__invalid=[];document.getElementById('req').value='';document.getElementById('pat').value='';document.getElementById('date').value='';
 const ok=document.getElementById('f').checkValidity();const fired=[...window.__invalid];
 document.getElementById('infs').value='y';
 return{ok,fired,hasReq:fired.includes('req'),hasInfs:fired.includes('infs'),
 noHid:!fired.includes('hid'),noDis:!fired.includes('dis')};});
 return{ok:!r.ok&&r.hasReq&&r.hasInfs&&r.noHid&&r.noDis,r};});

await runCheck('7 submit blocked then navigates when valid',async()=>{
 await ev(()=>{window.__invalid=[];window.__submit=0;document.getElementById('req').value='';});
 await page.click('#sub');await sleep(400);
 const blocked=await ev(()=>({path:location.pathname,invalid:[...window.__invalid],submit:window.__submit,focus:document.activeElement.id}));
 await ev(()=>{document.getElementById('req').value='hello';document.getElementById('pat').value='';document.getElementById('date').value='';});
 await page.click('#sub');
 await page.waitForFunction(()=>location.pathname==='/submitted',{timeout:10000});
 const done=await ev(()=>location.search);
 return{ok:blocked.path==='/'&&blocked.invalid.includes('req')&&blocked.submit===0&&blocked.focus==='req'&&done.includes('req=hello'),r:{blocked,done}};});

await runCheck('8 novalidate formnovalidate submit() bypass',async()=>{
 await page.goto(origin+'/');await sleep(400);
 const reflect=await ev(()=>document.getElementById('nv').noValidate===true&&document.getElementById('subnv').formNoValidate===true&&document.getElementById('f').noValidate===false);
 await page.click('#nvsub');
 await page.waitForFunction(()=>location.pathname==='/submitted',{timeout:10000});
 await page.goto(origin+'/');await sleep(400);
 await ev(()=>{document.getElementById('req').value='';});
 await page.click('#subnv');
 await page.waitForFunction(()=>location.pathname==='/submitted',{timeout:10000});
 await page.goto(origin+'/');await sleep(400);
 await ev(()=>{document.getElementById('req').value='';document.getElementById('f').submit();});
 await page.waitForFunction(()=>location.pathname==='/submitted',{timeout:10000});
 return{ok:reflect,r:{reflect,note:'all three bypasses navigated'}};});


const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length&&results.length===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m237] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
