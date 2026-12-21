// Gate: worker-throw kedalaman M185 (Puppeteer BiDi).
// Twin of playwright-worker-throw-depth.mjs (same checks; transport differs).
// Build 12 tes re-run 8 (El 2026-12-12), T8-06 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. PIN checks assert the
// documented deviation as-is, labeled explicitly.
// Usage: node puppeteer-worker-throw-depth-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/worker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`
      const errs = [];
      addEventListener('error', (e) => { errs.push(e.message + ':' + e.cancelable); });
      onmessage = (m) => {
        if (m.data === 'throw') throw new Error('w-boom');
        if (m.data === 'report') reportError(new Error('w-reported'));
        if (m.data === 'query') postMessage({ kind: 'errs', errs });
        if (m.data === 'ping') postMessage('pong');
      };`);
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>WorkerMain</title><body>main</body>');
});
await new Promise((r) => fixture.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${fixture.address().port}`;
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
const record = (name, r) => {
  const ok = r?.ok === true;
  results.push({ name, ok });
  console.error(`[worker-depth] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(400);
    const out = await page.evaluate(async () => {
      const parentErrs = [];
      const w = new Worker('/worker.js');
      window.__w = w;
      w.onerror = (e) => parentErrs.push(e.message);
      const wait = (ms) => new Promise((r) => setTimeout(r, ms));
      w.postMessage('throw'); await wait(700);
      w.postMessage('throw'); await wait(700);
      w.postMessage('report'); await wait(700);
      const q = new Promise((res) => { w.onmessage = (m) => res(m.data); setTimeout(() => res('timeout'), 3000); });
      w.postMessage('query');
      const qv = await q;
      return { parentErrs, errs: qv && qv.errs ? qv.errs : [], title: document.title };
    }).catch((e) => ({ parentErrs: ['driver-err'], errs: [], title: null, err: e.message }));
    record('1 throw berulang di worker sama: 2 ErrorEvent internal', { ok: out.errs.filter((s) => s.startsWith('w-boom')).length === 2, detail: JSON.stringify(out) });
    record('2 reportError dari worker terkumpul internal', { ok: out.errs.some((s) => s.startsWith('w-reported')), detail: JSON.stringify(out.errs) });
    record('3 ErrorEvent worker cancelable=true (pin pasca-fix 111)', { ok: out.errs.length === 3 && out.errs.every((s) => s.endsWith(':true')), detail: JSON.stringify(out.errs) });
    record('4 worker.onerror parent fire 2x (M221)', { ok: out.parentErrs.length === 2 && out.parentErrs.every((s) => s.includes('w-boom')), detail: JSON.stringify(out.parentErrs) });
    const afterTerm = await page.evaluate(async () => {
      window.__w.terminate();
      await new Promise((r) => setTimeout(r, 300));
      return document.title;
    }).catch((e) => 'err:' + e.message);
    record('5 terminate sesudah throw: page tetap hidup', { ok: afterTerm === 'WorkerMain', detail: String(afterTerm) });
    const pong2 = await page.evaluate(async () => {
      const w2 = new Worker('/worker.js');
      const p = new Promise((res) => { w2.onmessage = (m) => res(m.data); setTimeout(() => res('timeout'), 3000); });
      w2.postMessage('ping');
      const v = await p;
      w2.terminate();
      return v;
    }).catch((e) => 'err:' + e.message);
    record('6 worker baru sesudah worker lama throw: pong', { ok: pong2 === 'pong', detail: String(pong2) });
} catch (e) {
  console.error(`[worker-depth] ERROR ${e.message}`);
  code = 1;
} finally {
  if (browser) await Promise.race([browser.disconnect().catch(() => {}), sleep(5000)]);
  server.kill();
  fixture.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
