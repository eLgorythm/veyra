// Gate: clone spek penuh M196 (Playwright CDP).
// Twin: puppeteer-clone-full-bidi.mjs.
// Usage: node playwright-clone-full.mjs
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
        const summary = 'kid:' + [d.m instanceof Map, d.m.get('x').toString(), d.self === d].join('|');
        parent.postMessage(summary, '*');
      });
    </script>`);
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
// Per-check isolation: a throwing check records FAIL and the
// rest still run (negctl discriminates per-check, not fail-fast).
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[clone-full] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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

  await runCheck('1 circular identity (object + array cycle)', async () => {
    const v = await ev(() => {
      const a = { n: 1 }; a.self = a; a.list = [a];
      const arr = [1]; arr.push(arr);
      const c = structuredClone(a); const d = structuredClone(arr);
      return [c.self === c, c.list[0] === c, c !== a, d[1] === d, d[0]].join('|');
    });
    return { ok: v === 'true|true|true|true|1', v };
  });
  await runCheck('2 diamond shared-ref identity', async () => {
    const v = await ev(() => {
      const shared = { x: 7 };
      const c = structuredClone({ p: shared, q: shared, m: new Map([['s', shared]]) });
      return [c.p === c.q, c.m.get('s') === c.p, c.p.x].join('|');
    });
    return { ok: v === 'true|true|7', v };
  });
  await runCheck('3 Map key object + order + nested', async () => {
    const v = await ev(() => {
      const k = { id: 1 };
      const m = new Map([[k, 'v'], ['a', new Map([['b', 2]])]]);
      const c = structuredClone({ m, k });
      return [c.m instanceof Map, c.m.size, c.m.get(c.k), [...c.m.keys()][1],
        c.m.get('a') instanceof Map, c.m.get('a').get('b')].join('|');
    });
    return { ok: v === 'true|2|v|a|true|2', v };
  });
  await runCheck('4 Set values + member identity', async () => {
    const v = await ev(() => {
      const member = { y: 3 };
      const c = structuredClone({ s: new Set([1, 'two', member]), member });
      return [c.s instanceof Set, c.s.size, c.s.has(1), c.s.has('two'), c.s.has(c.member)].join('|');
    });
    return { ok: v === 'true|3|true|true|true', v };
  });
  await runCheck('5 RegExp source/flags, lastIndex 0', async () => {
    const v = await ev(() => {
      const re = /ab+c/gi; re.lastIndex = 3;
      const c = structuredClone(re);
      return [c instanceof RegExp, c.source, c.flags, c.lastIndex, c.test('xxABBC')].join('|');
    });
    return { ok: v === 'true|ab+c|gi|0|true', v };
  });
  await runCheck('6 every TypedArray kind round-trips typed', async () => {
    const v = await ev(() => {
      const kinds = ['Int8Array','Uint8Array','Uint8ClampedArray','Int16Array','Uint16Array',
        'Int32Array','Uint32Array','Float32Array','Float64Array'];
      const out = [];
      for (const name of kinds) {
        const c = structuredClone(new window[name]([3, 4]));
        out.push(c instanceof window[name] && c[0] === 3 && c[1] === 4 && c.length === 2);
      }
      const b1 = structuredClone(new BigInt64Array([-5n]));
      const b2 = structuredClone(new BigUint64Array([6n]));
      out.push(b1 instanceof BigInt64Array && b1[0] === -5n);
      out.push(b2 instanceof BigUint64Array && b2[0] === 6n);
      return out.join('|');
    });
    return { ok: v === Array(11).fill('true').join('|'), v };
  });
  await runCheck('7 views share one cloned buffer (offset view + sibling + buffer)', async () => {
    const v = await ev(() => {
      const buf = new ArrayBuffer(8);
      const full = new Uint8Array(buf); full.set([1,2,3,4,5,6,7,8]);
      const sub = new Uint8Array(buf, 2, 3);
      const c = structuredClone({ buf, full, sub });
      c.sub[0] = 99;
      return [c.sub instanceof Uint8Array, c.sub.byteOffset, c.sub.length,
        c.full[2], new Uint8Array(c.buf)[2], c.full.buffer === c.buf, c.sub.buffer === c.buf].join('|');
    });
    return { ok: v === 'true|2|3|99|99|true|true', v };
  });
  await runCheck('8 DataView offset/length + shared buffer', async () => {
    const v = await ev(() => {
      const buf = new ArrayBuffer(8);
      new Uint8Array(buf).set([0,0,0,42,0,0,0,0]);
      const dv = new DataView(buf, 2, 4);
      const c = structuredClone({ buf, dv });
      return [c.dv instanceof DataView, c.dv.byteOffset, c.dv.byteLength,
        c.dv.getUint8(1), c.dv.buffer === c.buf].join('|');
    });
    return { ok: v === 'true|2|4|42|true', v };
  });
  await runCheck('9 bigint exact (huge, negative, nested)', async () => {
    const v = await ev(() => {
      const big = -(10n ** 40n) - 12345n;
      const c = structuredClone({ big, arr: [big], m: new Map([[big, 1]]) });
      return [typeof c.big, c.big === big, c.arr[0] === big, c.m.get(big)].join('|');
    });
    return { ok: v === 'bigint|true|true|1', v };
  });
  await runCheck('10 Blob/File clone (type, bytes, name, lastModified)', async () => {
    const v = await ev(async () => {
      const blob = new Blob(['hello'], { type: 'text/plain' });
      const file = new File(['data!'], 'x.txt', { type: 'text/plain', lastModified: 1234567 });
      const c = structuredClone({ blob, file });
      const bt = await c.blob.text(); const ft = await c.file.text();
      return [c.blob instanceof Blob, c.blob instanceof File, c.blob.type, c.blob.size, bt,
        c.file instanceof File, c.file instanceof Blob, c.file.name, c.file.lastModified, ft].join('|');
    });
    return { ok: v === 'true|false|text/plain|5|hello|true|true|x.txt|1234567|data!', v };
  });
  await runCheck('11 IDB stores Map + circular + bigint record', async () => {
    const v = await ev(async () => {
      const req = (r) => new Promise((res, rej) => { r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
      await req(indexedDB.deleteDatabase('m196-clone'));
      const db = await new Promise((res, rej) => {
        const open = indexedDB.open('m196-clone', 1);
        open.onupgradeneeded = () => open.result.createObjectStore('s');
        open.onsuccess = () => res(open.result); open.onerror = () => rej(open.error);
      });
      const rec = { m: new Map([['k', 9n]]), n: 1 }; rec.self = rec;
      await req(db.transaction('s', 'readwrite').objectStore('s').put(rec, 'r1'));
      const got = await req(db.transaction('s').objectStore('s').get('r1'));
      db.close();
      return [got.m instanceof Map, got.m.get('k').toString(), got.self === got, got.n].join('|');
    });
    return { ok: v === 'true|9|true|1', v };
  });
  await runCheck('12 history.state circular + Map', async () => {
    const v = await ev(() => {
      const st = { m: new Map([['a', 1]]) }; st.self = st;
      history.pushState(st, '', '/state1');
      const got = history.state;
      return [got.m instanceof Map, got.m.get('a'), got.self === got].join('|');
    });
    return { ok: v === 'true|1|true', v };
  });
  await runCheck('13 postMessage Map + circular antar frame', async () => {
    const v = await ev(async () => {
      const frame = document.getElementById('kid');
      const reply = new Promise((res) => {
        const h = (e) => { if (typeof e.data === 'string' && e.data.startsWith('kid:')) { removeEventListener('message', h); res(e.data); } };
        addEventListener('message', h);
        setTimeout(() => res('timeout'), 4000);
      });
      const payload = { m: new Map([['x', 5n]]) }; payload.self = payload;
      frame.contentWindow.postMessage(payload, '*');
      return reply;
    });
    return { ok: v === 'kid:true|5|true', v };
  });
  await runCheck('14 function/symbol still throw (nested too)', async () => {
    const v = await ev(() => {
      const t = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };
      return [t(() => structuredClone(() => {})), t(() => structuredClone(Symbol('s'))),
        t(() => structuredClone({ f: () => {} })), t(() => structuredClone(new Map([[() => {}, 1]])))].join('|');
    });
    return { ok: v === 'DataCloneError|DataCloneError|DataCloneError|DataCloneError', v };
  });
  await runCheck('15 clone isolation (mutating clone leaves original)', async () => {
    const v = await ev(() => {
      const src = { m: new Map([['a', 1]]), ta: new Uint8Array([1, 2]) };
      const c = structuredClone(src);
      c.m.set('a', 99); c.ta[0] = 99;
      return [src.m.get('a'), src.ta[0], c.m.get('a'), c.ta[0]].join('|');
    });
    return { ok: v === '1|1|99|99', v };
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
