// Gate M234 (Puppeteer BiDi): navigator + window globals/console/performance. Twin: playwright-navigator-window.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><body>gate</body>`;

let beaconBody='';
const srv = http.createServer((req,res)=>{
  if(req.url==='/beacon'){let body='';req.on('data',d=>body+=d);req.on('end',()=>{beaconBody=body;res.writeHead(200,{'content-type':'text/plain','cache-control':'no-store'});res.end('ok');});return;}
  if(req.url==='/beacon-check'){res.writeHead(200,{'content-type':'text/plain','cache-control':'no-store'});res.end(beaconBody);return;}
  res.writeHead(200,{'content-type':'text/html','cache-control':'no-store'});
  res.end(pageHtml);
});

await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m234] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0,browser;
try{browser=await puppeteer.connect({browserWSEndpoint:endpoint,protocol:'webDriverBiDi'});
const page=await browser.newPage();page.setDefaultTimeout(30000);
await page.goto(origin+'/');await new Promise(r=>setTimeout(r,600));
const ev=(fn,arg)=>page.evaluate(fn,arg);

await runCheck('1 navigator identity/language/hardware',async()=>{const r=await ev(()=>({lang:navigator.language,langs:navigator.languages,hw:navigator.hardwareConcurrency,appName:navigator.appName,appCodeName:navigator.appCodeName,product:navigator.product,vendor:navigator.vendor,cookie:navigator.cookieEnabled,pdf:navigator.pdfViewerEnabled,webdriver:navigator.webdriver,dnt:navigator.doNotTrack,java:navigator.javaEnabled(),plugins:navigator.plugins.length,mimes:navigator.mimeTypes.length,pluginItem:navigator.plugins.item(0),ua:typeof navigator.userAgent,onLine:typeof navigator.onLine,absent:[navigator.share,navigator.getBattery,navigator.mediaDevices,navigator.serviceWorker,navigator.bluetooth].every(v=>v===undefined),geo:typeof navigator.geolocation?.getCurrentPosition==='function'&&typeof navigator.geolocation?.watchPosition==='function'}));
 return{ok:typeof r.lang==='string'&&r.lang.length>=2&&r.langs[0]===r.lang&&Number.isInteger(r.hw)&&r.hw>=1&&r.appName==='Netscape'&&r.appCodeName==='Mozilla'&&r.product==='Gecko'&&r.vendor===''&&r.cookie===true&&r.pdf===false&&r.webdriver===false&&r.dnt===null&&r.java===false&&r.plugins===0&&r.mimes===0&&r.pluginItem===null&&r.ua==='string'&&r.onLine==='boolean'&&r.absent&&r.geo,r};});
await runCheck('2 sendBeacon real POST + vibrate/activation/connection',async()=>{const r=await ev(async()=>{const sent=navigator.sendBeacon('/beacon','hello-beacon');const bad=navigator.sendBeacon('ftp://example.invalid/x','no');let vibErr='';try{navigator.vibrate();}catch(e){vibErr=e.name;}const vib=navigator.vibrate(100);await new Promise(res=>setTimeout(res,150));const got=await (await fetch('/beacon-check')).text();return{sent,bad,vib,vibErr,got,hasBeen:typeof navigator.userActivation.hasBeenActive,isActive:typeof navigator.userActivation.isActive,eff:navigator.connection.effectiveType,down:navigator.connection.downlink,rtt:navigator.connection.rtt,save:navigator.connection.saveData};});
 return{ok:r.sent===true&&r.bad===false&&r.vib===false&&r.vibErr==='TypeError'&&r.got==='hello-beacon'&&r.hasBeen==='boolean'&&r.isActive==='boolean'&&r.eff==='4g'&&r.down>0&&r.rtt>=0&&r.save===false,r};});
await runCheck('3 storage/permissions/locks',async()=>{const r=await ev(async()=>{localStorage.setItem('m234','x'.repeat(64));const est=await navigator.storage.estimate();const persisted=await navigator.storage.persisted();const persist=await navigator.storage.persist();const geo=await navigator.permissions.query({name:'geolocation'});const clip=await navigator.permissions.query({name:'clipboard-read'});let permErr='';try{await navigator.permissions.query({name:'nope-nope'});}catch(e){permErr=e.name;}
 const order=[];const p1=navigator.locks.request('gate-lock',async()=>{order.push('start');await new Promise(res=>setTimeout(res,60));order.push('end');return 'one';});
 const p2=navigator.locks.request('gate-lock',async()=>{order.push('second');return 'two';});
 let ifAvail='unset';const p3=navigator.locks.request('gate-lock',{ifAvailable:true},async(lock)=>{ifAvail=lock===null?'null':'got';});
 const q=await navigator.locks.query();const heldNames=q.held.map(l=>l.name);
 const vals=await Promise.all([p1,p2,p3]);
 return{usage:est.usage,quota:est.quota,persisted,persist,geo:geo.state,clip:clip.state,permErr,order,vals,ifAvail,heldNames};});
 return{ok:r.usage>0&&r.quota===5*1024*1024&&r.persisted===false&&r.persist===false&&r.geo==='denied'&&(r.clip==='prompt'||r.clip==='granted')&&r.permErr==='TypeError'&&r.order.join(',')==='start,end,second'&&r.vals[0]==='one'&&r.vals[1]==='two'&&r.ifAvail==='null'&&r.heldNames.includes('gate-lock'),r};});
await runCheck('4 window globals/screen/dialogs',async()=>{const r=await ev(()=>{window.status='m234';return{selfIsWindow:self===window,screenW:screen.width,innerW:innerWidth,screenH:screen.height,innerH:innerHeight,availW:screen.availWidth,depth:screen.colorDepth,orient:screen.orientation.type,origin,locOrigin:location.origin,outerW:outerWidth,outerH:outerHeight,vvW:visualViewport.width,vvScale:visualViewport.scale,coi:crossOriginIsolated,status:window.status,alertRet:typeof alert('x'),confirmRet:confirm('x'),promptRet:prompt('x'),printRet:typeof print(),screenX};});
 return{ok:r.selfIsWindow&&r.screenW===r.innerW&&r.screenH===r.innerH&&r.availW===r.innerW&&r.depth===24&&(r.orient==='landscape-primary'||r.orient==='portrait-primary')&&r.origin===r.locOrigin&&r.outerW===r.innerW&&r.outerH===r.innerH&&r.vvW===r.innerW&&r.vvScale===1&&r.coi===false&&r.status==='m234'&&r.alertRet==='undefined'&&r.confirmRet===false&&r.promptRet===null&&r.printRet==='undefined'&&r.screenX===0,r};});
await runCheck('5 requestIdleCallback + cancel',async()=>{const r=await ev(async()=>{let cancelledFired=false;const cancelId=requestIdleCallback(()=>{cancelledFired=true;});cancelIdleCallback(cancelId);
 const deadline=await Promise.race([new Promise(res=>{const id=requestIdleCallback(d=>res({idType:typeof id,remaining:d.timeRemaining(),didTimeout:d.didTimeout}));}),new Promise(res=>setTimeout(()=>res(null),4000))]);
 await new Promise(res=>setTimeout(res,200));return{deadline,cancelledFired};});
 return{ok:r.deadline&&r.deadline.idType==='number'&&r.deadline.remaining>=0&&r.deadline.remaining<=50&&typeof r.deadline.didTimeout==='boolean'&&r.cancelledFired===false,r};});
await runCheck('6 EventTarget/Image/Audio/Option ctors',async()=>{const r=await ev(()=>{const et=new EventTarget();const seen=[];const handler={handleEvent(e){seen.push('handle:'+(e.target===et)+':'+(e.currentTarget===et));}};et.addEventListener('ping',handler);let onceCount=0;et.addEventListener('ping',()=>{onceCount++;},{once:true});const removed=()=>seen.push('removed');et.addEventListener('ping',removed);et.removeEventListener('ping',removed);
 et.dispatchEvent(new Event('ping'));et.dispatchEvent(new Event('ping'));
 const img=new Image(10,20);const audio=new Audio();const opt=new Option('Text','v',false,true);
 let plainErr='';try{Image();}catch(e){plainErr=e.name;}
 return{seen,onceCount,imgTag:img.tagName,imgW:img.width,imgH:img.height,audioTag:audio.tagName,preload:audio.preload,optTag:opt.tagName,optText:opt.text,optValue:opt.value,optSelected:opt.selected,plainErr};});
 return{ok:r.seen.join(',')==='handle:true:true,handle:true:true'&&r.onceCount===1&&r.imgTag==='IMG'&&r.imgW===10&&r.imgH===20&&r.audioTag==='AUDIO'&&r.preload==='auto'&&r.optTag==='OPTION'&&r.optText==='Text'&&r.optValue==='v'&&r.optSelected===true&&r.plainErr==='TypeError',r};});
await runCheck('7 DOMMatrix/DOMPoint math',async()=>{const r=await ev(()=>{const id=new DOMMatrix();const t=new DOMMatrix('translate(10px, 20px)');const p=t.transformPoint(new DOMPoint(1,2));const rot=new DOMMatrix('rotate(90deg)').transformPoint(new DOMPoint(1,0));const m=new DOMMatrix([2,0,0,3,5,7]);const inv=m.inverse();const prod=m.multiply(inv);const sing=new DOMMatrix('scale(0)').inverse();const pt=new DOMPoint(3,4).matrixTransform(t);const from=DOMMatrix.fromMatrix(m);m.a=9;
 return{isId:id.isIdentity,a:id.a,px:p.x,py:p.y,rx:rot.x,ry:rot.y,prodA:prod.a,prodD:prod.d,singNaN:Number.isNaN(sing.a),ptx:pt.x,pty:pt.y,fromA:from.a,setA:m.a,str:String(t),is2D:t.is2D};});
 return{ok:r.isId&&r.a===1&&r.px===11&&r.py===22&&Math.abs(r.rx)<1e-9&&Math.abs(r.ry-1)<1e-9&&Math.abs(r.prodA-1)<1e-9&&Math.abs(r.prodD-1)<1e-9&&r.singNaN&&r.ptx===13&&r.pty===24&&r.fromA===2&&r.setA===9&&r.str.startsWith('matrix(')&&r.is2D===true,r};});
await runCheck('8 console batch + performance entries',async()=>{const r=await ev(()=>{const fns=['trace','dir','dirxml','table','group','groupCollapsed','groupEnd','count','countReset','assert','clear'].every(n=>typeof console[n]==='function');
 console.count('m234');console.count('m234');console.countReset('m234');console.group('g');console.log('inside');console.groupEnd();console.assert(true,'ok');console.assert(false,'boom');console.dir({a:1});console.table([{x:1},{x:2}]);console.trace('t');
 performance.mark('m234-a');const b=performance.mark('m234-b',{detail:{n:42}});const measure=performance.measure('m234-m','m234-a','m234-b');
 const marks=performance.getEntriesByType('mark').map(e=>e.name);const byName=performance.getEntriesByName('m234-m');const all=performance.getEntries();const nav=performance.getEntriesByType('navigation');
 let syntaxErr='';try{performance.measure('bad','no-such-mark');}catch(e){syntaxErr=e.name;}
 performance.clearMarks('m234-a');const afterClear=performance.getEntriesByName('m234-a').length;
 performance.clearMeasures();const measuresAfter=performance.getEntriesByType('measure').length;
 return{fns,detail:b.detail,measureDur:measure.duration,measureType:measure.entryType,marks,byNameLen:byName.length,hasNav:all.some(e=>e.entryType==='navigation'),navLen:nav.length,navType:nav[0]?.type,syntaxErr,afterClear,measuresAfter};});
 return{ok:r.fns&&r.detail.n===42&&r.measureDur>=0&&r.measureType==='measure'&&r.marks.includes('m234-a')&&r.marks.includes('m234-b')&&r.byNameLen===1&&r.hasNav&&r.navLen===1&&r.navType==='navigate'&&r.syntaxErr==='SyntaxError'&&r.afterClear===0&&r.measuresAfter===0,r};});

const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length&&results.length===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m234] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
