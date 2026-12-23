// Gate M233 (Puppeteer BiDi): Element methods batch + document.cookie. Twin: playwright-element-methods-cookie.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body>gate</body>`;

const srv = http.createServer((req,res)=>{
  if(req.url==='/echo-cookie'){res.writeHead(200,{'content-type':'text/plain','cache-control':'no-store'});res.end(req.headers.cookie||'');return;}
  res.writeHead(200,{'content-type':'text/html','cache-control':'no-store','set-cookie':['srv=1; Path=/','secret=2; Path=/; HttpOnly']});
  res.end(pageHtml);
});

await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m233] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0,browser;
try{browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});
const page=await browser.newPage();page.setDefaultTimeout(30000);
await page.goto(origin+'/');await new Promise(r=>setTimeout(r,600));
const ev=(fn,arg)=>page.evaluate(fn,arg);

await runCheck('1 toggleAttribute + getAttributeNames',async()=>{const r=await ev(()=>{const d=document.createElement('div');d.setAttribute('id','t');d.setAttribute('data-x','1');const names0=d.getAttributeNames();const t1=d.toggleAttribute('hidden');const has1=d.hasAttribute('hidden');const val=d.getAttribute('hidden');const t2=d.toggleAttribute('hidden');const t3=d.toggleAttribute('hidden',true);const t4=d.toggleAttribute('hidden',true);const t5=d.toggleAttribute('hidden',false);let err='';try{d.toggleAttribute('a b');}catch(e){err=e.name;}return{names0,t1,has1,val,t2,t3,t4,t5,err,names:d.getAttributeNames()};});
 return{ok:r.names0.join(',')==='id,data-x'&&r.t1===true&&r.has1&&r.val===''&&r.t2===false&&r.t3===true&&r.t4===true&&r.t5===false&&r.err==='InvalidCharacterError'&&r.names.join(',')==='id,data-x',r};});
await runCheck('2 insertAdjacentHTML positions',async()=>{const r=await ev(()=>{document.body.innerHTML='<div id=host><span id=mid>m</span></div>';const h=document.getElementById('host');h.insertAdjacentHTML('beforebegin','<p id=bb>bb</p>');h.insertAdjacentHTML('afterbegin','<p id=ab>ab</p>');h.insertAdjacentHTML('beforeend','<p id=be>be</p>');h.insertAdjacentHTML('afterend','<p id=ae>ae</p>');let err='';try{h.insertAdjacentHTML('middle','x');}catch(e){err=e.name;}const order=[...document.body.children].map(e=>e.id).join(',');const inner=[...h.children].map(e=>e.id).join(',');return{order,inner,err};});
 return{ok:r.order==='bb,host,ae'&&r.inner==='ab,mid,be'&&r.err==='SyntaxError',r};});
await runCheck('3 insertAdjacentElement/Text returns',async()=>{const r=await ev(()=>{document.body.innerHTML='<div id=h><span id=m>m</span></div>';const h=document.getElementById('h');const el=document.createElement('b');el.id='ins';const ret=h.insertAdjacentElement('beforeend',el);const orphan=document.createElement('div');const nullRet=orphan.insertAdjacentElement('beforebegin',document.createElement('i'));h.insertAdjacentText('afterbegin','hello ');h.insertAdjacentText('beforeend',' world');return{same:ret===el,nullRet,html:h.innerHTML,first:h.firstChild.data,last:h.lastChild.data};});
 return{ok:r.same&&r.nullRet===null&&r.html==='hello <span id="m">m</span><b id="ins"></b> world'&&r.first==='hello '&&r.last===' world',r};});
await runCheck('4 before after replaceWith',async()=>{const r=await ev(()=>{document.body.innerHTML='<div id=w><span id=a>a</span><span id=b>b</span><span id=c>c</span></div>';const w=document.getElementById('w'),b=document.getElementById('b');const x=document.createElement('i');x.id='x';b.before(x,'txt');b.after(document.createElement('u'));const ids1=[...w.childNodes].map(n=>n.id||n.data).join(',');const rep=document.createElement('em');rep.id='rep';document.getElementById('a').replaceWith(rep,'tail');const ids2=[...w.childNodes].map(n=>n.id||n.data).join(',');return{ids1,ids2,bParent:b.parentNode===w};});
 return{ok:r.ids1==='a,x,txt,b,,c'&&r.ids2==='rep,tail,x,txt,b,,c'&&r.bParent,r};});
