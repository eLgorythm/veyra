// Re-run 10 depth: cross-feature M195-M198 (Playwright CDP).
// Twin: puppeteer-rerun10-depth-bidi.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  if (req.url.startsWith('/worker.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = async (e) => { if (e.data && e.data.echo) { const b = e.data.blob; postMessage({ errName: e.data.err && e.data.err.name, errMsg: e.data.err && e.data.err.message, blobType: b && b.type, blobSize: b && b.size, mapV: e.data.map && e.data.map.get('k') }); return; }
      // Worker fetch does not exist in Veyra (pre-M198 honest
      // absence); createObjectURL does, and the registry is
      // shared with the page.
      const out = [typeof URL.createObjectURL, typeof fetch];
      out.push(URL.createObjectURL(new Blob(['from-worker'], { type: 'text/plain' })));
      postMessage(out.join('|'));
    };`);
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><style>body{margin:0}</style><body>
    <div id="box" style="width:100px;height:40px;padding:10px;border:5px solid black"></div>
    <div id="half" style="width:50%;height:10px"></div><input type=file id=up>
    </body>`);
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
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[rerun10-depth] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  await page.setViewportSize({ width: 800, height: 600 });
  await page.goto(origin + '/');
  const ev = (expr) => page.evaluate(expr);
  await runCheck('1 DataTransfer file -> input.files -> blob URL fetch', async () => {
    const v = await ev(async () => {
      const dt = new DataTransfer();
      dt.items.add(new File(['hello-upload'], 'a.txt', { type: 'text/plain' }));
      const input = document.getElementById('up');
      input.files = dt.files;
      const f = input.files[0];
      const url = URL.createObjectURL(f);
      const text = await (await fetch(url)).text();
      return [input.files.length, f.name, url.startsWith('blob:'), text].join('|');
    });
    return { ok: v === '1|a.txt|true|hello-upload', v };
  });
  await runCheck('2 structuredClone File identity fields + bytes', async () => {
    const v = await ev(async () => {
      const f = new File(['xyz'], 'b.bin', { type: 'application/octet-stream', lastModified: 1234 });
      const c = structuredClone(f);
      return [c instanceof File, c.name, c.type, c.size, c.lastModified, await c.text()].join('|');
    });
    return { ok: v === 'true|b.bin|application/octet-stream|3|1234|xyz', v };
  });
  await runCheck('3 IDB roundtrip Error+Map+bigint+Blob satu record', async () => {
    const v = await ev(async () => {
      const db = await new Promise((res, rej) => { const r = indexedDB.open('rerun10', 1);
        r.onupgradeneeded = () => r.result.createObjectStore('s');
        r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
      await new Promise((res, rej) => { const tx = db.transaction('s', 'readwrite');
        tx.objectStore('s').put({ err: new TypeError('idb-boom'), m: new Map([['k', 7]]), n: 9007199254740993n, b: new Blob(['idb-blob'], { type: 'text/plain' }) }, 'key');
        tx.oncomplete = res; tx.onerror = () => rej(tx.error); });
      const got = await new Promise((res, rej) => { const r = db.transaction('s').objectStore('s').get('key');
        r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
      return [got.err instanceof TypeError, got.err.message, got.m.get('k'), String(got.n), await got.b.text()].join('|');
    });
    return { ok: v === 'true|idb-boom|7|9007199254740993|idb-blob', v };
  });
  await runCheck('4 worker postMessage Blob+Error+Map echo', async () => {
    const v = await ev(async () => {
      const w = new Worker('/worker.js');
      const p = new Promise((res) => { w.onmessage = (e) => res(e.data); setTimeout(() => res('timeout'), 3000); });
      w.postMessage({ echo: true, err: new RangeError('w-boom'), blob: new Blob(['abcd'], { type: 'text/x' }), map: new Map([['k', 42]]) });
      const d = await p; w.terminate();
      return d === 'timeout' ? d : [d.errName, d.errMsg, d.blobType, d.blobSize, d.mapV].join('|');
    });
    return { ok: v === 'RangeError|w-boom|text/x|4|42', v };
  });
  await runCheck('5 RO callback sesudah class resize + blob fetch paralel', async () => {
    const v = await ev(async () => {
      const box = document.getElementById('box');
      const seen = [];
      const ro = new ResizeObserver((es) => seen.push(Math.round(es[0].contentRect.width)));
      ro.observe(box);
      await new Promise((r) => setTimeout(r, 300));
      box.style.width = '220px';
      const text = await (await fetch(URL.createObjectURL(new Blob(['par'])))).text();
      await new Promise((r) => setTimeout(r, 400));
      ro.disconnect();
      return seen.join(',') + '|' + text;
    });
    return { ok: v === '100,220|par', v };
  });
  await runCheck('6 history.state Error+Map+Date pushState', async () => {
    const v = await ev(() => {
      history.pushState({ err: new Error('hs'), m: new Map([['a', 1]]), d: new Date(5) }, '', '#rerun10');
      const s = history.state;
      return [s.err instanceof Error, s.err.message, s.m.get('a'), s.d.getTime()].join('|');
    });
    return { ok: v === 'true|hs|1|5', v };
  });
  await runCheck('7 XHR blob GET + revoke XHR gagal jujur', async () => {
    const v = await ev(async () => {
      const url = URL.createObjectURL(new Blob(['xhr-blob'], { type: 'text/plain' }));
      const get = (u) => new Promise((res) => { const x = new XMLHttpRequest();
        x.open('GET', u); x.onload = () => res(x.status + ':' + x.responseText);
        x.onerror = () => res('error'); x.send(); });
      const first = await get(url);
      URL.revokeObjectURL(url);
      const second = await get(url);
      return first + '|' + second;
    });
    return { ok: v === '200:xhr-blob|error', v };
  });
  await runCheck('8 atob/btoa + DataTransfer string roundtrip', async () => {
    const v = await ev(() => {
      const dt = new DataTransfer();
      dt.setData('text/plain', 'drag-text');
      return [btoa('hi'), atob('aGk='), dt.getData('text/plain'), dt.types.join(',')].join('|');
    });
    return { ok: v === 'aGk=|hi|drag-text|text/plain', v };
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
