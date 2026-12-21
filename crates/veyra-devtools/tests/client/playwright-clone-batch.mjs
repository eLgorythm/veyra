// Gate: batch kecil sisa clone M197 (Playwright CDP).
// Twin: puppeteer-clone-batch-bidi.mjs.
// Usage: node playwright-clone-batch.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  if (req.url.startsWith('/frame.html')) {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    return res.end(`<!doctype html><title>kid</title><script>
      addEventListener('message', (e) => {
        const d = e.data;
        parent.postMessage('kid:' + [d.e instanceof TypeError, d.e.name, d.e.message, d.d instanceof DOMException, d.d.name].join('|'), '*');
      });
    </script>`);
  }
  if (req.url.startsWith('/worker.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = (e) => { const d = e.data;
      postMessage([d.when instanceof Date, d.when.getTime(), d.m instanceof Map, String(d.m.get('a')), 'u' in d, d.self === d].join('|')); };`);
  }
  if (req.url.startsWith('/worker2.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = () => { const o = { e: new TypeError('werr'), when: new Date(42), m: new Map([['k', 7]]), u: undefined }; o.self = o; postMessage(o); };`);
  }
  if (req.url.startsWith('/worker3.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = () => { try { postMessage(() => {}); postMessage('ok'); } catch (e) { postMessage(e.name); } };`);
  }
  if (req.url.startsWith('/worker4.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = (e) => { const d = e.data;
      if (d === undefined) postMessage('undef');
      else postMessage([d instanceof DOMException, d.name, d.message].join('|')); };`);
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><body><iframe id=kid src="/frame.html"></iframe></body>`);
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
  console.error(`[clone-batch] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  const ev = (expr) => page.evaluate(expr);
  await runCheck('1 Error clone structuredClone (instanceof/name/message/stack)', async () => {
    const v = await ev(() => {
      const e = new Error('boom'); const c = structuredClone(e);
      return [c instanceof Error, c !== e, c.name, c.message, typeof c.stack, c.stack === e.stack].join('|');
    });
    return { ok: v === 'true|true|Error|boom|string|true', v };
  });
  await runCheck('2 Error subclass name+proto (TypeError/RangeError/custom→Error)', async () => {
    const v = await ev(() => {
      const t = structuredClone(new TypeError('t'));
      const r = structuredClone(new RangeError('r'));
      const custom = new Error('c'); custom.name = 'MyError';
      const cc = structuredClone(custom);
      return [t instanceof TypeError, t.name, r instanceof RangeError, cc instanceof Error, cc.name].join('|');
    });
    return { ok: v === 'true|TypeError|true|true|Error', v };
  });
  await runCheck('3 DOMException clone (instanceof/name/message/code, bukan Error)', async () => {
    const v = await ev(() => {
      const d = new DOMException('nope', 'AbortError'); const c = structuredClone(d);
      return [c instanceof DOMException, c instanceof Error, c.name, c.message, c.code].join('|');
    });
    return { ok: v === 'true|false|AbortError|nope|20', v };
  });
  await runCheck('4 Error+DOMException nested/circular identity', async () => {
    const v = await ev(() => {
      const o = { e: new Error('x'), d: new DOMException('y', 'NotFoundError') };
      o.self = o; o.again = o.e;
      const c = structuredClone(o);
      return [c.self === c, c.again === c.e, c.e instanceof Error, c.d instanceof DOMException, c.d.code].join('|');
    });
    return { ok: v === 'true|true|true|true|8', v };
  });
  await runCheck('5 IDB simpan Error+DOMException', async () => {
    const v = await ev(async () => {
      const db = await new Promise((res, rej) => {
        const rq = indexedDB.open('m197', 1);
        rq.onupgradeneeded = () => rq.result.createObjectStore('s');
        rq.onsuccess = () => res(rq.result); rq.onerror = () => rej(rq.error);
      });
      await new Promise((res, rej) => {
        const tx = db.transaction('s', 'readwrite');
        tx.objectStore('s').put({ e: new TypeError('idb'), d: new DOMException('z', 'QuotaExceededError') }, 'k');
        tx.oncomplete = res; tx.onerror = () => rej(tx.error);
      });
      const got = await new Promise((res, rej) => {
        const rq = db.transaction('s').objectStore('s').get('k');
        rq.onsuccess = () => res(rq.result); rq.onerror = () => rej(rq.error);
      });
      return [got.e instanceof TypeError, got.e.message, got.d instanceof DOMException, got.d.name].join('|');
    });
    return { ok: v === 'true|idb|true|QuotaExceededError', v };
  });
  await runCheck('6 history.state Error', async () => {
    const v = await ev(() => {
      history.pushState({ e: new RangeError('hs') }, '');
      const s = history.state;
      return [s.e instanceof RangeError, s.e.message].join('|');
    });
    return { ok: v === 'true|hs', v };
  });
  await runCheck('7 postMessage frame Error+DOMException', async () => {
    const v = await ev(async () => {
      const kid = document.getElementById('kid').contentWindow;
      const reply = new Promise((res) => addEventListener('message', (e) => res(e.data), { once: true }));
      kid.postMessage({ e: new TypeError('pm'), d: new DOMException('q', 'AbortError') }, '*');
      return Promise.race([reply, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
    });
    return { ok: v === 'kid:true|TypeError|pm|true|AbortError', v };
  });
  await runCheck('8 worker postMessage Date/Map/circular/bigint/undefined page→worker', async () => {
    const v = await ev(async () => {
      const w = new Worker('/worker.js');
      const reply = new Promise((res) => { w.onmessage = (e) => res(e.data); });
      const o = { when: new Date(9), m: new Map([['a', 10n]]), u: undefined };
      o.self = o;
      w.postMessage(o);
      const d = await Promise.race([reply, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
      w.terminate();
      return String(d);
    });
    return { ok: v === 'true|9|true|10|true|true', v };
  });
  await runCheck('9 worker→page Error/Date/Map/undefined', async () => {
    const v = await ev(async () => {
      const w = new Worker('/worker2.js');
      const reply = new Promise((res) => { w.onmessage = (e) => res(e.data); });
      w.postMessage('go');
      const d = await Promise.race([reply, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
      w.terminate();
      if (typeof d !== 'object' || !d) return String(d);
      return [d.e instanceof TypeError, d.e.message, d.when instanceof Date, d.when.getTime(),
        d.m instanceof Map, d.m.get('k'), 'u' in d, d.u === undefined, d.self === d].join('|');
    });
    return { ok: v === 'true|werr|true|42|true|7|true|true|true', v };
  });
  await runCheck('10 worker postMessage function throw DataCloneError dua arah', async () => {
    const v = await ev(async () => {
      const w = new Worker('/worker3.js');
      let pageErr = 'ok';
      try { w.postMessage(() => {}); } catch (e) { pageErr = e.name; }
      const reply = new Promise((res) => { w.onmessage = (e) => res(e.data); });
      w.postMessage('go');
      const d = await Promise.race([reply, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
      w.terminate();
      return [pageErr, d].join('|');
    });
    return { ok: v === 'DataCloneError|DataCloneError', v };
  });
  await runCheck('11 worker undefined top-level + DOMException ke worker', async () => {
    const v = await ev(async () => {
      const w = new Worker('/worker4.js');
      const replies = [];
      const done = new Promise((res) => { w.onmessage = (e) => { replies.push(e.data); if (replies.length === 2) res(); }; });
      w.postMessage(undefined);
      w.postMessage(new DOMException('wd', 'TimeoutError'));
      await Promise.race([done, new Promise((r) => setTimeout(r, 3000))]);
      w.terminate();
      return replies.join('|');
    });
    return { ok: v === 'undef|true|TimeoutError|wd', v };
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
