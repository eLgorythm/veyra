// Gate: batch kecil sisa re-run 8 (M194, BiDi twin).
// Usage: node puppeteer-small-batch-rerun8-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const httpServer = http.createServer((req, res) => {
  if (req.url === '/worker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    res.end("const t=(x)=>Object.prototype.toString.call(x); addEventListener('unhandledrejection',(e)=>{ postMessage({esc:CSS.escape('1a'),reason:String(e.reason&&e.reason.message),tag:t(self),navTag:t(navigator),ctor:typeof PromiseRejectionEvent}); }); Promise.reject(new Error('worker-13'));");
    return;
  }
  if (req.url === '/ext.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    res.end("window.__reportFromExt = function () { reportError(new Error('ext-11')); };");
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>sb</title><script src="/ext.js"></script><body>sb</body>');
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
const record = (name, ok, detail) => { results.push({ name, ok }); console.error(`[sb] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage(); page.setDefaultTimeout(30_000);
  await page.goto(origin + '/');
  const res = await page.evaluate(async () => {
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const out = {};
try {
const t = (x) => Object.prototype.toString.call(x);
// 1 CSS.escape values
{
  out.escapeValues = CSS.escape('foo') === 'foo'
    && CSS.escape('--x') === '--x'
    && CSS.escape('-') === '\\-'
    && CSS.escape('1a') === '\\31 a'
    && CSS.escape('-1a') === '-\\31 a'
    && CSS.escape('a.b:c') === 'a\\.b\\:c'
    && CSS.escape('a b') === 'a\\ b'
    && CSS.escape('\0') === '\ufffd'
    && CSS.escape('\x1f') === '\\1f '
    && CSS.escape('\x7f') === '\\7f '
    && CSS.escape('caf\u00e9') === 'caf\u00e9'
    && CSS.escape('#id') === '\\#id'
    && CSS.escape('') === '';
}
// 2 CSS.escape arity + coercion
{
  const errs = [];
  try { CSS.escape(); errs.push('no-throw'); } catch (e) { errs.push(e.name); }
  try { CSS.escape(Symbol('s')); errs.push('no-throw'); } catch (e) { errs.push(e.name); }
  out.escapeArity = errs.join() === 'TypeError,TypeError'
    && CSS.escape(null) === 'null'
    && CSS.escape(123) === '\\31 23'
    && CSS.escape.length === 1;
}
// 3 toStringTag DOM family
{
  const d = document.createElement('div');
  out.tagDom = t(window) === '[object Window]'
    && t(document) === '[object HTMLDocument]'
    && t(d) === '[object HTMLDivElement]'
    && t(document.createElement('a')) === '[object HTMLAnchorElement]'
    && t(document.createElement('nosuchtag')) === '[object HTMLUnknownElement]'
    && t(document.createDocumentFragment()) === '[object DocumentFragment]'
    && t(document.querySelectorAll('div')) === '[object NodeList]'
    && t(d.children) === '[object HTMLCollection]'
    && t(d.classList) === '[object DOMTokenList]'
    && t(d.style) === '[object CSSStyleDeclaration]'
    && t(document.createRange()) === '[object Range]';
}
// 4 toStringTag host family
{
  const ch = new MessageChannel();
  out.tagHost = t(navigator) === '[object Navigator]'
    && t(location) === '[object Location]'
    && t(history) === '[object History]'
    && t(new Event('x')) === '[object Event]'
    && t(new CustomEvent('x')) === '[object CustomEvent]'
    && t(new URL('http://a/')) === '[object URL]'
    && new URL('http://a/') instanceof URL
    && t(new URLSearchParams()) === '[object URLSearchParams]'
    && t(new Blob([])) === '[object Blob]'
    && t(new Headers()) === '[object Headers]'
    && t(new Response('x')) === '[object Response]'
    && t(new FormData()) === '[object FormData]'
    && t(ch) === '[object MessageChannel]'
    && t(ch.port1) === '[object MessagePort]'
    && t(CSS) === '[object CSS]'
    && t(console) === '[object console]'
    && t(localStorage) === '[object Storage]'
    && t(IDBKeyRange.only(1)) === '[object IDBKeyRange]';
}
// 5 tag descriptor + text-node tag (M242: [object Text])
{
  const desc = Object.getOwnPropertyDescriptor(HTMLDivElement.prototype, Symbol.toStringTag);
  out.tagDescriptor = !!desc && desc.value === 'HTMLDivElement'
    && desc.writable === false && desc.enumerable === false && desc.configurable === true
    && t(document.createTextNode('x')) === '[object Text]';
}
// 6 unhandledrejection basic
{
  const reason = new Error('boom-6');
  const p = Promise.reject(reason);
  const ev = await new Promise((resolve) => {
    const h = (e) => { if (e.reason === reason) { removeEventListener('unhandledrejection', h); resolve(e); } };
    addEventListener('unhandledrejection', h);
    setTimeout(() => resolve(null), 3000);
  });
  out.unhandledBasic = !!ev && ev instanceof PromiseRejectionEvent
    && ev instanceof Event && ev.promise === p && ev.reason === reason
    && ev.cancelable === true && ev.bubbles === false && ev.isTrusted === true
    && ev.target === window && ev.type === 'unhandledrejection';
  p.catch(() => {});
  await sleep(200);
}
// 7 handler before notify cancels (sync + microtask)
{
  const seen = [];
  const h = (e) => seen.push(String(e.reason));
  addEventListener('unhandledrejection', h);
  Promise.reject('sync-handled').catch(() => {});
  const p2 = Promise.reject('micro-handled');
  queueMicrotask(() => p2.catch(() => {}));
  await sleep(400);
  removeEventListener('unhandledrejection', h);
  out.handlerCancels = seen.length === 0;
}
// 8 rejectionhandled late
{
  const reason = new Error('boom-8');
  const p = Promise.reject(reason);
  const order = [];
  const done = new Promise((resolve) => {
    const h1 = (e) => { if (e.reason === reason) { order.push('unhandled'); p.catch(() => {}); } };
    const h2 = (e) => {
      if (e.reason === reason) {
        order.push('handled');
        removeEventListener('unhandledrejection', h1);
        removeEventListener('rejectionhandled', h2);
        resolve(e);
      }
    };
    addEventListener('unhandledrejection', h1);
    addEventListener('rejectionhandled', h2);
    setTimeout(() => resolve(null), 3000);
  });
  const ev = await done;
  out.rejectionHandled = !!ev && order.join() === 'unhandled,handled'
    && ev instanceof PromiseRejectionEvent && ev.promise === p
    && ev.cancelable === false && ev.type === 'rejectionhandled';
}
// 9 onunhandledrejection property + preventDefault
{
  const reason = new Error('boom-9');
  let got = null;
  window.onunhandledrejection = (e) => { if (e.reason === reason) { e.preventDefault(); got = e; } };
  const p = Promise.reject(reason);
  await sleep(400);
  window.onunhandledrejection = null;
  out.onHandler = !!got && got.defaultPrevented === true;
  p.catch(() => {});
  await sleep(200);
}
// 10 PromiseRejectionEvent constructor
{
  const p = Promise.resolve(1);
  const ev = new PromiseRejectionEvent('unhandledrejection', { promise: p, reason: 'r', cancelable: true });
  const errs = [];
  try { new PromiseRejectionEvent('x'); errs.push('no-throw'); } catch (e) { errs.push(e.name); }
  try { new PromiseRejectionEvent('x', {}); errs.push('no-throw'); } catch (e) { errs.push(e.name); }
  try { PromiseRejectionEvent('x', { promise: p }); errs.push('no-throw'); } catch (e) { errs.push(e.name); }
  out.ctorShape = ev.promise === p && ev.reason === 'r' && ev.cancelable === true
    && ev.isTrusted === false && errs.join() === 'TypeError,TypeError,TypeError'
    && t(ev) === '[object PromiseRejectionEvent]';
}
// 11 reportError filename (external script + inline)
{
  const seen = [];
  const h = (e) => seen.push({ f: e.filename, l: e.lineno, m: e.message });
  addEventListener('error', h);
  window.__reportFromExt();
  reportError(new Error('inline-11'));
  reportError('plain-11');
  removeEventListener('error', h);
  out.reportErrorFilename = seen.length === 3
    && seen[0].f.endsWith('/ext.js') && seen[0].l > 0 && seen[0].m === 'ext-11'
    && seen[1].f === location.href && seen[1].m === 'inline-11'
    && seen[2].f === location.href && seen[2].l === 0 && seen[2].m === 'plain-11';
}
// 12 async function rejection fires
{
  const reason = new Error('boom-12');
  const evP = new Promise((resolve) => {
    const h = (e) => { if (e.reason === reason) { removeEventListener('unhandledrejection', h); resolve(e); } };
    addEventListener('unhandledrejection', h);
    setTimeout(() => resolve(null), 3000);
  });
  (async () => { throw reason; })();
  const ev = await evP;
  out.asyncRejection = !!ev && ev.reason === reason;
  ev.promise.catch(() => {});
  await sleep(200);
}
// 13 worker: CSS.escape + unhandledrejection + tag
{
  const w = new Worker('/worker.js');
  const msg = await new Promise((resolve) => {
    w.onmessage = (e) => resolve(e.data);
    setTimeout(() => resolve(null), 4000);
  });
  w.terminate();
  out.workerRealm = !!msg && msg.esc === '\\31 a' && msg.reason === 'worker-13'
    && msg.tag === '[object DedicatedWorkerGlobalScope]'
    && msg.navTag === '[object WorkerNavigator]' && msg.ctor === 'function';
}
} catch (e) { out.__error = e.name + ': ' + e.message; }
return out;
}).catch((e) => ({ error: e.message }));
  for (const [key, name] of [['escapeValues', '1 CSS.escape values'],
  ['escapeArity', '2 CSS.escape arity+coercion'],
  ['tagDom', '3 toStringTag DOM family'],
  ['tagHost', '4 toStringTag host family'],
  ['tagDescriptor', '5 tag descriptor + text pin'],
  ['unhandledBasic', '6 unhandledrejection basic'],
  ['handlerCancels', '7 handler before notify cancels'],
  ['rejectionHandled', '8 rejectionhandled late'],
  ['onHandler', '9 onunhandledrejection + preventDefault'],
  ['ctorShape', '10 PromiseRejectionEvent ctor'],
  ['reportErrorFilename', '11 reportError filename ext+inline'],
  ['asyncRejection', '12 async fn rejection'],
  ['workerRealm', '13 worker CSS.escape+rejection+tag']]) record(name, res[key] === true, JSON.stringify(res));
  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
}
server.kill(); httpServer.close();
const passed = results.filter((r) => r.ok).length;
const failed = results.filter((r) => !r.ok).map((r) => r.name);
console.log(JSON.stringify({ ok: failed.length === 0, passed, failed }));
process.exit(failed.length === 0 ? 0 : 1);
