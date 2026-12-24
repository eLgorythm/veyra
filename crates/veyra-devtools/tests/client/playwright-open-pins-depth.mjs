// Gate: kedalaman 4 pin terbuka re-run 8 (Playwright CDP) (T9-05).
// Twin of puppeteer-open-pins-depth-bidi.mjs.
// Usage: node playwright-open-pins-depth.mjs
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
  console.error(`[open-pins] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  await runCheck('1 IDBDatabase EventTarget hadir (M221), tx/request punya', async () => {
    const v = await page.evaluate(async () => {
      const db = await new Promise((res) => {
        const rq = indexedDB.open('t905', 1);
        rq.onupgradeneeded = () => rq.result.createObjectStore('s');
        rq.onsuccess = () => res(rq.result);
        rq.onerror = () => res(null);
      });
      if (!db) return 'no-db';
      const tx = db.transaction('s', 'readonly');
      const rq = tx.objectStore('s').get('k');
      const out = [typeof db.addEventListener, typeof db.removeEventListener,
        typeof db.dispatchEvent, typeof tx.addEventListener,
        typeof rq.addEventListener].join('|');
      db.close();
      return out;
    });
    return { ok: v === 'function|function|function|function|function', v };
  });
  await runCheck('2 IDB handler IDL onsuccess/onerror/oncomplete ada', async () => {
    const v = await page.evaluate(async () => {
      const db = await new Promise((res) => {
        const rq = indexedDB.open('t905b', 1);
        rq.onupgradeneeded = () => rq.result.createObjectStore('s');
        rq.onsuccess = () => res(rq.result);
        rq.onerror = () => res(null);
      });
      if (!db) return 'no-db';
      const tx = db.transaction('s', 'readonly');
      const rq = tx.objectStore('s').get('k');
      const done = new Promise((res) => { rq.onsuccess = () => res('success'); rq.onerror = () => res('error'); });
      const out = ['onsuccess' in rq, 'onerror' in rq, 'oncomplete' in tx,
        'onerror' in tx, await done].join('|');
      db.close();
      return out;
    });
    return { ok: v === 'true|true|true|true|success', v };
  });
  await runCheck('3 worker.onerror fire di parent (M221)', async () => {
    const v = await page.evaluate(async () => {
      const w = new Worker('/worker-throw.js');
      let fired = 'no';
      w.onerror = () => { fired = 'yes'; };
      let listener = 'no';
      w.addEventListener('error', () => { listener = 'yes'; });
      await new Promise((r) => setTimeout(r, 800));
      const out = [typeof w.addEventListener, fired, listener, document.title].join('|');
      w.terminate();
      return out;
    });
    return { ok: v === 'function|yes|yes|Gate', v };
  });
  await runCheck('4 <style> dinamis append diterapkan (M219)', async () => {
    const v = await page.evaluate(() => {
      const st = document.createElement('style');
      st.textContent = '#dyn1 { color: rgb(9,9,9); }';
      document.head.appendChild(st);
      const d = document.createElement('div'); d.id = 'dyn1';
      document.body.appendChild(d);
      const out = getComputedStyle(d).getPropertyValue('color');
      st.remove(); d.remove();
      return out;
    });
    return { ok: v === '#090909', v };
  });
  await runCheck('5 style textContent diubah diterapkan + insertRule+adoptedStyleSheets hadir (M239, pin M219 berbalik)', async () => {
    const v = await page.evaluate(() => {
      const st = document.createElement('style');
      st.textContent = '#dyn2 { color: rgb(9,9,9); }';
      document.head.appendChild(st);
      const d = document.createElement('div'); d.id = 'dyn2';
      document.body.appendChild(d);
      st.textContent = '#dyn2 { color: rgb(8,8,8); }';
      const out = [getComputedStyle(d).getPropertyValue('color'),
        typeof st.sheet?.insertRule, 'adoptedStyleSheets' in document].join('|');
      st.remove(); d.remove();
      return out;
    });
    return { ok: v === '#080808|function|true', v };
  });
  await runCheck('6 <link> stylesheet dinamis sesudah load diterapkan (M211)', async () => {
    const v = await page.evaluate(async () => {
      const d = document.createElement('div'); d.id = 'dynlink';
      document.body.appendChild(d);
      const link = document.createElement('link');
      link.rel = 'stylesheet'; link.href = '/dyn.css';
      document.head.appendChild(link);
      await new Promise((r) => setTimeout(r, 600));
      const out = getComputedStyle(d).getPropertyValue('color');
      link.remove(); d.remove();
      return out;
    });
    return { ok: v === '#060606', v };
  });
  await runCheck('7 fragment spasi URL ctor percent-encode (M200 A200-H35)', async () => {
    const v = await page.evaluate(() => {
      const a = document.createElement('a');
      a.href = 'http://127.0.0.1/p#a b';
      return [String(a.hash), new URL('http://127.0.0.1/p#a b').hash,
        new URLSearchParams('q=a b').toString()].join('|');
    });
    return { ok: v === '#a%20b|#a%20b|q=a+b', v }; // M232: anchor.hash present
  });
  await runCheck('8 location.hash setter settle percent-encode', async () => {
    const v = await page.evaluate(async () => {
      location.hash = 'x y#z';
      await new Promise((r) => setTimeout(r, 500));
      const out = location.hash;
      history.replaceState(null, '', location.pathname);
      return out;
    });
    return { ok: v === '#x%20y#z', v };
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
