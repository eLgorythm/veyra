// M204 ANTRE-2 batch B gate (raw BiDi). Twin: playwright-antre2b.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import WebSocket from 'ws';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'}); res.end('<body>main</body>'); });
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const results = [];
const record = (n, ok, d='') => { results.push({n, ok: !!ok}); console.error(`[antre2b] ${ok?'PASS':'FAIL'} ${n}${ok?'':': '+d}`); };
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
  let ctxId = null;
  await runCheck('1 session.new negotiated capabilities', async () => {
    const r = await send('session.new', { capabilities: { alwaysMatch: { browserName: 'veyra', 'goog:chromeOptions': { args: [] } } } });
    const caps = r.result?.capabilities || {};
    return { ok: caps.browserName === 'veyra' && !('goog:chromeOptions' in caps), caps };
  });
  await runCheck('2 double session.new rejected, session intact', async () => {
    const r = await send('session.new', { capabilities: {} });
    const st = await send('session.status');
    return { ok: r.error === 'session not created' && st.result?.ready !== undefined, err: r.error, st: st.result };
  });
  await runCheck('3 unsatisfiable capability rejected honestly', async () => {
    const ws2 = new WebSocket(wsUrl); await new Promise((r) => ws2.on('open', r));
    const reply = await new Promise((resolve) => { ws2.on('message', (d) => resolve(JSON.parse(d)));
      ws2.send(JSON.stringify({ id: 1, method: 'session.new', params: { capabilities: { alwaysMatch: { acceptInsecureCerts: true } } } })); });
    ws2.close();
    return { ok: reply.error === 'session not created', err: reply.error };
  });
  await runCheck('4 subscribe context filter enforced', async () => {
    const tree = await send('browsingContext.getTree');
    ctxId = tree.result.contexts[0].context;
    const c2 = await send('browsingContext.create', { type: 'tab' });
    const other = c2.result.context;
    await send('session.subscribe', { events: ['log.entryAdded'], contexts: [ctxId] });
    await send('browsingContext.navigate', { context: ctxId, url: origin + '/a', wait: 'complete' });
    await send('browsingContext.navigate', { context: other, url: origin + '/b', wait: 'complete' });
    events.length = 0;
    await send('script.evaluate', { expression: "console.log('in-filter')", target: { context: ctxId }, awaitPromise: false });
    await send('script.evaluate', { expression: "console.log('out-filter')", target: { context: other }, awaitPromise: false });
    await sleep(600);
    const texts = events.filter(e => e.method === 'log.entryAdded').map(e => e.params?.text || '');
    return { ok: texts.some(t => t.includes('in-filter')) && !texts.some(t => t.includes('out-filter')), texts };
  });
  await runCheck('5 preload script userContext accepted + scoped', async () => {
    const uc = await send('browser.createUserContext');
    const userContext = uc.result?.userContext;
    const pre = await send('script.addPreloadScript', { functionDeclaration: "() => { globalThis.__ucPreload = 7; }", userContexts: [userContext] });
    const c3 = await send('browsingContext.create', { type: 'tab', userContext });
    const scoped = c3.result.context;
    await send('browsingContext.navigate', { context: scoped, url: origin + '/c', wait: 'complete' });
    await send('browsingContext.navigate', { context: ctxId, url: origin + '/d', wait: 'complete' });
    const inScoped = await send('script.evaluate', { expression: 'typeof globalThis.__ucPreload', target: { context: scoped }, awaitPromise: false });
    const inDefault = await send('script.evaluate', { expression: 'typeof globalThis.__ucPreload', target: { context: ctxId }, awaitPromise: false });
    return { ok: !pre.error && inScoped.result?.result?.value === 'number' && inDefault.result?.result?.value === 'undefined',
      preErr: pre.error, inScoped: inScoped.result?.result?.value, inDefault: inDefault.result?.result?.value };
  });
  await runCheck('6 realm id rotates across navigation', async () => {
    const before = await send('script.getRealms', { type: 'window', context: ctxId });
    const idBefore = before.result?.realms?.[0]?.realm;
    await send('browsingContext.navigate', { context: ctxId, url: origin + '/e', wait: 'complete' });
    const after = await send('script.getRealms', { type: 'window', context: ctxId });
    const idAfter = after.result?.realms?.[0]?.realm;
    return { ok: !!idBefore && !!idAfter && idBefore !== idAfter, idBefore, idAfter };
  });
  await runCheck('7 stale realm target rejected', async () => {
    const stale = await send('script.evaluate', { expression: '1', target: { realm: 'realm-nonexistent-g999' }, awaitPromise: false });
    return { ok: !!stale.error, err: stale.error };
  });
  await runCheck('8 evaluate control', async () => {
    const r = await send('script.evaluate', { expression: '40+2', target: { context: ctxId }, awaitPromise: false });
    return { ok: r.result?.result?.value === 42, v: r.result?.result?.value };
  });
} finally { ws.close(); proc.kill(); srv.close(); }
const pass = results.filter(r=>r.ok).length;
console.log(JSON.stringify({ gate: 'antre2b-bidi', pass, total: results.length }));
process.exit(pass === results.length ? 0 : 1);
