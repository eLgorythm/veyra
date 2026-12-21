// Gate: reportError/ErrorEvent/DOMException surface pins (109/110/111).
// Twin of playwright-error-surface.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-09/T-10 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-error-surface-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/worker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    return res.end(`
      self.__errs = [];
      self.addEventListener('error', (e) => { self.__errs.push({ cancelable: e.cancelable, type: e.type, message: e.message }); });
      self.onmessage = (m) => {
        if (m.data === 'throw') { setTimeout(() => { throw new Error('worker-boom'); }, 0); }
        if (m.data === 'report') {
          const before = self.__errs.length;
          reportError(new Error('worker-reported'));
          self.postMessage({ kind: 'report-result', errs: self.__errs.slice(before) });
        }
        if (m.data === 'query') self.postMessage({ kind: 'errs', errs: self.__errs });
      };
    `);
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Blank</title><body>BLANK</body>');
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
  console.error(`[error-surface] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 110 M194: reportError filename = document URL inline (stack position)", await page.evaluate("(async () => { try { \n      let got = null;\n      const h = (e) => { got = { filename: e.filename, lineno: e.lineno, colno: e.colno, message: e.message }; };\n      window.addEventListener('error', h);\n      reportError(new Error('pin-110'));\n      window.removeEventListener('error', h);\n      const ok = got !== null && got.filename === location.href && got.message === 'pin-110';\n      return { ok, detail: JSON.stringify(got) + ' href=' + location.href }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 PIN 109 sisa: String(DOMException) is [object DOMException] (spec: \"AbortError: x\", M194 tag)", await page.evaluate("(async () => { try { \n      const s = String(new DOMException('x', 'AbortError'));\n      const ok = s === '[object DOMException]';\n      return { ok, detail: 'String=' + s }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 109 fixed M194: Object.prototype.toString DOMException/ErrorEvent tags", await page.evaluate("(async () => { try { \n      const a = Object.prototype.toString.call(new DOMException('x', 'AbortError'));\n      const b = Object.prototype.toString.call(new ErrorEvent('error', { message: 'm' }));\n      const ok = a === '[object DOMException]' && b === '[object ErrorEvent]';\n      return { ok, detail: a + ' | ' + b }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 DOMException name/message/code still correct", await page.evaluate("(async () => { try { \n      const e = new DOMException('x', 'AbortError');\n      const ok = e.name === 'AbortError' && e.message === 'x' && e.code === 20 && e instanceof DOMException;\n      return { ok, detail: [e.name, e.message, e.code].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 ErrorEvent ctor fields", await page.evaluate("(async () => { try { \n      const err = new Error('inner');\n      const e = new ErrorEvent('error', { message: 'm', filename: 'f.js', lineno: 3, colno: 4, error: err });\n      const ok = e.message === 'm' && e.filename === 'f.js' && e.lineno === 3 && e.colno === 4 && e.error === err && e.type === 'error';\n      return { ok, detail: [e.message, e.filename, e.lineno, e.colno].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    // M185: worker reportError/throw must NOT destroy the
    // parent context (was PIN 111: engine thread panic).
    // Spec: worker ErrorEvent cancelable=true, page unaffected.
    await page.evaluate(() => {
      window.__wr = [];
      const w = new Worker('/worker.js');
      window.__w = w;
      w.onmessage = (m) => window.__wr.push(m.data);
      w.postMessage('report');
    }).catch(() => {});
    await sleep(1000);
    const report = await page.evaluate(() => ({ title: document.title, wr: window.__wr })).catch((e) => ({ title: null, wr: [], err: e.message }));
    const reportErr = (report.wr.find((m) => m.kind === 'report-result') || {}).errs?.[0];
    record('6 worker reportError: page survives, ErrorEvent cancelable', { ok: report.title === 'Blank' && reportErr?.cancelable === true && reportErr?.message === 'worker-reported', detail: JSON.stringify(report) });
    await page.evaluate(() => { window.__w.postMessage('throw'); }).catch(() => {});
    await sleep(1000);
    await page.evaluate(() => { window.__w.postMessage('query'); }).catch(() => {});
    await sleep(1000);
    const afterThrow = await page.evaluate(() => ({ title: document.title, wr: window.__wr })).catch((e) => ({ title: null, wr: [], err: e.message }));
    const throwErr = (afterThrow.wr.filter((m) => m.kind === 'errs').pop() || {}).errs?.find((e) => e.message === 'worker-boom');
    record('7 worker uncaught throw: page survives, ErrorEvent cancelable', { ok: afterThrow.title === 'Blank' && throwErr?.cancelable === true, detail: JSON.stringify(afterThrow) });
    let recovered = false;
    try {
      await page.goto(origin + '/blank', { timeout: 10_000 });
      recovered = (await page.evaluate(() => document.title)) === 'Blank';
    } catch (e) { recovered = false; }
    record('8 page fully usable after worker errors (re-goto)', { ok: recovered, detail: 're-goto/evaluate failed after worker errors' });

} catch (e) {
  console.error(`[error-surface] ERROR ${e.message}`);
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
