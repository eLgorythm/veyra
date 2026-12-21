// M205 ANTRE-2 batch C gate (raw BiDi). Twin: playwright-antre2c.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import WebSocket from 'ws';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = `<!doctype html><style>body{margin:0;width:400px}\n#bd{border-style:solid;border:1px}\n#mv{--m:3px 7px;margin:var(--m)}\n#mw{max-width:100px;margin:0 auto;height:10px}\n#na{height:50px}#nb{height:10px;margin-top:-20px}\n#ac{position:relative;height:200px;width:200px}\n#ax{position:absolute;bottom:0;left:0;width:50px}\n#axin{height:50px}</style><body>\n<div id=bd></div><div id=mv></div><div id=mw></div>\n<div id=na></div><div id=nb></div>\n<div id=ac><div id=ax><div id=axin></div></div></div>\n<select id=s><script>var q=1;</script><option value=a>A</option><option value=b>B</option></select>\n</body>`;
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end(PAGE); });
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre2c] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore','pipe','pipe'] });
let out='', err=''; proc.stdout.on('data', d=>out+=d); proc.stderr.on('data', d=>err+=d);
const wsUrl = await new Promise((resolve, reject) => { const t=setTimeout(()=>reject(new Error('no ws '+err)),10000);
  const check=()=>{ const m=out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if(m){clearTimeout(t);resolve(m[1]);} else setTimeout(check,50); }; check(); });
const ws = new WebSocket(wsUrl);
await new Promise((r) => ws.on('open', r));
let id = 0; const pending = new Map(); const events = [];
ws.on('message', (d) => { const m = JSON.parse(d);
  if (m.id !== undefined && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
  else if (m.method) events.push(m); });
const send = (method, params = {}) => new Promise((resolve) => { const i = ++id; pending.set(i, resolve);
  ws.send(JSON.stringify({ id: i, method, params })); setTimeout(() => { if (pending.has(i)) { pending.delete(i); resolve({ error: 'timeout' }); } }, 15000); });
try {
  await send('session.new', { capabilities: {} });
  const tree = await send('browsingContext.getTree');
  const ctxId = tree.result.contexts[0].context;
  await send('browsingContext.navigate', { context: ctxId, url: origin + '/main', wait: 'complete' });
  await sleep(300);
  const ev = async (expr) => { const r = await send('script.evaluate', { expression: expr, target: { context: ctxId }, awaitPromise: false }); return r.result?.result?.value; };
  await runCheck('1 border shorthand resets style', async () => {
    const v = await ev("getComputedStyle(document.getElementById('bd')).getPropertyValue('border-top-style')");
    return { ok: v === 'none' || v === '', v };
  });
  await runCheck('2 margin var two-value', async () => {
    const v = await ev("(()=>{const c=getComputedStyle(document.getElementById('mv'));return c.getPropertyValue('margin-top')+'/'+c.getPropertyValue('margin-left');})()");
    return { ok: v === '3px/7px', v };
  });
  await runCheck('3 max-width auto clamp center', async () => {
    const v = await ev("(()=>{const r=document.getElementById('mw').getBoundingClientRect();return Math.round(r.width)+'/'+Math.round(r.left);})()");
    return { ok: v === '100/150', v };
  });
  await runCheck('4 negative margin overlap', async () => {
    const v = await ev("Math.round(document.getElementById('nb').getBoundingClientRect().top-document.getElementById('na').getBoundingClientRect().top)");
    return { ok: Math.abs(v-30)<2, v };
  });
  await runCheck('5 absolute bottom height-auto', async () => {
    const v = await ev("(()=>{const c=document.getElementById('ac').getBoundingClientRect(),x=document.getElementById('ax').getBoundingClientRect();return Math.round(x.bottom-c.bottom)+'/'+Math.round(x.height);})()");
    return { ok: v === '0/50', v };
  });
  await runCheck('6 script innerHTML fragment raw', async () => {
    const v = await ev("(()=>{const s=document.createElement('script');s.innerHTML='<b>x</b>';return s.childNodes.length+'/'+s.childNodes[0].nodeType+'/'+s.textContent;})()");
    return { ok: v === '1/3/<b>x</b>', v };
  });
  await runCheck('7 select script option sibling', async () => {
    const v = await ev("document.getElementById('s').options.length");
    return { ok: v === 2, v };
  });
  await runCheck('8 evaluate control', async () => {
    const v = await ev('40+2');
    return { ok: v === 42, v };
  });
} finally { ws.close(); proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre2c-bidi', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
