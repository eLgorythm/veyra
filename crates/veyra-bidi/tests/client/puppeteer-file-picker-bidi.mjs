// Gate M226 (Puppeteer BiDi): showOpenFilePicker + cancel.
import http from 'node:http';import fs from 'node:fs';import os from 'node:os';import path from 'node:path';
import { spawn } from 'node:child_process';import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const tmpA=path.join(os.tmpdir(),'veyra-m226-a.txt');fs.writeFileSync(tmpA,'hello');
const tmpB=path.join(os.tmpdir(),'veyra-m226-b.txt');fs.writeFileSync(tmpB,'world');
const srv=http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end("<!doctype html><body><input type=file id=f><script>\nwindow.__ev=[];const f=document.getElementById('f');\nf.addEventListener('cancel',()=>window.__ev.push('cancel'));\nf.addEventListener('change',()=>window.__ev.push('change'));\nwindow.__pick=(opts)=>{window.__res='pending';showOpenFilePicker(opts).then(async hs=>{\n const file=await hs[0].getFile();const txt=await file.text();\n window.__res=hs.length+':'+hs[0].kind+':'+hs[0].name+':'+txt+':'+(hs[0] instanceof FileSystemFileHandle)+':'+(hs[0] instanceof FileSystemHandle);\n}).catch(e=>{window.__res='err:'+e.name+':'+(e instanceof DOMException)});};\n</script></body>");});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['bidi','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const ws=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);const c=()=>{const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);if(m){clearTimeout(t);resolve(m[1]);}else setTimeout(c,50);};c();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m226-bidi] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0;
try{const browser=await puppeteer.connect({browserWSEndpoint:ws,protocol:'webDriverBiDi'});const page=await browser.newPage();page.setDefaultTimeout(15000);
await page.goto(origin+'/');await new Promise(r=>setTimeout(r,800));

  const pick = async (opts, files) => {
    const [chooser] = await Promise.all([page.waitForFileChooser({timeout:8000}), page.evaluate((o)=>window.__pick(o), opts)]);
    await chooser.accept(files); await new Promise(r=>setTimeout(r,400));
    return page.evaluate(()=>window.__res);
  };
  await runCheck('1 picker accept handle', async()=>{const v=await pick(undefined,[tmpA]);return{ok:v==='1:file:veyra-m226-a.txt:hello:true:true',v}});
  await runCheck('2 picker multiple', async()=>{const v=await pick({multiple:true},[tmpA,tmpB]);return{ok:v.startsWith('2:file:'),v}});
  await runCheck('3 picker cancel AbortError', async()=>{const v=await pick(undefined,[]);return{ok:v==='err:AbortError:true',v}});
  await runCheck('4 input cancel event', async()=>{
    const [chooser]=await Promise.all([page.waitForFileChooser({timeout:8000}),page.click('#f')]);
    await chooser.accept([]); await new Promise(r=>setTimeout(r,300));
    const v=await page.evaluate(()=>window.__ev.join(',')); return{ok:v==='cancel',v}});
  await runCheck('5 input accept change', async()=>{
    const [chooser]=await Promise.all([page.waitForFileChooser({timeout:8000}),page.click('#f')]);
    await chooser.accept([tmpA]); await new Promise(r=>setTimeout(r,300));
    const v=await page.evaluate(()=>window.__ev.join(',')); return{ok:v==='cancel,change',v}});
  await runCheck('6 picker types option', async()=>{const v=await pick({types:[{description:'Text',accept:{'text/plain':['.txt']}}]},[tmpA]);return{ok:v.includes(':hello:'),v}});
  await runCheck('7 picker after cancel', async()=>{const v=await pick(undefined,[tmpB]);return{ok:v.includes('veyra-m226-b.txt'),v}});
  await runCheck('8 globals exist', async()=>{const v=await page.evaluate(()=>typeof showOpenFilePicker+':'+typeof FileSystemFileHandle);return{ok:v==='function:function',v}});

const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m226-bidi] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
