// Gate M230 (Puppeteer BiDi): HTMLElement.dataset DOMStringMap. Twin: playwright-dataset.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body>
<div id=d data-foo-bar="hello" data-x="1"></div>
<script>window.__mutations=[];
new MutationObserver(rs=>{for(const r of rs)window.__mutations.push(r.type+':'+r.attributeName+':'+r.oldValue);})
 .observe(document.getElementById('d'),{attributes:true,attributeOldValue:true});
</script></body>`;
const srv = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html','cache-control':'no-store'});res.end(pageHtml);});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m230] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0,browser;
try{browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});
const page=await browser.newPage();page.setDefaultTimeout(30000);
await page.goto(origin+'/');
const ev=(fn)=>page.evaluate(fn);
await runCheck('1 identity instanceof tag',async()=>{const r=await ev(()=>{const d=document.getElementById('d');let ctor='';try{new DOMStringMap();}catch(e){ctor=e.name;}
 return{same:d.dataset===d.dataset,inst:d.dataset instanceof DOMStringMap,tag:Object.prototype.toString.call(d.dataset),ctor,typeofCtor:typeof DOMStringMap};});
 return{ok:r.same&&r.inst&&r.tag==='[object DOMStringMap]'&&r.ctor==='TypeError'&&r.typeofCtor==='function',r};});
await runCheck('2 get camelCase from markup',async()=>{const r=await ev(()=>{const d=document.getElementById('d');
 return{fooBar:d.dataset.fooBar,x:d.dataset.x,missing:d.dataset.missing===undefined,attr:d.getAttribute('data-foo-bar')};});
 return{ok:r.fooBar==='hello'&&r.x==='1'&&r.missing===true&&r.attr==='hello',r};});
await runCheck('3 set writes attribute stringified',async()=>{const r=await ev(()=>{const d=document.getElementById('d');
 d.dataset.fooBar='world';d.dataset.count=42;d.dataset.flag=true;d.dataset.nothing=null;
 return{a:d.getAttribute('data-foo-bar'),b:d.getAttribute('data-count'),c:d.getAttribute('data-flag'),e:d.getAttribute('data-nothing'),back:d.dataset.count};});
 return{ok:r.a==='world'&&r.b==='42'&&r.c==='true'&&r.e==='null'&&r.back==='42',r};});
await runCheck('4 live both ways + mutation record',async()=>{
 const seen=await ev(()=>{const d=document.getElementById('d');d.setAttribute('data-live-now','yes');return d.dataset.liveNow;});
 await new Promise(res=>setTimeout(res,200));
 const r=await ev(async()=>{const d=document.getElementById('d');
  d.dataset.liveNow='changed';const attr=d.getAttribute('data-live-now');
  await new Promise(res=>setTimeout(res,100));
  const mutations=[...window.__mutations];
  d.removeAttribute('data-live-now');const gone=d.dataset.liveNow===undefined;
  return{attr,gone,mutations};});
 return{ok:seen==='yes'&&r.attr==='changed'&&r.gone===true&&r.mutations.includes('attributes:data-live-now:yes'),seen,r};});
await runCheck('5 delete removes attribute',async()=>{const r=await ev(()=>{const d=document.getElementById('d');
 const del=delete d.dataset.fooBar;const delAbsent=delete d.dataset.neverThere;
 return{del,delAbsent,attr:d.getAttribute('data-foo-bar'),val:d.dataset.fooBar===undefined,has:'fooBar' in d.dataset};});
 return{ok:r.del===true&&r.delAbsent===true&&r.attr===null&&r.val===true&&r.has===false,r};});
await runCheck('6 enumeration spread descriptor',async()=>{const r=await ev(()=>{const d=document.getElementById('d');
 d.setAttribute('data-foo-bar','hello');
 const desc=Object.getOwnPropertyDescriptor(d.dataset,'fooBar');
 return{keys:Object.keys(d.dataset),spread:{...d.dataset},json:JSON.stringify(d.dataset),
  desc:{v:desc?.value,w:desc?.writable,e:desc?.enumerable,c:desc?.configurable},
  entries:Object.entries(d.dataset).map(([k,v])=>k+'='+v)};});
 return{ok:r.keys.join()=== 'x,count,flag,nothing,fooBar'&&r.spread.fooBar==='hello'&&r.spread.count==='42'
  &&r.json.includes('"fooBar":"hello"')&&r.desc.v==='hello'&&r.desc.w&&r.desc.e&&r.desc.c
  &&r.entries.includes('fooBar=hello'),r};});
await runCheck('7 SyntaxError invalid names',async()=>{const r=await ev(()=>{const d=document.getElementById('d');
 let e1='',e2='',dom=false;
 try{d.dataset['foo-bar']='x';}catch(e){e1=e.name;dom=e instanceof DOMException;}
 try{d.dataset['-a']='x';}catch(e){e2=e.name;}
 d.dataset['trail-']='ok';
 return{e1,e2,dom,attr:d.getAttribute('data-foo-bar'),trail:d.getAttribute('data-trail-')};});
 return{ok:r.e1==='SyntaxError'&&r.e2==='SyntaxError'&&r.dom&&r.attr==='hello'&&r.trail==='ok',r};});
await runCheck('8 has proto shadow svg',async()=>{const r=await ev(()=>{const d=document.getElementById('d');
 const before=d.dataset.constructor===DOMStringMap;
 d.setAttribute('data-constructor','shadowed');const shadow=d.dataset.constructor;
 delete d.dataset.constructor;const after=d.dataset.constructor===DOMStringMap;
 const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');
 svg.dataset.viewBox='0 0 1 1';
 return{before,shadow,after,has:'x' in d.dataset,hasMissing:'nope' in d.dataset,
  svgAttr:svg.getAttribute('data-view-box'),svgVal:svg.dataset.viewBox};});
 return{ok:r.before&&r.shadow==='shadowed'&&r.after&&r.has&&!r.hasMissing&&r.svgAttr==='0 0 1 1'&&r.svgVal==='0 0 1 1',r};});
const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length&&results.length===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m230] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
