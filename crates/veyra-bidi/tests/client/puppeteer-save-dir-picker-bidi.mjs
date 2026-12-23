// Gate M229 (Puppeteer BiDi): showSaveFilePicker + createWritable,
// showDirectoryPicker entries/getFileHandle, AbortError.
import http from 'node:http';import fs from 'node:fs';import os from 'node:os';import path from 'node:path';
import { spawn } from 'node:child_process';import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'veyra-m229-bidi-'));
const saveTarget = path.join(root, 'out.txt'); fs.writeFileSync(saveTarget, 'old-content');
const dir = path.join(root, 'chosen'); fs.mkdirSync(path.join(dir, 'sub'), { recursive: true });
fs.writeFileSync(path.join(dir, 'a.txt'), 'hello');
fs.writeFileSync(path.join(dir, 'sub', 'b.txt'), 'world');
const srv=http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end(`<!doctype html><body><script>
window.__save=(opts)=>showSaveFilePicker(opts).then(h=>{window.__saveH=h;return h.kind+':'+h.name+':'+(h instanceof FileSystemFileHandle)+':'+(h instanceof FileSystemHandle);}).catch(e=>'err:'+e.name+':'+(e instanceof DOMException));
window.__dir=(opts)=>showDirectoryPicker(opts).then(h=>{window.__dirH=h;return h.kind+':'+h.name+':'+(h instanceof FileSystemDirectoryHandle);}).catch(e=>'err:'+e.name+':'+(e instanceof DOMException));
</script></body>`);});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const ws=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);const c=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(c,50);};c();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m229-bidi] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0;
try{const browser=await puppeteer.connect({browserWSEndpoint:ws,protocol:'webDriverBiDi'});const page=await browser.newPage();page.setDefaultTimeout(15000);
await page.goto(origin+'/');await new Promise(r=>setTimeout(r,800));
const pick=async(expr,files)=>{
  const [chooser]=await Promise.all([page.waitForFileChooser({timeout:8000}),
    page.evaluate((e)=>{window.__res='pending';eval(e).then(v=>window.__res=v);},expr)]);
  await chooser.accept(files);
  for(let i=0;i<50;i++){const v=await page.evaluate(()=>window.__res);if(v!=='pending')return v;await new Promise(r=>setTimeout(r,100));}
  return 'timeout';
};
await runCheck('1 save accept handle',async()=>{const v=await pick("window.__save({suggestedName:'out.txt'})",[saveTarget]);return{ok:v==='file:out.txt:true:true',v};});
await runCheck('2 writable write close to disk',async()=>{
  const v=await page.evaluate(async()=>{try{const w=await window.__saveH.createWritable();await w.write('saved!');await w.close();return await (await window.__saveH.getFile()).text();}catch(e){return 'err:'+e.name+':'+e.message;}});
  const disk=fs.readFileSync(saveTarget,'utf8');return{ok:v==='saved!'&&disk==='saved!',v,disk};});
await runCheck('3 writable keepExistingData seek truncate',async()=>{
  const v=await page.evaluate(async()=>{const w=await window.__saveH.createWritable({keepExistingData:true});await w.seek(5);await w.write('?');await w.truncate(6);await w.close();return await (await window.__saveH.getFile()).text();});
  const disk=fs.readFileSync(saveTarget,'utf8');return{ok:v==='saved?'&&disk==='saved?',v,disk};});
await runCheck('4 save cancel AbortError',async()=>{const v=await pick('window.__save()',[]);return{ok:v==='err:AbortError:true',v};});
await runCheck('5 directory accept + entries',async()=>{
  const v=await pick('window.__dir()',[dir]);
  const e=await page.evaluate(async()=>{const names=[];for await(const [name,h] of window.__dirH.entries())names.push(name+':'+h.kind);const keys=[];for await(const k of window.__dirH.keys())keys.push(k);return names.join(',')+'|'+keys.join(',');});
  return{ok:v==='directory:chosen:true'&&e==='a.txt:file,sub:directory|a.txt,sub',v,e};});
await runCheck('6 getFileHandle + getDirectoryHandle',async()=>{
  const v=await page.evaluate(async()=>{const a=await window.__dirH.getFileHandle('a.txt');const t=await (await a.getFile()).text();const sub=await window.__dirH.getDirectoryHandle('sub');const vals=[];for await(const h of sub.values())vals.push(h.name);const rel=await window.__dirH.resolve(await sub.getFileHandle('b.txt'));return t+':'+vals.join(',')+':'+rel.join('/');});
  return{ok:v==='hello:b.txt:sub/b.txt',v};});
await runCheck('7 create + removeEntry + errors',async()=>{
  const v=await page.evaluate(async()=>{const c=await window.__dirH.getFileHandle('new.txt',{create:true});const w=await c.createWritable();await w.write('fresh');await w.close();let nf='',tm='';try{await window.__dirH.getFileHandle('nope.txt');}catch(e){nf=e.name;}try{await window.__dirH.getFileHandle('sub');}catch(e){tm=e.name;}await window.__dirH.removeEntry('new.txt');return nf+':'+tm;});
  return{ok:v==='NotFoundError:TypeMismatchError'&&!fs.existsSync(path.join(dir,'new.txt')),v};});
await runCheck('8 directory cancel + globals',async()=>{
  const v=await pick('window.__dir()',[]);
  const g=await page.evaluate(()=>typeof showSaveFilePicker+':'+typeof showDirectoryPicker+':'+typeof FileSystemDirectoryHandle+':'+typeof FileSystemWritableFileStream);
  return{ok:v==='err:AbortError:true'&&g==='function:function:function:function',v,g};});
const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m229-bidi] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
