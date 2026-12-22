// Gate: dialog completion M227 (Puppeteer BiDi). Twin: playwright-dialog-completion.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const pageHtml = `<!doctype html><title>Gate</title><style>
dialog:modal{width:333px}
dialog{width:220px}
</style><body>
<button id=bg>background</button><button id=bg2>second</button>
<dialog id=d><button id=a>A</button><button id=b>B</button>
<dialog id=inner><button id=ia>IA</button><button id=ib>IB</button></dialog></dialog>
<script>
window.__events=[];
const d=document.getElementById('d');
d.addEventListener('close',()=>window.__events.push('close'));
document.getElementById('bg').addEventListener('click',()=>window.__events.push('bgclick'));
</script></body>`;
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end(pageHtml); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore','pipe','pipe'] });
let out='', err=''; proc.stdout.on('data',d=>out+=d); proc.stderr.on('data',d=>err+=d);
const endpoint = await new Promise((resolve,reject)=>{ const t=setTimeout(()=>reject(new Error(err)),10000);
  const check=()=>{ const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if(m){clearTimeout(t);resolve(m[1]);} else setTimeout(check,50); }; check(); });
const results=[];
const record=(name,ok,detail='')=>{results.push({name,ok:!!ok});console.error(`[m227] ${ok?'PASS':'FAIL'} ${name}${ok?'':': '+detail}`);};
const runCheck=async(name,fn)=>{try{const r=await fn();record(name,r?.ok===true,JSON.stringify(r));}catch(e){record(name,false,String(e?.message??e));}};
let code=0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' });
  const page = await browser.newPage(); page.setDefaultTimeout(30000);
  const pressTab = () => page.keyboard.press('Tab');
  const pressShiftTab = async () => { await page.keyboard.down('Shift'); await page.keyboard.press('Tab'); await page.keyboard.up('Shift'); };
  const pressEscape = () => page.keyboard.press('Escape');
  const mouseClick = (x,y) => page.mouse.click(x,y);

  await page.goto(origin + '/');
  await runCheck('1 :modal matches and styles', async () => {
    const r = await page.evaluate(() => {
      const d = document.getElementById('d');
      const before = d.matches(':modal');
      d.showModal();
      return { before, after: d.matches(':modal'),
        q: document.querySelector('dialog:modal')?.id,
        };
    });
    const bg = await page.evaluate(() => Math.round(document.getElementById('d').getBoundingClientRect().width));
    return { ok: r.before === false && r.after === true && r.q === 'd' && bg > 300, r, bg };
  });
  await runCheck('2 Tab cycles inside modal', async () => {
    const seq = [];
    seq.push(await page.evaluate(() => document.activeElement.id));
    await pressTab(); seq.push(await page.evaluate(() => document.activeElement.id));
    await pressTab(); seq.push(await page.evaluate(() => document.activeElement.id));
    await pressTab(); seq.push(await page.evaluate(() => document.activeElement.id));
    return { ok: seq.join() === 'a,b,a,b', seq };
  });
  await runCheck('3 Shift+Tab reverse wrap', async () => {
    await pressShiftTab();
    const id = await page.evaluate(() => document.activeElement.id);
    return { ok: id === 'a', id };
  });
  await runCheck('4 inert focus background blocked', async () => {
    const id = await page.evaluate(() => {
      document.getElementById('bg').focus();
      return document.activeElement.id;
    });
    return { ok: id === 'a', id };
  });
  await runCheck('5 inert hit-test background', async () => {
    const r = await page.evaluate(() => {
      const bg = document.getElementById('bg').getBoundingClientRect();
      const el = document.elementFromPoint(bg.left + 2, bg.top + 2);
      return { hit: el ? el.id : null, x: bg.left + 2, y: bg.top + 2 };
    });
    await mouseClick(r.x, r.y);
    const ev = await page.evaluate(() => window.__events);
    return { ok: r.hit === 'd' && !ev.includes('bgclick'), r, ev };
  });
  await runCheck('6 close event async', async () => {
    const sync = await page.evaluate(() => {
      window.__events.length = 0;
      document.getElementById('d').close();
      return [...window.__events];
    });
    await page.waitForFunction(() => window.__events.includes('close'), { timeout: 5000 }).catch(() => {});
    const after = await page.evaluate(() => window.__events);
    return { ok: sync.length === 0 && after.includes('close'), sync, after };
  });
  await runCheck('7 nested modal trap and Esc inner only', async () => {
    await page.evaluate(() => {
      document.getElementById('d').showModal();
      document.getElementById('inner').showModal();
    });
    const seq = [await page.evaluate(() => document.activeElement.id)];
    await pressTab(); seq.push(await page.evaluate(() => document.activeElement.id));
    await pressTab(); seq.push(await page.evaluate(() => document.activeElement.id));
    await pressEscape();
    await new Promise(r => setTimeout(r, 300));
    const r = await page.evaluate(() => ({
      inner: document.getElementById('inner').open,
      outer: document.getElementById('d').open,
      modal: document.querySelectorAll('dialog:modal').length }));
    return { ok: seq.join() === 'ia,ib,ia' && r.inner === false && r.outer === true && r.modal === 1, seq, r };
  });
  await runCheck('8 Tab traverses document without modal', async () => {
    await page.evaluate(() => { document.getElementById('d').close(); document.getElementById('bg').focus(); });
    await pressTab();
    const id = await page.evaluate(() => document.activeElement.id);
    return { ok: id === 'bg2', id };
  });

  await browser.close();
} catch(e) { console.error(e); code=1; }
finally { proc.kill(); srv.close(); }
const failed=results.filter(r=>!r.ok).map(r=>r.name);
console.log(JSON.stringify({ok:failed.length===0&&results.length===8,passed:results.filter(r=>r.ok).length,failed}));
process.exit(code || (failed.length?1:0));