await runCheck('5 replaceChildren element fragment clear',async()=>{const r=await ev(()=>{document.body.innerHTML='<div id=w><span>old1</span><span>old2</span></div>';const w=document.getElementById('w');const n=document.createElement('b');n.id='new';w.replaceChildren(n,'text');const html1=w.innerHTML;const f=document.createDocumentFragment();const s=document.createElement('span');s.id='frag';f.appendChild(s);w.replaceChildren(f);const html2=w.innerHTML;const fragKids=f.childNodes.length;w.replaceChildren();return{html1,html2,fragKids,empty:w.childNodes.length};});
 return{ok:r.html1==='<b id="new"></b>text'&&r.html2==='<span id="frag"></span>'&&r.fragKids===0&&r.empty===0,r};});
await runCheck('6 compareDocumentPosition',async()=>{const r=await ev(()=>{document.body.innerHTML='<div id=a><span id=inner>i</span></div><div id=b></div>';const a=document.getElementById('a'),b=document.getElementById('b'),inner=document.getElementById('inner');const detached=document.createElement('p');return{same:a.compareDocumentPosition(a),follow:a.compareDocumentPosition(b),precede:b.compareDocumentPosition(a),contains:inner.compareDocumentPosition(a),contained:a.compareDocumentPosition(inner),disc:a.compareDocumentPosition(detached),consts:[Node.DOCUMENT_POSITION_DISCONNECTED,Node.DOCUMENT_POSITION_PRECEDING,Node.DOCUMENT_POSITION_FOLLOWING,Node.DOCUMENT_POSITION_CONTAINS,Node.DOCUMENT_POSITION_CONTAINED_BY,Node.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC,a.DOCUMENT_POSITION_FOLLOWING]};});
 return{ok:r.same===0&&r.follow===4&&r.precede===2&&r.contains===10&&r.contained===20&&(r.disc&1)===1&&(r.disc&32)===32&&r.consts.join(',')==='1,2,4,8,16,32,4',r};});
await runCheck('7 normalize isEqualNode isSameNode',async()=>{const r=await ev(()=>{document.body.innerHTML='<div id=w></div>';const w=document.getElementById('w');w.appendChild(document.createTextNode('hel'));w.appendChild(document.createTextNode(''));w.appendChild(document.createTextNode('lo'));const span=document.createElement('span');span.appendChild(document.createTextNode('a'));span.appendChild(document.createTextNode('b'));w.appendChild(span);const before=w.childNodes.length;w.normalize();const after=w.childNodes.length;const a=document.createElement('div');a.setAttribute('id','x');a.setAttribute('class','y');a.innerHTML='<span>hi</span>';const b=document.createElement('div');b.setAttribute('class','y');b.setAttribute('id','x');b.innerHTML='<span>hi</span>';const c=document.createElement('div');c.setAttribute('id','x');c.innerHTML='<span>bye</span>';return{before,after,text:w.firstChild.data,spanText:span.firstChild.data,spanKids:span.childNodes.length,eq:a.isEqualNode(b),neq:a.isEqualNode(c),eqNull:a.isEqualNode(null),same:a.isSameNode(a),notSame:a.isSameNode(b),sameNull:a.isSameNode(null)};});
 return{ok:r.before===4&&r.after===2&&r.text==='hello'&&r.spanText==='ab'&&r.spanKids===1&&r.eq&&!r.neq&&!r.eqNull&&r.same&&!r.notSame&&!r.sameNull,r};});
await runCheck('8 document.cookie jar',async()=>{const r=await ev(async()=>{const initial=document.cookie;document.cookie='x=1; path=/';document.cookie='y=2; path=/';const both=document.cookie;document.cookie='x=9; path=/';document.cookie='y=; path=/; max-age=0';document.cookie='z=3; path=/; HttpOnly';const after=document.cookie;const sent=await (await fetch('/echo-cookie')).text();return{initial,both,after,sent};});
 return{ok:r.initial.includes('srv=1')&&!r.initial.includes('secret')&&r.both.includes('x=1')&&r.both.includes('y=2')&&!r.both.includes('path')&&r.after.includes('x=9')&&!r.after.includes('x=1')&&!r.after.includes('y=')&&r.after.includes('z=3')&&r.sent.includes('x=9')&&r.sent.includes('srv=1'),r};});

const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length&&results.length===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m233] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
