// M205 ANTRE-2 batch C gate (Playwright CDP). Twin: puppeteer-antre2c-bidi.mjs.
import { chromium } from 'playwright-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = `<!doctype html><style>body{margin:0;width:400px}\n#bd{border-style:solid;border:1px}\n#mv{--m:3px 7px;margin:var(--m)}\n#mw{max-width:100px;margin:0 auto;height:10px}\n#na{height:50px}#nb{height:10px;margin-top:-20px}\n#ac{position:relative;height:200px;width:200px}\n#ax{position:absolute;bottom:0;left:0;width:50px}\n#axin{height:50px}</style><body>\n<div id=bd></div><div id=mv></div><div id=mw></div>\n<div id=na></div><div id=nb></div>\n<div id=ac><div id=ax><div id=axin></div></div></div>\n<select id=s><script>var q=1;</script><option value=a>A</option><option value=b>B</option></select>\n</body>`;
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end(PAGE); });
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre2c] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore','pipe','pipe'] });
let out='', err=''; proc.stdout.on('data', d=>out+=d); proc.stderr.on('data', d=>err+=d);
const cdpPort = await new Promise((resolve, reject) => { const t=setTimeout(()=>reject(new Error('no port '+err)),10000);
  const check=()=>{ const m=out.match(/listening on 127\.0\.0\.1:(\d+)/); if(m){clearTimeout(t);resolve(Number(m[1]));} else setTimeout(check,50); }; check(); });
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/main'); await sleep(300);
  const ev = (fn) => page.evaluate(fn);
  await runCheck('1 border shorthand resets style', async () => {
    const v = await ev(() => getComputedStyle(document.getElementById('bd')).getPropertyValue('border-top-style'));
    return { ok: v === 'none' || v === '', v };
  });
  await runCheck('2 margin var two-value', async () => {
    const v = await ev(() => { const c=getComputedStyle(document.getElementById('mv')); return [c.getPropertyValue('margin-top'),c.getPropertyValue('margin-left')]; });
    return { ok: v[0]==='3px' && v[1]==='7px', v };
  });
  await runCheck('3 max-width auto clamp center', async () => {
    const v = await ev(() => { const r=document.getElementById('mw').getBoundingClientRect(); return [r.width, r.left]; });
    return { ok: Math.abs(v[0]-100)<1 && Math.abs(v[1]-150)<2, v };
  });
  await runCheck('4 negative margin overlap', async () => {
    const v = await ev(() => document.getElementById('nb').getBoundingClientRect().top - document.getElementById('na').getBoundingClientRect().top);
    return { ok: Math.abs(v-30)<2, v };
  });
  await runCheck('5 absolute bottom height-auto', async () => {
    const v = await ev(() => { const c=document.getElementById('ac').getBoundingClientRect(), x=document.getElementById('ax').getBoundingClientRect(); return [x.bottom-c.bottom, x.height]; });
    return { ok: Math.abs(v[0])<2 && Math.abs(v[1]-50)<2, v };
  });
  await runCheck('6 script innerHTML fragment raw', async () => {
    const v = await ev(() => { const s=document.createElement('script'); s.innerHTML='<b>x</b>'; return [s.childNodes.length, s.childNodes[0]?.nodeType, s.textContent]; });
    return { ok: v[0]===1 && v[1]===3 && v[2]==='<b>x</b>', v };
  });
  await runCheck('7 select script option sibling', async () => {
    const v = await ev(() => document.getElementById('s').options.length);
    return { ok: v === 2, v };
  });
  await runCheck('8 evaluate control', async () => {
    const v = await ev(() => 40 + 2);
    return { ok: v === 42, v };
  });
  await browser.close().catch(()=>{});
} finally { proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre2c-pw', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
