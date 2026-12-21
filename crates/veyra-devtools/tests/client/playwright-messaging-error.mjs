// Gate: BroadcastChannel + worker.onerror + IDBDatabase EventTarget M221 (Playwright CDP).
// Twin: puppeteer-messaging-error-bidi.mjs. Usage: node playwright-messaging-error.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const pageHtml = `<!doctype html><title>Gate</title><body>gate<script>
window.__bc = [];
window.__chan = null;
window.__openChan = (name) => {
  window.__chan = new BroadcastChannel(name);
  window.__chan.onmessage = (e) => window.__bc.push({ data: e.data, origin: e.origin });
  return window.__chan.name;
};
window.__waitBc = async (n) => {
  for (let i = 0; i < 50 && window.__bc.length < n; i++) await new Promise(r => setTimeout(r, 100));
  return window.__bc;
};
</script></body>`;
const srv = http.createServer((req, res) => {
  if (req.url === '/worker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    res.end(`onmessage = () => { throw new Error('worker boom'); };`);
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
const srv2 = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(pageHtml);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
await new Promise((r) => srv2.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const origin2 = `http://127.0.0.1:${srv2.address().port}`;

const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const endpoint = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no endpoint: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[m221] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${endpoint}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30_000);
  const newPageFn = () => ctx.newPage();
  let page2 = null;
  const ORIGIN = origin;

  await runCheck('1 BC same-origin two tabs structured clone', async () => {
    await page.goto(origin + '/a');
    page2 = await newPageFn();
    await page2.goto(origin + '/b');
    await page.evaluate(() => window.__openChan('m221'));
    await page2.evaluate(() => window.__openChan('m221'));
    await page.evaluate(() => window.__chan.postMessage({ n: 42, arr: [1, 'x'] }));
    const msgs = await page2.evaluate(() => window.__waitBc(1));
    const m = msgs[0];
    return { ok: !!m && m.data.n === 42 && m.data.arr[1] === 'x' && m.origin === ORIGIN, msgs };
  });

  await runCheck('2 BC no echo to sender', async () => {
    await new Promise((r) => setTimeout(r, 400));
    const n = await page.evaluate(() => window.__bc.length);
    return { ok: n === 0, n };
  });

  await runCheck('3 BC close stops delivery', async () => {
    await page2.evaluate(() => window.__chan.close());
    await page.evaluate(() => window.__chan.postMessage('after-close'));
    await new Promise((r) => setTimeout(r, 500));
    const n = await page2.evaluate(() => window.__bc.length);
    return { ok: n === 1, n };
  });

  await runCheck('4 BC cross-origin isolation', async () => {
    const page3 = await newPageFn();
    await page3.goto(origin2 + '/c');
    await page3.evaluate(() => window.__openChan('m221'));
    await page.evaluate(() => window.__chan.postMessage('secret'));
    await new Promise((r) => setTimeout(r, 600));
    const n = await page3.evaluate(() => window.__bc.length);
    await page3.close().catch(() => {});
    return { ok: n === 0, n };
  });

  await runCheck('5 worker.onerror ErrorEvent in parent', async () => {
    const v = await page.evaluate(async () => {
      const w = new Worker('/worker.js');
      const p = new Promise((res) => { w.onerror = (e) => res(e); setTimeout(() => res(null), 5000); });
      w.postMessage('go');
      const e = await p;
      w.terminate();
      return e ? `${e.type}:${e.message}:${typeof e.filename}:${e instanceof ErrorEvent}` : 'none';
    });
    return { ok: v.startsWith('error:') && v.includes('worker boom') && v.endsWith(':true'), v };
  });

  await runCheck('6 worker addEventListener error + preventDefault', async () => {
    const v = await page.evaluate(async () => {
      const w = new Worker('/worker.js');
      const seen = [];
      w.addEventListener('error', (e) => { seen.push('first'); e.preventDefault(); });
      w.addEventListener('error', (e) => { seen.push('second:' + e.defaultPrevented + ':' + e.cancelable); });
      const p = new Promise((res) => { const t = setInterval(() => { if (seen.length >= 2) { clearInterval(t); res(seen.join(',')); } }, 100); setTimeout(() => res(seen.join(',') || 'none'), 5000); });
      w.postMessage('go');
      const out = await p;
      w.terminate();
      return out;
    });
    return { ok: v === 'first,second:true:true', v };
  });

  const idbOpen = `new Promise((res, rej) => {
      const req = indexedDB.open('m221-db', 1);
      req.onupgradeneeded = () => req.result.createObjectStore('s');
      req.onsuccess = () => res(req.result);
      req.onerror = () => rej(req.error);
    })`;

  await runCheck('7 IDBDatabase addEventListener + dispatchEvent', async () => {
    const v = await page.evaluate(async (openSrc) => {
      const db = await eval(openSrc);
      const seen = [];
      const fn = (e) => seen.push(e.type);
      db.addEventListener('close', fn);
      const ret = db.dispatchEvent(new Event('close'));
      db.removeEventListener('close', fn);
      db.dispatchEvent(new Event('close'));
      const types = `${typeof db.addEventListener}:${typeof db.removeEventListener}:${typeof db.dispatchEvent}`;
      db.close();
      return `${seen.join(',')}:${ret}:${types}`;
    }, idbOpen);
    return { ok: v === 'close:true:function:function:function', v };
  });

  await runCheck('8 IDBDatabase handler props', async () => {
    const v = await page.evaluate(async (openSrc) => {
      const db = await eval(openSrc);
      const seen = [];
      db.onversionchange = (e) => seen.push(e.type);
      db.onerror = () => seen.push('error');
      const before = `${db.onclose}:${typeof db.onversionchange}:${typeof db.onerror}:${typeof db.onabort}`;
      db.dispatchEvent(new Event('versionchange'));
      db.onversionchange = null;
      db.dispatchEvent(new Event('versionchange'));
      db.close();
      return `${before}|${seen.join(',')}|${db.onversionchange}`;
    }, idbOpen);
    return { ok: v === 'null:function:function:object|versionchange|null' || v === 'null:function:function:function|versionchange|null', v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) {
  console.error(`[m221] ${e.message}`);
  code = 1;
} finally {
  proc.kill();
  srv.close(); srv2.close();
}
process.exit(code);
