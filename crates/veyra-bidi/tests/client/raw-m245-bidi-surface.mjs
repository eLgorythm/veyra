// Gate M245: remaining non-emulation BiDi surface, raw WS.
// 1 dialog handleUserPrompt+events, 2 setExtraHeaders scope,
// 3 dataCollector trio + getData spec model, 4 setPermission,
// 5 setDownloadBehavior + download events, 6 fragmentNavigated
// + navigationFailed, 7 script.message channel, 8 old surface.
import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const BIN = process.env.VEYRA_BIN || '/home/hatch/workspace/veyra/target/debug/veyra';
const results = [];
const record = (n, ok, d = '') => { results.push(ok); console.error(`[m245] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const sleep = ms => new Promise(r => setTimeout(r, ms));

let lastEchoHeader = null;
const fixture = http.createServer((req, res) => {
  if (req.url.startsWith('/echo')) { lastEchoHeader = req.headers['x-gate'] ?? null; res.writeHead(200, {'content-type':'text/html'}); res.end('<title>Echo</title>'); return; }
  if (req.url === '/file.txt') { res.writeHead(200, {'content-type':'text/plain','content-disposition':'attachment; filename="gate-file.txt"'}); res.end('gate-download-body'); return; }
  res.writeHead(200, {'content-type':'text/html','cache-control':'no-store'});
  res.end('<!doctype html><title>M245</title><body><p>hi</p></body>');
});
await new Promise(r => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
const dlDir = fs.mkdtempSync(path.join(os.tmpdir(), 'veyra-m245-dl-'));

const server = spawn(BIN, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverErr = ''; server.stderr.on('data', c => serverErr += c);
const wsUrl = await new Promise((resolve, reject) => {
  const t = setTimeout(() => reject(new Error('no ws url: ' + serverErr)), 10000);
  server.stdout.on('data', chunk => { const m = chunk.toString().match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } });
});
try {
  const ws = new WebSocket(wsUrl);
  let nextId = 1; const pending = new Map(); const events = [];
  ws.onmessage = msg => { const v = JSON.parse(msg.data); if (v.type === 'event') { events.push(v); return; } const e = pending.get(v.id); if (e) { pending.delete(v.id); e(v); } };
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; setTimeout(() => reject(new Error('ws timeout')), 10000); });
  const send = (method, params) => new Promise(resolve => { const id = nextId++; pending.set(id, resolve); ws.send(JSON.stringify({ id, method, params })); });
  const waitEvent = async (method, pred = () => true, ms = 8000) => {
    const start = Date.now();
    for (;;) { const e = events.find(e => e.method === method && pred(e.params)); if (e) return e; if (Date.now() - start > ms) throw new Error('timeout waiting ' + method + ' saw ' + events.map(e=>e.method).join(',')); await sleep(50); }
  };
  const ev = async (ctx, expression) => (await send('script.evaluate', { expression, target: { context: ctx }, awaitPromise: true })).result?.result?.value;

  await send('session.new', { capabilities: {} });
  await send('session.subscribe', { events: ['browsingContext', 'network', 'script.message'] });
  const ctx = (await send('browsingContext.create', { type: 'tab' })).result.context;

  // 3 (first): getData without collector must error; with collector works; disown removes.
  try {
    await send('browsingContext.navigate', { context: ctx, url: origin + '/page' });
    await sleep(400);
    const brs = events.filter(e => e.method === 'network.beforeRequestSent');
    const reqId = brs[brs.length - 1].params.request.request;
    const noColl = await send('network.getData', { dataType: 'response', request: reqId });
    const add = await send('network.addDataCollector', { dataTypes: ['request', 'response'], maxEncodedDataSize: 20000000 });
    const collector = add.result?.collector;
    events.length = 0;
    await send('browsingContext.navigate', { context: ctx, url: origin + '/page2' });
    await sleep(400);
    const brs2 = events.filter(e => e.method === 'network.beforeRequestSent');
    const req2 = brs2[brs2.length - 1].params.request.request;
    const got = await send('network.getData', { dataType: 'response', request: req2, collector });
    const disown = await send('network.disownData', { dataType: 'response', request: req2, collector });
    const after = await send('network.getData', { dataType: 'response', request: req2, collector });
    const badRemove = await send('network.removeDataCollector', { collector: 'collector-999' });
    record('3 dataCollector trio + getData model',
      noColl.type === 'error' && noColl.error === 'no such network data' && !!collector &&
      got.type === 'success' && String(got.result.bytes.value).includes('M245') &&
      disown.type === 'success' && after.type === 'error' && badRemove.type === 'error',
      JSON.stringify({ noColl, add, got: got.result?.bytes?.value?.slice(0,40), after, badRemove }));
  } catch (e) { record('3 dataCollector trio + getData model', false, e.message); }

  // 1 dialog
  try {
    events.length = 0;
    const confirmP = send('script.evaluate', { expression: "confirm('sure?')", target: { context: ctx } });
    const opened = await waitEvent('browsingContext.userPromptOpened');
    const handled = await send('browsingContext.handleUserPrompt', { context: ctx, accept: true });
    const confirmRes = await confirmP;
    const closed = await waitEvent('browsingContext.userPromptClosed');
    const promptP = send('script.evaluate', { expression: "prompt('name?', 'def')", target: { context: ctx } });
    await waitEvent('browsingContext.userPromptOpened', p => p.type === 'prompt');
    await send('browsingContext.handleUserPrompt', { context: ctx, accept: true, userText: 'El' });
    const promptRes = await promptP;
    const noPrompt = await send('browsingContext.handleUserPrompt', { context: ctx, accept: true });
    record('1 handleUserPrompt + opened/closed',
      opened.params.type === 'confirm' && opened.params.message === 'sure?' &&
      handled.type === 'success' && confirmRes.result?.result?.value === true &&
      closed.params.accepted === true && promptRes.result?.result?.value === 'El' &&
      noPrompt.type === 'error' && noPrompt.error === 'no such alert',
      JSON.stringify({ opened: opened.params, confirmRes: confirmRes.result, promptRes: promptRes.result, noPrompt }));
  } catch (e) { record('1 handleUserPrompt + opened/closed', false, e.message); }

  // 2 extra headers scoped
  try {
    const set = await send('network.setExtraHeaders', { headers: [{ name: 'X-Gate', value: { type: 'string', value: 'm245' } }], contexts: [ctx] });
    lastEchoHeader = null;
    await send('browsingContext.navigate', { context: ctx, url: origin + '/echo' });
    const scoped = lastEchoHeader;
    const ctx2 = (await send('browsingContext.create', { type: 'tab' })).result.context;
    lastEchoHeader = null;
    await send('browsingContext.navigate', { context: ctx2, url: origin + '/echo' });
    const other = lastEchoHeader;
    const badScope = await send('network.setExtraHeaders', { headers: [], contexts: [ctx], userContexts: ['default'] });
    record('2 setExtraHeaders navigable scope', set.type === 'success' && scoped === 'm245' && other === null && badScope.type === 'error',
      JSON.stringify({ set, scoped, other, badScope }));
  } catch (e) { record('2 setExtraHeaders navigable scope', false, e.message); }

  // 4 permissions
  try {
    await send('browsingContext.navigate', { context: ctx, url: origin + '/page' });
    const setD = await send('permissions.setPermission', { descriptor: { name: 'geolocation' }, state: 'denied', origin });
    const denied = await ev(ctx, "navigator.permissions.query({name:'geolocation'}).then(s=>s.state)");
    const setG = await send('permissions.setPermission', { descriptor: { name: 'geolocation' }, state: 'granted', origin });
    const granted = await ev(ctx, "navigator.permissions.query({name:'geolocation'}).then(s=>s.state)");
    const bad = await send('permissions.setPermission', { descriptor: { name: 'geolocation' }, state: 'bogus', origin });
    record('4 permissions.setPermission', setD.type === 'success' && denied === 'denied' && setG.type === 'success' && granted === 'granted' && bad.type === 'error',
      JSON.stringify({ setD, denied, granted, bad }));
  } catch (e) { record('4 permissions.setPermission', false, e.message); }

  // 5 download behavior
  try {
    events.length = 0;
    const set = await send('browser.setDownloadBehavior', { downloadBehavior: 'allowed', destinationFolder: dlDir });
    await send('browsingContext.navigate', { context: ctx, url: origin + '/file.txt' });
    const begin = await waitEvent('browsingContext.downloadWillBegin');
    const end = await waitEvent('browsingContext.downloadEnd');
    const file = path.join(dlDir, 'gate-file.txt');
    const body = fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : null;
    record('5 setDownloadBehavior + download events',
      set.type === 'success' && begin.params.suggestedFilename === 'gate-file.txt' &&
      end.params.status === 'complete' && body === 'gate-download-body' &&
      events.some(e => e.method === 'browsingContext.navigationAborted'),
      JSON.stringify({ set, begin: begin.params, end: end.params, body, files: fs.readdirSync(dlDir) }));
  } catch (e) { record('5 setDownloadBehavior + download events', false, e.message); }

  // 6 fragment + navigationFailed
  try {
    await send('browsingContext.navigate', { context: ctx, url: origin + '/page#one' });
    await sleep(300); events.length = 0;
    await ev(ctx, "location.hash = '#two'; 'done'");
    const frag = await waitEvent('browsingContext.fragmentNavigated');
    events.length = 0;
    const navFail = await send('browsingContext.navigate', { context: ctx, url: 'http://127.0.0.1:1/nope' });
    const failed = await waitEvent('browsingContext.navigationFailed', () => true, 5000).catch(() => null);
    record('6 fragmentNavigated + navigationFailed',
      frag.params.url.endsWith('#two') && !!failed && navFail.type === 'error',
      JSON.stringify({ frag: frag.params, failed: failed?.params, navFail }));
  } catch (e) { record('6 fragmentNavigated + navigationFailed', false, e.message); }

  // 7 script.message
  try {
    events.length = 0;
    const add = await send('script.addPreloadScript', {
      functionDeclaration: "(send) => { send({ hello: 'm245', n: 42 }); }",
      arguments: [{ type: 'channel', value: { channel: 'gate-channel' } }],
    });
    await send('browsingContext.navigate', { context: ctx, url: origin + '/page' });
    const msg = await waitEvent('script.message', p => p.channel === 'gate-channel');
    record('7 script.message channel', add.type === 'success' && msg.params.data?.value?.hello?.value === 'm245' || JSON.stringify(msg.params.data).includes('m245'),
      JSON.stringify({ add, msg: msg.params }));
  } catch (e) { record('7 script.message channel', false, e.message); }

  // 8 old surface
  try {
    const sum = await ev(ctx, '1+1');
    const tree = await send('browsingContext.getTree', {});
    const unknown = await send('bogus.method', {});
    record('8 old surface intact', sum === 2 && tree.type === 'success' && unknown.type === 'error',
      JSON.stringify({ sum, tree: tree.type, unknown }));
  } catch (e) { record('8 old surface intact', false, e.message); }

  ws.close();
} finally {
  server.kill(); fixture.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m245] ${passed}/${results.length} passed`);
process.exit(passed === 8 ? 0 : 1);
