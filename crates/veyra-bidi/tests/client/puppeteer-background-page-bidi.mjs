// Gate: BiDi browsingContext.create background + activate
// kedalaman (raw WS) (T9-06). Twin konsep:
// playwright-activate-target-depth.mjs (jalur CDP).
// Usage: node puppeteer-background-page-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import WebSocket from 'ws';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>${req.url}</title><body>${req.url}<script>window.__visAtLoad=document.visibilityState;</script></body>`);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const wsUrl = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[bg-bidi] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
let ws;
try {
  ws = new WebSocket(wsUrl);
  await new Promise((r) => ws.on('open', r));
  let id = 0;
  const pending = new Map();
  ws.on('message', (d) => {
    const m = JSON.parse(d.toString());
    if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
  });
  const send = (method, params = {}) => new Promise((res) => {
    const i = ++id; pending.set(i, res);
    ws.send(JSON.stringify({ id: i, method, params }));
  });
  const evalIn = async (context, expr) => {
    const r = await send('script.evaluate', { expression: expr, target: { context }, awaitPromise: true });
    return r.result?.result?.value ?? JSON.stringify(r).slice(0, 200);
  };
  await send('session.new', { capabilities: {} });
  const tree = await send('browsingContext.getTree', {});
  const fg = tree.result.contexts[0].context;
  await send('browsingContext.navigate', { context: fg, url: origin + '/fg', wait: 'complete' });
  let bg = null;

  await runCheck('1 create background:true context baru', async () => {
    const created = await send('browsingContext.create', { type: 'tab', background: true });
    bg = created.result?.context ?? null;
    if (bg) await send('browsingContext.navigate', { context: bg, url: origin + '/bg', wait: 'complete' });
    return { ok: !!bg, created: JSON.stringify(created).slice(0, 200) };
  });
  await runCheck('2 background hidden incl at-load, foreground tetap visible', async () => {
    const vb = await evalIn(bg, 'document.visibilityState + "|" + document.hidden + "|" + window.__visAtLoad');
    const vf = await evalIn(fg, 'document.visibilityState + "|" + document.hidden');
    return { ok: vb === 'hidden|true|hidden' && vf === 'visible|false', vb, vf };
  });
  await runCheck('3 browsingContext.activate background -> visible', async () => {
    const r = await send('browsingContext.activate', { context: bg });
    await sleep(300);
    const vb = await evalIn(bg, 'document.visibilityState');
    const vf = await evalIn(fg, 'document.visibilityState');
    return { ok: r.type === 'success' && vb === 'visible' && vf === 'hidden', vb, vf };
  });
  await runCheck('4 activate context sudah foreground ok idempoten', async () => {
    const r = await send('browsingContext.activate', { context: bg });
    await sleep(200);
    const vb = await evalIn(bg, 'document.visibilityState');
    return { ok: r.type === 'success' && vb === 'visible', vb };
  });
  await runCheck('5 close foreground -> context lain visible lagi', async () => {
    const r = await send('browsingContext.close', { context: bg });
    await sleep(350);
    const vf = await evalIn(fg, 'document.visibilityState');
    return { ok: r.type === 'success' && vf === 'visible', vf };
  });
  await runCheck('6 activate context tertutup error no such browsing context', async () => {
    const r = await send('browsingContext.activate', { context: bg });
    return { ok: r.type === 'error' && r.error === 'no such browsing context', r: JSON.stringify(r).slice(0, 200) };
  });
} catch (e) {
  record('gate completed', false, e.message);
  code = 1;
} finally {
  if (ws) ws.close();
  proc.kill();
  srv.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
