// Gate M235 (Puppeteer BiDi): event constructors + MouseEvent modifiers. Twin: playwright-event-ctors.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body style="margin:0"><div id="box" style="position:absolute;left:50px;top:40px;width:100px;height:50px">box</div><script>window.__host=[];for(const t of ['mousemove','mousedown','mouseup'])document.addEventListener(t,e=>window.__host.push({t,shift:e.shiftKey,ctrl:e.ctrlKey,mvx:e.movementX,mvy:e.movementY,offX:e.offsetX,pageX:e.pageX,which:e.which}));</script></body>`;
const srv = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html','cache-control':'no-store'});res.end(pageHtml);});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m235] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0,browser;
try{browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});
const page=await browser.newPage();page.setDefaultTimeout(30000);
await page.goto(origin+'/');await new Promise(r=>setTimeout(r,600));
const ev=(fn,arg)=>page.evaluate(fn,arg);

await runCheck('1 Pointer/Wheel/Drag/Clipboard ctors',async()=>{const r=await ev(()=>{const p=new PointerEvent('pointerdown',{pointerId:7,pointerType:'pen',isPrimary:true,pressure:0.5,tiltX:10,clientX:3,ctrlKey:true,bubbles:true});
 const w=new WheelEvent('wheel',{deltaY:120,deltaMode:1});const dt=new DataTransfer();const d=new DragEvent('drop',{dataTransfer:dt});const c=new ClipboardEvent('paste',{clipboardData:dt});
 return{chain:p instanceof PointerEvent&&p instanceof MouseEvent&&p instanceof UIEvent&&p instanceof Event,pid:p.pointerId,pt:p.pointerType,prim:p.isPrimary,pres:p.pressure,tilt:p.tiltX,w:p.width,cx:p.clientX,ctrl:p.ctrlKey,mod:p.getModifierState('Control'),coal:Array.isArray(p.getCoalescedEvents()),dy:w.deltaY,dm:w.deltaMode,consts:WheelEvent.DOM_DELTA_PIXEL===0&&WheelEvent.DOM_DELTA_LINE===1&&w.DOM_DELTA_PAGE===2,dtOk:d.dataTransfer===dt,clipOk:c.clipboardData===dt,nullDt:new DragEvent('drag').dataTransfer===null,tag:Object.prototype.toString.call(p)};});
 return{ok:r.chain&&r.pid===7&&r.pt==='pen'&&r.prim&&r.pres===0.5&&r.tilt===10&&r.w===1&&r.cx===3&&r.ctrl&&r.mod&&r.coal&&r.dy===120&&r.dm===1&&r.consts&&r.dtOk&&r.clipOk&&r.nullDt&&r.tag==='[object PointerEvent]',r};});
await runCheck('2 UI/Focus/Composition + reparented chains',async()=>{const r=await ev(()=>{const box=document.getElementById('box');const f=new FocusEvent('focus',{relatedTarget:box,detail:2});const c=new CompositionEvent('compositionupdate',{data:'x'});
 const u=new UIEvent('resize',{detail:5});return{focusChain:f instanceof FocusEvent&&f instanceof UIEvent&&f instanceof Event,rel:f.relatedTarget===box,detail:f.detail,view:f.view,data:c.data,compChain:c instanceof UIEvent,uiDetail:u.detail,mouseUI:new MouseEvent('click') instanceof UIEvent,kbdUI:new KeyboardEvent('keydown',{keyCode:65}) instanceof UIEvent,kbdWhich:new KeyboardEvent('keydown',{keyCode:65}).which,inputUI:new InputEvent('input') instanceof UIEvent,touchUI:new TouchEvent('touchstart') instanceof UIEvent};});
 return{ok:r.focusChain&&r.rel&&r.detail===2&&r.view===null&&r.data==='x'&&r.compChain&&r.uiDetail===5&&r.mouseUI&&r.kbdUI&&r.kbdWhich===65&&r.inputUI&&r.touchUI,r};});
await runCheck('3 Hash/Pop/Storage/Close ctors',async()=>{const r=await ev(()=>{const h=new HashChangeEvent('hashchange',{oldURL:'http://x/#a',newURL:'http://x/#b'});const p=new PopStateEvent('popstate',{state:{n:1}});const s=new StorageEvent('storage',{key:'k',oldValue:'1',newValue:'2',url:'http://x/',storageArea:localStorage});const c=new CloseEvent('close',{wasClean:true,code:1000,reason:'bye'});
 return{old:h.oldURL,newU:h.newURL,state:p.state,hasUA:p.hasUAVisualTransition,key:s.key,ov:s.oldValue,nv:s.newValue,url:s.url,area:s.storageArea===localStorage,clean:c.wasClean,code:c.code,reason:c.reason,defaults:new StorageEvent('storage').key===null&&new CloseEvent('close').code===0};});
 return{ok:r.old.endsWith('#a')&&r.newU.endsWith('#b')&&r.state.n===1&&r.hasUA===false&&r.key==='k'&&r.ov==='1'&&r.nv==='2'&&r.url==='http://x/'&&r.area&&r.clean&&r.code===1000&&r.reason==='bye'&&r.defaults,r};});
