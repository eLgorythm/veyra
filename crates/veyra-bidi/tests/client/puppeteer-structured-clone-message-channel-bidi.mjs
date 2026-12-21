// Gate: structuredClone + MessageChannel Tier 1 (M193, BiDi twin).
// Usage: node puppeteer-structured-clone-message-channel-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const httpServer = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>sc</title><body>sc</body>');
});
await new Promise((r) => httpServer.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${httpServer.address().port}`;
const server = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail) => { results.push({ name, ok }); console.error(`[sc-mc] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage(); page.setDefaultTimeout(30_000);
  await page.goto(origin + '/');
  const res = await page.evaluate(async () => {
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const out = {};
// 1 structuredClone fidelity + isolation
{
  const src = { a: [1, undefined, NaN, -0], d: new Date(1234567), ab: new Uint8Array([9,8,7]).buffer, u: undefined, inf: Infinity };
  const c = structuredClone(src);
  c.a[0] = 99;
  out.clone = src.a[0] === 1 && c.a[1] === undefined && Number.isNaN(c.a[2])
    && Object.is(c.a[3], -0) && c.d instanceof Date && c.d.getTime() === 1234567
    && c.ab instanceof ArrayBuffer && Array.from(new Uint8Array(c.ab)).join() === '9,8,7'
    && 'u' in c && c.u === undefined && c.inf === Infinity && c !== src && c.a !== src.a;
}
// 2 DataCloneError surface
{
  const errs = [];
  for (const v of [() => {}, Symbol('s')]) {
    try { structuredClone(v); errs.push('no-throw'); } catch (e) { errs.push(e.name); }
  }
  // M196: bigint + circular now clone (was DataCloneError pin).
  const cyc = {}; cyc.self = cyc;
  const clonedCyc = structuredClone(cyc);
  out.cloneErrors = errs.join() === 'DataCloneError,DataCloneError'
    && structuredClone(10n) === 10n && clonedCyc.self === clonedCyc;
}
// 3 transfer ArrayBuffer neuters
{
  const ab = new Uint8Array([1,2,3,4]).buffer;
  const c = structuredClone({ ab }, { transfer: [ab] });
  let rethrow = '';
  try { structuredClone(ab, { transfer: [ab] }); } catch (e) { rethrow = e.name; }
  out.transferBuffer = ab.byteLength === 0 && c.ab.byteLength === 4
    && Array.from(new Uint8Array(c.ab)).join() === '1,2,3,4' && rethrow === 'DataCloneError';
}
// 4 channel shape + identity + illegal ctor
{
  const ch = new MessageChannel();
  let illegal = '';
  try { new MessagePort(); } catch (e) { illegal = e.name; }
  out.channelShape = ch.port1 instanceof MessagePort && ch.port2 instanceof MessagePort
    && ch.port1 !== ch.port2 && ch.port1 === ch.port1 && illegal === 'TypeError'
    && typeof ch.port1.postMessage === 'function' && typeof ch.port1.start === 'function'
    && typeof ch.port1.close === 'function';
  window.__ch4 = ch;
}
// 5 async delivery + event shape
{
  const ch = new MessageChannel();
  const got = [];
  let sync = true;
  ch.port2.onmessage = (e) => got.push({
    data: e.data, origin: e.origin, source: e.source, ports: e.ports.length,
    targetIsPort2: e.target === ch.port2, currentIsPort2: e.currentTarget === ch.port2,
    inst: e instanceof MessageEvent, trusted: e.isTrusted, syncAtDelivery: sync,
  });
  ch.port1.postMessage({ hello: 'world' });
  sync = false;
  await sleep(300);
  const g = got[0] || {};
  out.delivery = got.length === 1 && g.data && g.data.hello === 'world' && g.origin === ''
    && g.source === null && g.ports === 0 && g.targetIsPort2 && g.currentIsPort2
    && g.inst && g.trusted && g.syncAtDelivery === false;
}
// 6 queue before start (addEventListener does not start)
{
  const ch = new MessageChannel();
  const got = [];
  ch.port2.addEventListener('message', (e) => got.push(e.data));
  ch.port1.postMessage('queued');
  await sleep(300);
  const beforeStart = got.length;
  ch.port2.start();
  await sleep(300);
  out.queueBeforeStart = beforeStart === 0 && got.join() === 'queued';
}
// 7 onmessage implicit start delivers queued + FIFO
{
  const ch = new MessageChannel();
  const got = [];
  ch.port1.postMessage(1); ch.port1.postMessage(2); ch.port1.postMessage(3);
  await sleep(200);
  ch.port2.onmessage = (e) => got.push(e.data);
  await sleep(300);
  out.implicitStartFifo = got.join() === '1,2,3';
}
// 8 close drops
{
  const ch = new MessageChannel();
  const got = [];
  ch.port2.onmessage = (e) => got.push(e.data);
  ch.port2.close();
  ch.port1.postMessage('after-close');
  const ch2 = new MessageChannel();
  const got2 = [];
  ch2.port2.onmessage = (e) => got2.push(e.data);
  ch2.port1.close();
  ch2.port1.postMessage('from-closed');
  await sleep(300);
  out.closeDrops = got.length === 0 && got2.length === 0;
}
// 9 transfer via window.postMessage (self) + sender neutered
{
  const ch = new MessageChannel();
  const replies = [];
  ch.port1.onmessage = (e) => replies.push(e.data);
  const received = new Promise((resolve) => {
    const h = (e) => {
      if (e.data === 'take-port') { removeEventListener('message', h); resolve(e); }
    };
    addEventListener('message', h);
  });
  window.postMessage('take-port', '*', [ch.port2]);
  const e = await received;
  const port = e.ports && e.ports[0];
  let ok = !!port && port instanceof MessagePort && e.ports.length === 1;
  if (port) port.postMessage('reply-via-transferred');
  ch.port2.postMessage('via-neutered-ref');
  await sleep(400);
  out.transferSelf = ok && replies.join() === 'reply-via-transferred';
}
// 10 transfer to iframe child, child replies via port
{
  const ch = new MessageChannel();
  const replies = [];
  ch.port1.onmessage = (e) => replies.push(e.data);
  const iframe = document.createElement('iframe');
  iframe.srcdoc = `<script>
    addEventListener('message', (e) => {
      window.__portsLen = e.ports.length;
      if (e.ports[0]) e.ports[0].postMessage('from-child:' + e.data);
    });
  <\/script>`;
  document.body.appendChild(iframe);
  await new Promise((r) => { iframe.onload = r; setTimeout(r, 2000); });
  await sleep(200);
  iframe.contentWindow.postMessage('ping', '*', [ch.port2]);
  await sleep(600);
  out.transferChild = replies.join() === 'from-child:ping';
  iframe.remove();
}
// 11 port.postMessage transferring another port
{
  const outer = new MessageChannel();
  const inner = new MessageChannel();
  const innerGot = [];
  inner.port1.onmessage = (e) => innerGot.push(e.data);
  const received = new Promise((resolve) => {
    outer.port2.onmessage = (e) => resolve(e);
  });
  outer.port1.postMessage('inner-inside', [inner.port2]);
  const e = await received;
  const port = e.ports && e.ports[0];
  if (port) port.postMessage('through-inner');
  await sleep(400);
  out.transferViaPort = e.data === 'inner-inside' && !!port && innerGot.join() === 'through-inner';
}
// 12 transfer validation errors
{
  const ch = new MessageChannel();
  const errs = [];
  try { window.postMessage('x', '*', [ch.port1, ch.port1]); errs.push('no-throw'); }
  catch (e) { errs.push(e.name); }
  try { window.postMessage('x', '*', [{}]); errs.push('no-throw'); }
  catch (e) { errs.push(e.name); }
  try { structuredClone({}, { transfer: [ch.port1] }); errs.push('no-throw'); }
  catch (e) { errs.push(e.name); }
  // port still usable after failed transfers
  const got = [];
  ch.port2.onmessage = (e) => got.push(e.data);
  ch.port1.postMessage('still-alive');
  await sleep(300);
  out.transferErrors = errs.join() === 'DataCloneError,DataCloneError,DataCloneError'
    && got.join() === 'still-alive';
}
// 13 clone isolation across port (mutation after post)
{
  const ch = new MessageChannel();
  const got = [];
  ch.port2.onmessage = (e) => got.push(e.data.v);
  const obj = { v: 'before' };
  ch.port1.postMessage(obj);
  obj.v = 'after';
  await sleep(300);
  out.cloneIsolation = got.join() === 'before';
}
return out;
}).catch((e) => ({ error: e.message }));
  for (const [key, name] of [['clone', '1 structuredClone fidelity+isolation'],
  ['cloneErrors', '2 DataCloneError function/symbol; bigint/circular clone (M196)'],
  ['transferBuffer', '3 transfer ArrayBuffer neuters'],
  ['channelShape', '4 MessageChannel shape+identity+illegal ctor'],
  ['delivery', '5 async delivery event shape'],
  ['queueBeforeStart', '6 queue before start'],
  ['implicitStartFifo', '7 onmessage implicit start FIFO'],
  ['closeDrops', '8 close drops'],
  ['transferSelf', '9 transfer via window.postMessage self, sender neutered'],
  ['transferChild', '10 transfer to iframe child + reply'],
  ['transferViaPort', '11 transfer via port.postMessage'],
  ['transferErrors', '12 transfer validation errors'],
  ['cloneIsolation', '13 clone isolation across port']]) record(name, res[key] === true, JSON.stringify(res));
  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
}
server.kill(); httpServer.close();
const passed = results.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok).map((r) => r.name);
console.log(JSON.stringify({ ok: failed.length === 0, passed, failed }));
process.exit(failed.length === 0 ? 0 : 1);
