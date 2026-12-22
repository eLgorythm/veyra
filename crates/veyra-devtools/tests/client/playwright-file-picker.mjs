// Gate M226 (Playwright CDP): showOpenFilePicker + cancel.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv=http.createServer((req,res)=>{res.writeHead(200,{'content-type':'text/html'});res.end("<!doctype html><body><input type=file id=f><script>\nwindow.__ev=[];const f=document.getElementById('f');\nf.addEventListener('cancel',()=>window.__ev.push('cancel'));\nf.addEventListener('change',()=>window.__ev.push('change'));\nwindow.__pick=(opts)=>{window.__res='pending';showOpenFilePicker(opts).then(async hs=>{\n const file=await hs[0].getFile();const txt=await file.text();\n window.__res=hs.length+':'+hs[0].kind+':'+hs[0].name+':'+txt+':'+(hs[0] instanceof FileSystemFileHandle)+':'+(hs[0] instanceof FileSystemHandle);\n}).catch(e=>{window.__res='err:'+e.name+':'+(e instanceof DOMException)});};\n</script></body>");});
await new Promise(r=>srv.listen(0,'127.0.0.1',r));
const origin=`http://127.0.0.1:${srv.address().port}`;
const proc=spawn(veyraBin,['devtools','--port','0'],{stdio:['ignore','pipe','pipe']});
let out='',err='';proc.stdout.on('data',d=>out+=d);proc.stderr.on('data',d=>err+=d);
const port=await new Promise((resolve,reject)=>{const t=setTimeout(()=>reject(new Error(err)),10000);const c=()=>{const m=out.match(/listening on 127\.0\.0\.1:(\d+)/);if(m){clearTimeout(t);resolve(Number(m[1]));}else setTimeout(c,50);};c();});
const results=[];const record=(n,ok,d='')=>{results.push({name:n,ok:!!ok});console.error(`[m226] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`);};
const runCheck=async(n,fn)=>{try{const r=await fn();record(n,r?.ok===true,JSON.stringify(r));}catch(e){record(n,false,String(e?.message??e));}};
let code=0,browser;
try{browser=await chromium.connectOverCDP(`http://127.0.0.1:${port}`);const page=await browser.newPage();page.setDefaultTimeout(15000);
await page.goto(origin+'/');await page.waitForTimeout(600);

  const pick = async (opts, files) => {
    const [chooser] = await Promise.all([page.waitForEvent('filechooser',{timeout:8000}), page.evaluate((o)=>window.__pick(o), opts)]);
    await chooser.setFiles(files); await page.waitForTimeout(400);
    return page.evaluate(()=>window.__res);
  };
  await runCheck('1 picker accept handle', async()=>{const v=await pick(undefined,{name:'a.txt',mimeType:'text/plain',buffer:Buffer.from('hello')});return{ok:v==='1:file:a.txt:hello:true:true',v}});
  await runCheck('2 picker multiple', async()=>{const v=await pick({multiple:true},[{name:'a.txt',mimeType:'text/plain',buffer:Buffer.from('x')},{name:'b.txt',mimeType:'text/plain',buffer:Buffer.from('y')}]);return{ok:v.startsWith('2:file:a.txt'),v}});
  await runCheck('3 picker cancel AbortError', async()=>{const v=await pick(undefined,[]);return{ok:v==='err:AbortError:true',v}});
  await runCheck('4 input cancel event', async()=>{
    const session=await page.context().newCDPSession(page);
    await session.send('Page.enable');await session.send('Page.setInterceptFileChooserDialog',{enabled:true});
    await page.click('#f'); await page.waitForTimeout(300);
    await session.send('Page.handleFileChooser',{action:'cancel'}); await page.waitForTimeout(300);
    const v=await page.evaluate(()=>window.__ev.join(',')); return{ok:v==='cancel',v}});
  await runCheck('5 input accept change no cancel', async()=>{
    const [chooser]=await Promise.all([page.waitForEvent('filechooser',{timeout:8000}),page.click('#f')]);
    await chooser.setFiles({name:'c.txt',mimeType:'text/plain',buffer:Buffer.from('z')}); await page.waitForTimeout(300);
    const v=await page.evaluate(()=>window.__ev.join(',')); return{ok:v==='cancel,change',v}});
  await runCheck('6 picker types option', async()=>{const v=await pick({types:[{description:'Text',accept:{'text/plain':['.txt']}}]},{name:'t.txt',mimeType:'text/plain',buffer:Buffer.from('typed')});return{ok:v.includes(':typed:'),v}});
  await runCheck('7 picker after cancel works', async()=>{const v=await pick(undefined,{name:'d.txt',mimeType:'text/plain',buffer:Buffer.from('again')});return{ok:v.includes('d.txt:again'),v}});
  await runCheck('8 globals exist', async()=>{const v=await page.evaluate(()=>typeof showOpenFilePicker+':'+typeof FileSystemFileHandle);return{ok:v==='function:function',v}});

const passed=results.filter(r=>r.ok).length;console.log(JSON.stringify({ok:passed===results.length,passed,failed:results.filter(r=>!r.ok).map(r=>r.name)}));
if(passed!==results.length)code=1;await browser.close().catch(()=>{});
}catch(e){console.error('[m226] '+e.message);code=1;}finally{proc.kill();srv.close();}
process.exit(code);
