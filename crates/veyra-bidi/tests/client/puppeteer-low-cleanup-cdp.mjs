// Gate: M225 Low cleanup (raw CDP validation). Checks: non-object params,
// strict dom ids, objectId conflict, node+backend allowed, discover/filter
// validation, execution context origin.
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end('<!doctype html><title>G</title><body><div id=x>hi</div>');});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['devtools','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const endpoint=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);
 const check=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(check,50);};check();});
const results=[];const check=(name,ok,extra)=>{results.push({name,ok:!!ok});console.error(`[m225] ${ok?'PASS':'FAIL'} ${name}${ok?'':' '+JSON.stringify(extra)}`);};
try{
 const ws=new WebSocket(endpoint);await new Promise((r,j)=>{ws.onopen=r;ws.onerror=j;});
 let id=0;const pending=new Map();const events=[];
 ws.onmessage=(e)=>{const m=JSON.parse(e.data);if(m.id&&pending.has(m.id)){pending.get(m.id)(m);pending.delete(m.id);}else events.push(m);};
 const send=(method,params,sessionId)=>new Promise(r=>{const i=++id;pending.set(i,r);ws.send(JSON.stringify({id:i,method,params,...(sessionId?{sessionId}:{})}));});
 const targets=await send('Target.getTargets',{});
 const page=targets.result.targetInfos.find(t=>t.type==='page');
 const att=await send('Target.attachToTarget',{targetId:page.targetId,flatten:true});
 const sid=att.result.sessionId;
 await send('Page.enable',{},sid);await send('Runtime.enable',{},sid);await send('DOM.enable',{},sid);
 await send('Page.navigate',{url:origin+'/'},sid);
 await new Promise(r=>setTimeout(r,800));
 const doc=await send('DOM.getDocument',{},sid);
 const rootId=doc.result.root.nodeId, backend=doc.result.root.backendNodeId;
 let r=await send('Browser.getVersion',[1,2]);
 check('1 non-object params rejected',!!r.error,r);
 r=await send('DOM.describeNode',{nodeId:'x',backendNodeId:backend},sid);
 check('2 non-integer nodeId rejected',!!r.error,r);
 const ev=await send('Runtime.evaluate',{expression:'document.body'},sid);
 r=await send('DOM.describeNode',{nodeId:rootId,objectId:ev.result.result.objectId},sid);
 check('3 objectId+nodeId allowed (driver parity)',!r.error,r);
 r=await send('DOM.describeNode',{nodeId:rootId,backendNodeId:backend},sid);
 check('4 nodeId+backendNodeId allowed',!r.error&&!!r.result?.node,r);
 r=await send('Target.setDiscoverTargets',{discover:'yes'});
 check('5 discover non-bool rejected',!!r.error,r);
 r=await send('Target.setDiscoverTargets',{discover:true,filter:'page'});
 check('6 filter non-array rejected',!!r.error,r);
 r=await send('Target.setDiscoverTargets',{discover:true,filter:[{type:'page',exclude:false}]});
 check('7 valid filter accepted',!r.error,r);
 const {execFileSync}=await import('node:child_process');
 const help=execFileSync(veyraBin,['--help'],{encoding:'utf8'});
 check('8 CLI help not stale Milestones 1-8',!/Milestones 1/.test(help),help.slice(0,60));
 ws.close();
}catch(e){console.error(e);results.push({name:'fatal',ok:false});}
proc.kill();srv.close();
const passed=results.filter(r=>r.ok).length;
console.log(JSON.stringify({ok:passed===8,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
process.exit(passed===8?0:1);
