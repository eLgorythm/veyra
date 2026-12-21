// Gate: pin clone — M196 membalik deviasi subset M191+M193 ke spek (Puppeteer BiDi) (T9-02).
// Twin of playwright-clone-deviation-pins.mjs.
// Usage: node puppeteer-clone-deviation-pins-bidi.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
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
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
// Per-check isolation (negctl fail-fast lesson M194).
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[clone-pins] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);

  await page.goto(origin + '/');
  const ev = (expr) => page.evaluate(expr);
  await runCheck('1 bigint + circular ter-clone (M196, dulu PIN throw)', async () => {
    const v = await ev(() => {
      const c = {}; c.s = c;
      const d = structuredClone(c);
      return [structuredClone(10n).toString(), d.s === d].join('|');
    });
    return { ok: v === '10|true', v };
  });
  await runCheck('2 typed array tetap typed (M196, dulu PIN ArrayBuffer)', async () => {
    const v = await ev(() => {
      const c = structuredClone(new Uint8Array([7, 8]));
      return [c instanceof ArrayBuffer, c instanceof Uint8Array, [...c].join(',')].join('|');
    });
    return { ok: v === 'false|true|7,8', v };
  });
  await runCheck('3 Map/Set ter-clone utuh (M196, dulu PIN plain object)', async () => {
    const v = await ev(() => {
      const m = structuredClone(new Map([['a', 1]]));
      const s = structuredClone(new Set([1, 2]));
      return [m instanceof Map, m.get('a'), s instanceof Set, s.size].join('|');
    });
    return { ok: v === 'true|1|true|2', v };
  });
  await runCheck('4 RegExp+Error utuh (M196/M197); PIN class instance plain own-props', async () => {
    const v = await ev(() => {
      class K { constructor() { this.x = 1; } m() { return 2; } }
      const r = structuredClone(/ab/gi);
      const k = structuredClone(new K());
      const e = structuredClone(new Error('boom'));
      return [r instanceof RegExp, r.source, r.flags, k instanceof K, k.x, typeof k.m, e instanceof Error, e.message].join('|');
    });
    return { ok: v === 'true|ab|gi|false|1|undefined|true|boom', v };
  });
  await runCheck('5 Date ter-clone utuh (bukan pin deviasi)', async () => {
    const v = await ev(() => {
      const d = structuredClone(new Date(1234567890));
      return [d instanceof Date, d.getTime()].join('|');
    });
    return { ok: v === 'true|1234567890', v };
  });
  await runCheck('6 PIN structuredClone transfer MessagePort throw', async () => {
    const v = await ev(() => {
      const ch = new MessageChannel();
      try { structuredClone(ch.port1, { transfer: [ch.port1] }); return 'ok'; }
      catch (e) { return e.name; }
    });
    return { ok: v === 'DataCloneError', v };
  });
  await runCheck('7 BroadcastChannel hadir (M221), onmessageerror null-prop', async () => {
    const v = await ev(() => [typeof BroadcastChannel, typeof window.onmessageerror,
      'onmessageerror' in window].join('|'));
    return { ok: v === 'function|object|true', v };
  });
  await runCheck('8 worker postMessage clone (M197: Date/undefined utuh)', async () => {
    const v = await ev(async () => {
      const w = new Worker('/worker.js');
      const reply = new Promise((res) => { w.onmessage = (e) => res(e.data); });
      w.postMessage({ nested: { x: 5 }, when: new Date(9), u: undefined });
      const d = await Promise.race([reply, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
      w.terminate();
      return typeof d === 'object' ? [d.kind, d.isDate, d.val, d.undef, (d.keys || []).sort().join(',')].join('|') : String(d);
    });
    return { ok: v === 'object|false|5|undefined|nested,u,when', v };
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
