// Gate: pin deviasi M192+M194 (Playwright CDP) (T9-03).
// Twin of puppeteer-deviation-pins-m192-m194-bidi.mjs.
// Usage: node playwright-deviation-pins-m192-m194.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const srv = http.createServer((req, res) => {
  if (req.url.startsWith('/worker.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = (e) => {
      const d = e.data;
      postMessage({ kind: typeof d, isDate: d instanceof Date, keys: d && typeof d === 'object' ? Object.keys(d) : null, val: d && d.nested ? d.nested.x : null, undef: d && 'u' in d ? String(d.u) : 'absent' });
    };`);
  }
  if (req.url.startsWith('/worker-throw.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`setTimeout(() => { throw new Error('w-boom'); }, 50);`);
  }
  if (req.url.startsWith('/dyn.css')) {
    res.writeHead(200, { 'content-type': 'text/css' });
    return res.end('#dynlink { color: rgb(6,6,6); }');
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><body><div id=host>hi</div>
  <script>window.__visAtLoad = document.visibilityState;
  window.__visChanges = 0;
  document.addEventListener('visibilitychange', () => { window.__visChanges++; });</script></body>`);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
// Per-check isolation (negctl fail-fast lesson M194): a throwing
// check records FAIL and the rest still run.
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[dev-pins] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30_000);

  await page.goto(origin + '/');
  await runCheck('1 PIN flip background tanpa visibilitychange, hasFocus tetap true', async () => {
    const bg = await ctx.newPage({ background: true });
    await bg.goto(origin + '/bg');
    await sleep(300);
    const v = await bg.evaluate(() => [document.visibilityState, document.hidden,
      document.hasFocus(), window.__visChanges].join('|'));
    const fg = await page.evaluate(() => [document.visibilityState, window.__visChanges].join('|'));
    await bg.bringToFront(); await sleep(300);
    const v2 = await bg.evaluate(() => [document.visibilityState, window.__visChanges].join('|'));
    await bg.close();
    return { ok: v === 'hidden|true|true|0' && fg === 'visible|0' && v2 === 'visible|0', v, fg, v2 };
  });
  await runCheck('2 text/comment/doctype tags + ctor (M242 CharacterData chain)', async () => {
    const v = await page.evaluate(() => [
      Object.prototype.toString.call(document.createTextNode('x')),
      Object.prototype.toString.call(document.createComment('y')),
      Object.prototype.toString.call(document.doctype),
      document.createTextNode('x').constructor.name].join('|'));
    return { ok: v === '[object Text]|[object Comment]|[object DocumentType]|Text', v };
  });
  await runCheck('3 PIN CSS.escape lone surrogate -> U+FFFD, digit/dash/ctrl spek', async () => {
    const v = await page.evaluate(() => [
      [...CSS.escape('\uD800')].map((c) => c.codePointAt(0).toString(16)).join(','),
      CSS.escape('1a'), CSS.escape('-'), CSS.escape('a b')].join('|'));
    return { ok: v === 'fffd|\\31 a|\\-|a\\ b', v };
  });
  await runCheck('4 reportError filename = URL halaman (stack penciptaan)', async () => {
    const v = await page.evaluate(async () => {
      const seen = [];
      const h = (e) => seen.push([e.message, e.filename === location.href, e.cancelable].join('|'));
      addEventListener('error', h);
      reportError(new Error('t9-03'));
      await new Promise((r) => setTimeout(r, 300));
      removeEventListener('error', h);
      return seen.join(';');
    });
    return { ok: v === 't9-03|true|true', v };
  });
  await runCheck('5 PIN iterator proto belum Symbol.toStringTag', async () => {
    const v = await page.evaluate(() => [
      Object.prototype.toString.call(document.querySelectorAll('div')[Symbol.iterator]()),
      Object.prototype.toString.call(document.body.classList[Symbol.iterator]()),
      Object.prototype.toString.call(new Headers()[Symbol.iterator]()),
      Object.prototype.toString.call(new URLSearchParams()[Symbol.iterator]())].join('|'));
    return { ok: v === '[object Object]|[object Object]|[object Object]|[object Object]', v };
  });
  await runCheck('6 toStringTag sampel window/navigator/element/IDB', async () => {
    const v = await page.evaluate(async () => {
      const db = await new Promise((res) => {
        const rq = indexedDB.open('t903', 1);
        rq.onupgradeneeded = () => rq.result.createObjectStore('s');
        rq.onsuccess = () => res(rq.result);
        rq.onerror = () => res(null);
      });
      const out = [Object.prototype.toString.call(window),
        Object.prototype.toString.call(navigator),
        Object.prototype.toString.call(document.body),
        db ? Object.prototype.toString.call(db) : 'no-db'].join('|');
      if (db) db.close();
      return out;
    });
    return { ok: v === '[object Window]|[object Navigator]|[object HTMLBodyElement]|[object IDBDatabase]', v };
  });
  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
