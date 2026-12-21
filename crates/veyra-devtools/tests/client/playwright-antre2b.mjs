// M204 ANTRE-2 batch B gate (Playwright CDP). Twin: puppeteer-antre2b-bidi.mjs.
import { chromium } from 'playwright-core';
import http from 'node:http';
import { spawn } from 'node:child_process';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end('<body>main</body>'); });
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre2b] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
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
  const cdp = await ctx.newCDPSession(page);
  const contexts = [];
  cdp.on('Runtime.executionContextCreated', (e) => contexts.push(e.context));
  await cdp.send('Runtime.enable'); await sleep(200);
  const mainCtx = contexts.find(c => c.auxData?.isDefault) || contexts[0];
  let worldCtxId = null;

  await runCheck('1 isolated world global separation', async () => {
    const tree = await cdp.send('Page.getFrameTree');
    const frameId = tree.frameTree.frame.id;
    const w = await cdp.send('Page.createIsolatedWorld', { frameId, worldName: 'gate-world', grantUniversalAccess: false });
    worldCtxId = w.executionContextId;
    await cdp.send('Runtime.evaluate', { expression: 'globalThis.__gateMain = 111', contextId: mainCtx.id });
    await cdp.send('Runtime.evaluate', { expression: 'globalThis.__gateWorld = 222', contextId: worldCtxId });
    const inWorld = await cdp.send('Runtime.evaluate', { expression: 'typeof globalThis.__gateMain', contextId: worldCtxId, returnByValue: true });
    const inMain = await cdp.send('Runtime.evaluate', { expression: 'typeof globalThis.__gateWorld', contextId: mainCtx.id, returnByValue: true });
    return { ok: worldCtxId !== mainCtx.id && inWorld.result.value === 'undefined' && inMain.result.value === 'undefined', worldCtxId, main: mainCtx.id, inWorld: inWorld.result.value, inMain: inMain.result.value };
  });
  await runCheck('2 isolated world shares DOM', async () => {
    const r = await cdp.send('Runtime.evaluate', { expression: 'document.body.textContent', contextId: worldCtxId, returnByValue: true });
    return { ok: r.result.value === 'main', v: r.result.value };
  });
  await runCheck('3 Log.entryAdded real', async () => {
    const entries = []; const h = (e) => entries.push(e.entry?.text || '');
    cdp.on('Log.entryAdded', h);
    await cdp.send('Log.enable');
    await cdp.send('Runtime.evaluate', { expression: "console.log('gate-log-entry')" });
    await sleep(300);
    await cdp.send('Runtime.evaluate', { expression: '1+1', returnByValue: true });
    await sleep(300);
    return { ok: entries.some(t => t.includes('gate-log-entry')), entries };
  });
  await runCheck('4 Performance metrics real subset', async () => {
    await cdp.send('Performance.enable');
    const m = await cdp.send('Performance.getMetrics');
    const names = (m.metrics || []).map(x => x.name);
    return { ok: names.includes('Documents') && names.includes('Nodes'), names };
  });
  await runCheck('5 WebMCP.enable honest error', async () => {
    try { await cdp.send('WebMCP.enable'); return { ok: false, v: 'accepted' }; }
    catch (e) { return { ok: true, v: String(e.message).slice(0,80) }; }
  });
  await runCheck('6 flatten:false rejected', async () => {
    try { await cdp.send('Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: false, flatten: false }); return { ok: false, v: 'accepted' }; }
    catch (e) { return { ok: true, v: String(e.message).slice(0,80) }; }
  });
  await runCheck('7 console timer delivered', async () => {
    const seen = []; cdp.on('Runtime.consoleAPICalled', (e) => seen.push(e.type + ':' + (e.args?.[0]?.value ?? '')));
    await cdp.send('Runtime.evaluate', { expression: "console.time('gate-t'); console.timeEnd('gate-t')" });
    await sleep(200);
    await cdp.send('Runtime.evaluate', { expression: '2+2', returnByValue: true });
    await sleep(300);
    return { ok: seen.some(s => s.includes('gate-t')), seen };
  });
  await runCheck('8 evaluate control', async () => {
    const v = await page.evaluate(() => 40 + 2);
    return { ok: v === 42, v };
  });
  await browser.close().catch(()=>{});
} finally { proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre2b-pw', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