await runCheck('4 Animation/Transition/Toggle/BeforeUnload/Submit/FormData',async()=>{const r=await ev(()=>{const a=new AnimationEvent('animationend',{animationName:'fade',elapsedTime:0.5,pseudoElement:'::before'});const t=new TransitionEvent('transitionend',{propertyName:'opacity',elapsedTime:1});
 const tg=new ToggleEvent('toggle',{oldState:'closed',newState:'open'});const b=new BeforeUnloadEvent('beforeunload');b.returnValue='sure?';const box=document.getElementById('box');const s=new SubmitEvent('submit',{submitter:box});const f=new FormDataEvent('formdata');f.formData.append('a','1');
 return{an:a.animationName,ae:a.elapsedTime,ap:a.pseudoElement,tp:t.propertyName,te:t.elapsedTime,old:tg.oldState,newS:tg.newState,rv:b.returnValue,sub:s.submitter===box,fd:f.formData.get('a'),fdChain:f.formData instanceof FormData};});
 return{ok:r.an==='fade'&&r.ae===0.5&&r.ap==='::before'&&r.tp==='opacity'&&r.te===1&&r.old==='closed'&&r.newS==='open'&&r.rv==='sure?'&&r.sub&&r.fd==='1'&&r.fdChain,r};});
await runCheck('5 MouseEvent modifiers/movement/offset/page synthetic',async()=>{const r=await ev(()=>{const e=new MouseEvent('mousedown',{clientX:60,clientY:50,button:2,shiftKey:true,altKey:true,movementX:4,movementY:-1});
 const box=document.getElementById('box');let seen=null;box.addEventListener('mousedown',ev2=>{seen={offX:ev2.offsetX,offY:ev2.offsetY,pageX:ev2.pageX,pageY:ev2.pageY};},{once:true});box.dispatchEvent(new MouseEvent('mousedown',{clientX:60,clientY:50,bubbles:true}));
 const explicit=new MouseEvent('click',{clientX:1,offsetX:9,pageX:99});
 return{shift:e.shiftKey,alt:e.altKey,ctrl:e.ctrlKey,meta:e.metaKey,modShift:e.getModifierState('Shift'),modCtrl:e.getModifierState('Control'),mvx:e.movementX,mvy:e.movementY,offX:e.offsetX,pageX:e.pageX,x:e.x,y:e.y,which:e.which,seen,expOff:explicit.offsetX,expPage:explicit.pageX};});
 return{ok:r.shift&&r.alt&&!r.ctrl&&!r.meta&&r.modShift&&!r.modCtrl&&r.mvx===4&&r.mvy===-1&&r.offX===60&&r.pageX===60&&r.x===60&&r.y===50&&r.which===3&&r.seen&&r.seen.offX===10&&r.seen.offY===10&&r.seen.pageX===60&&r.expOff===9&&r.expPage===99,r};});
await runCheck('6 on* pointer/touch/animation/transition/fullscreen/visibility',async()=>{const r=await ev(()=>{const box=document.getElementById('box');const seen=[];
 const names=['onpointerdown','onpointerup','onpointermove','ongotpointercapture','ontouchstart','ontouchend','onanimationstart','onanimationend','ontransitionend','onfullscreenchange','onvisibilitychange'];
 const present=names.every(n=>n in box)&&'onvisibilitychange' in document&&'onpointerdown' in window;
 box.onpointerdown=e=>seen.push('pd:'+e.type+':'+(e instanceof PointerEvent));box.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));
 box.ontouchstart=()=>seen.push('ts');box.dispatchEvent(new TouchEvent('touchstart',{bubbles:true}));
 box.onanimationend=e=>seen.push('ae:'+e.animationName);box.dispatchEvent(new AnimationEvent('animationend',{animationName:'fade',bubbles:true}));
 box.ontransitionend=e=>seen.push('te:'+e.propertyName);box.dispatchEvent(new TransitionEvent('transitionend',{propertyName:'opacity',bubbles:true}));
 document.onvisibilitychange=()=>seen.push('vc');document.dispatchEvent(new Event('visibilitychange'));
 const cleared=(()=>{box.onpointerdown=null;return box.onpointerdown===null;})();
 return{present,seen,cleared};});
 return{ok:r.present&&r.seen.join(',')==='pd:pointerdown:true,ts,ae:fade,te:opacity,vc'&&r.cleared,r};});
await runCheck('7 host mouse modifiers + movement',async()=>{
 await ev(()=>{window.__host.length=0;});
 await page.mouse.move(60,50);await page.mouse.move(80,65);
 await page.keyboard.down('Shift');await page.mouse.down();await page.mouse.up();await page.keyboard.up('Shift');
 const r=await ev(()=>window.__host);
 const moves=r.filter(e=>e.t==='mousemove');const down=r.find(e=>e.t==='mousedown');const up=r.find(e=>e.t==='mouseup');
 return{ok:moves.length>=2&&moves[moves.length-1].mvx===20&&moves[moves.length-1].mvy===15&&down&&down.shift===true&&down.ctrl===false&&down.which===1&&up&&up.shift===true,r};});
await runCheck('8 ctor errors + defaults + tags',async()=>{const r=await ev(()=>{let a='',b='',c='';try{PointerEvent('x');}catch(e){a=e.name;}try{new WheelEvent();}catch(e){b=e.name;}try{new CloseEvent();}catch(e){c=e.name;}
 const p=new PointerEvent('pointermove');return{a,b,c,pid:p.pointerId,pt:p.pointerType,prim:p.isPrimary,bubbles:p.bubbles,tag:Object.prototype.toString.call(new WheelEvent('wheel')),focusTag:Object.prototype.toString.call(new FocusEvent('focus')),len:PointerEvent.length,name:PointerEvent.name};});
 return{ok:r.a==='TypeError'&&r.b==='TypeError'&&r.c==='TypeError'&&r.pid===0&&r.pt===''&&r.prim===false&&r.bubbles===false&&r.tag==='[object WheelEvent]'&&r.focusTag==='[object FocusEvent]'&&r.len===1&&r.name==='PointerEvent',r};});

const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length&&results.length===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m235] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
