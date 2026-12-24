// Gate M236 (Puppeteer BiDi): Selection/Range Tier 1 — live-range
// mutation tracking, UTF-16, identity, selectionchange, shadow
// masking, text control, Ctrl+A + contenteditable caret.
// Twin: playwright-selection-range.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body style="margin:0">
<div id="app">hello <b id="b">world</b> tail</div>
<input id="i" value="hello">
<div id="ce" contenteditable="true">edit me</div>
<div id="host"></div>
<script>
window.__sc=0;window.__ss=0;
document.addEventListener('selectionchange',()=>window.__sc++);
document.addEventListener('selectstart',()=>window.__ss++);
const sr=document.getElementById('host').attachShadow({mode:'open'});
sr.innerHTML='<span id="in">shadow text</span>';
window.__sr=sr;
</script></body>`;
const srv = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html','cache-control':'no-store'});res.end(pageHtml);});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m236] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0,browser;
try{browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});const page=await browser.newPage();page.setDefaultTimeout(30000);
await page.goto(origin+'/');await new Promise(r=>setTimeout(r,600));
const ev=(fn,arg)=>page.evaluate(fn,arg);

await runCheck('1 live range insert/remove/move adjust',async()=>{const r=await ev(()=>{const app=document.getElementById('app');const range=document.createRange();range.setStart(app,1);range.setEnd(app,2);
 const s=document.createElement('span');app.insertBefore(s,app.firstChild);const shifted=range.startOffset===2&&range.endOffset===3;s.remove();
 const b=document.getElementById('b');const r2=document.createRange();r2.setStart(b.firstChild,1);r2.setEnd(b.firstChild,4);b.remove();
 const relocated=r2.startContainer===app&&r2.startOffset===1&&r2.collapsed;
 app.appendChild(b);return{shifted,relocated,back:range.startOffset===1&&range.endOffset===1};});
 return{ok:r.shifted&&r.relocated&&r.back,r};});

await runCheck('2 split/normalize/replaceData adjust',async()=>{const r=await ev(()=>{const app=document.getElementById('app');app.innerHTML='hello world';
 const t=app.firstChild;const range=document.createRange();range.setStart(t,2);range.setEnd(t,8);
 const tail=t.splitText(5);const split=range.startContainer===t&&range.startOffset===2&&range.endContainer===tail&&range.endOffset===3&&range.toString()==='llo wo';
 app.normalize();const norm=app.childNodes.length===1&&range.startOffset===2&&range.endOffset===8&&range.toString()==='llo wo';
 const t2=app.firstChild;t2.insertData(0,'>>');const ins=range.startOffset===4&&range.endOffset===10;
 t2.deleteData(0,2);const del=range.startOffset===2&&range.endOffset===8;
 t2.replaceData(2,3,'LLL');return{split,norm,ins,del,text:t2.data,sub:t2.substringData(0,5),len:t2.length};});
 return{ok:r.split&&r.norm&&r.ins&&r.del&&r.text==='heLLL world'&&r.sub==='heLLL'&&r.len===11,r};});

await runCheck('3 bypass paths innerHTML/textContent/replaceChildren',async()=>{const r=await ev(()=>{const app=document.getElementById('app');
 app.innerHTML='<p id="p">para</p>text';const p=document.getElementById('p');const range=document.createRange();range.setStart(p.firstChild,1);range.setEnd(p.firstChild,3);
 app.innerHTML='fresh';const a=range.startContainer===app&&range.startOffset===0&&range.collapsed;
 const t=app.firstChild;const r2=document.createRange();r2.setStart(t,1);r2.setEnd(t,5);t.textContent='hi';const b=r2.endOffset===2&&t.data==='hi';
 const r3=document.createRange();r3.setStart(app,0);r3.setEnd(app,1);app.replaceChildren(document.createTextNode('x'),document.createTextNode('y'));
 return{a,b,c:r3.startOffset===0&&r3.endOffset===0,html:app.textContent};});
 return{ok:r.a&&r.b&&r.c&&r.html==='xy',r};});

await runCheck('4 UTF-16 astral + exceptions + queries',async()=>{const r=await ev(()=>{const app=document.getElementById('app');app.innerHTML='a\u{1F600}b';
 const t=app.firstChild;const range=document.createRange();range.selectNodeContents(t);const len=range.endOffset;
 range.setStart(t,1);range.setEnd(t,3);const emoji=range.toString();
 let e1='',e2='';try{range.setStart(t,99);}catch(e){e1=e.name;}try{range.setStartBefore(document.createElement('div'));}catch(e){e2=e.name;}
 const r2=range.cloneRange();return{len,emoji,e1,e2,
  cbp:range.compareBoundaryPoints(Range.START_TO_START,r2),cbp2:range.compareBoundaryPoints(Range.START_TO_END,r2),
  consts:Range.START_TO_START===0&&Range.START_TO_END===1&&Range.END_TO_END===2&&Range.END_TO_START===3,
  inter:range.intersectsNode(t),inRange:range.isPointInRange(t,2),cmp:range.comparePoint(t,0),cmp2:range.comparePoint(t,4)};});
 return{ok:r.len===4&&r.emoji==='\u{1F600}'&&r.e1==='IndexSizeError'&&r.e2==='InvalidNodeTypeError'&&r.cbp===0&&r.cbp2===1&&r.consts&&r.inter&&r.inRange&&r.cmp===-1&&r.cmp2===1,r};});

await runCheck('5 selection identity/addRange abort/extend/delete',async()=>{const r=await ev(()=>{const app=document.getElementById('app');app.innerHTML='hello world';
 const sel=getSelection();sel.removeAllRanges();const range=document.createRange();range.selectNodeContents(app);sel.addRange(range);
 const identity=sel.getRangeAt(0)===range&&sel.getRangeAt(0)===sel.getRangeAt(0);
 const other=document.createRange();other.collapse(true);sel.addRange(other);
 const aborted=sel.rangeCount===1&&sel.getRangeAt(0)===range;
 range.setStart(app.firstChild,6);const live=sel.anchorOffset===6&&sel.toString()==='world'&&sel.type==='Range';
 sel.collapse(app.firstChild,0);sel.extend(app.firstChild,5);
 const fwd=sel.toString()==='hello'&&sel.direction==='forward'&&sel.containsNode(app.firstChild,true);
 sel.collapse(app.firstChild,5);sel.extend(app.firstChild,0);const bwd=sel.direction==='backward'&&sel.anchorOffset===5&&sel.focusOffset===0;
 sel.setBaseAndExtent(app.firstChild,6,app.firstChild,11);sel.deleteFromDocument();
 return{identity,aborted,live,fwd,bwd,text:app.textContent,collapsed:sel.isCollapsed};});
 return{ok:r.identity&&r.aborted&&r.live&&r.fwd&&r.bwd&&r.text==='hello '&&r.collapsed,r};});

await runCheck('6 selectionchange coalesced + mutation-driven',async()=>{
 await ev(()=>{window.__sc=0;const app=document.getElementById('app');app.innerHTML='hello world';});
 const r=await ev(async()=>{const sel=getSelection();const app=document.getElementById('app');
  sel.collapse(app.firstChild,1);sel.extend(app.firstChild,3);sel.extend(app.firstChild,5);
  await new Promise(res=>setTimeout(res,80));const coalesced=window.__sc;
  // Mutation moving the selection range queues another.
  app.firstChild.insertData(0,'>>');
  await new Promise(res=>setTimeout(res,80));
  return{coalesced,afterMutation:window.__sc,anchor:sel.anchorOffset,focus:sel.focusOffset};});
 return{ok:r.coalesced===1&&r.afterMutation===2&&r.anchor===3&&r.focus===7,r};});

await runCheck('7 text control UTF-16/direction + shadow masking',async()=>{const r=await ev(()=>{const i=document.getElementById('i');i.value='a\u{1F600}b';
 i.setSelectionRange(1,3,'backward');const tc={start:i.selectionStart,end:i.selectionEnd,dir:i.selectionDirection};
 i.select();const all={start:i.selectionStart,end:i.selectionEnd,dir:i.selectionDirection};
 const sel=getSelection();sel.removeAllRanges();const span=window.__sr.getElementById('in');
 const range=document.createRange();range.setStart(span.firstChild,0);range.setEnd(span.firstChild,6);sel.addRange(range);
 const host=document.getElementById('host');
 return{tc,all,anchorIsHost:sel.anchorNode===host,focusIsHost:sel.focusNode===host,
  anchorOffset:sel.anchorOffset,focusOffset:sel.focusOffset,hostIndex:[...document.body.childNodes].indexOf(host),
  rangeUnmasked:sel.getRangeAt(0)===range&&sel.getRangeAt(0).startContainer===span.firstChild};});
 return{ok:r.tc.start===1&&r.tc.end===3&&r.tc.dir==='backward'&&r.all.start===0&&r.all.end===4&&r.all.dir==='forward'
  &&r.anchorIsHost&&r.focusIsHost&&r.anchorOffset===r.hostIndex&&r.focusOffset===r.hostIndex+1&&r.rangeUnmasked,r};});

await runCheck('8 host Ctrl+A + contenteditable caret',async()=>{
 await ev(()=>{window.__ss=0;getSelection().removeAllRanges();document.getElementById('i').focus();});
 await page.keyboard.down('Control');await page.keyboard.press('a');await page.keyboard.up('Control');
 const input=await ev(()=>{const i=document.getElementById('i');return{start:i.selectionStart,end:i.selectionEnd,ss:window.__ss};});
 await ev(()=>{const ce=document.getElementById('ce');ce.textContent='edit me';ce.focus();getSelection().collapse(ce.firstChild,4);});
 await page.keyboard.down('Shift');await page.keyboard.press('ArrowRight');await page.keyboard.press('ArrowRight');await page.keyboard.up('Shift');
 const extended=await ev(()=>getSelection().toString());
 await page.keyboard.type('X');
 const typed=await ev(()=>{const ce=document.getElementById('ce');return{text:ce.textContent,anchor:getSelection().anchorOffset};});
 await page.keyboard.press('Backspace');
 const deleted=await ev(()=>document.getElementById('ce').textContent);
 return{ok:input.start===0&&input.end===4&&input.ss>=1&&extended===' m'&&typed.text==='editXe'&&typed.anchor===5&&deleted==='edite',
  r:{input,extended,typed,deleted}};});

const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length&&results.length===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m236] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
