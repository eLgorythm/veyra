// Gate: pin deviasi M186+M189 DOM mutation (Puppeteer BiDi).
// Twin of playwright-dom-mutation-pins.mjs (same checks; transport differs).
// Build 12 tes re-run 8 (El 2026-12-12), T8-05 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. PIN checks assert the
// documented deviation as-is, labeled explicitly.
// Usage: node puppeteer-dom-mutation-pins-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Blank</title><body>blank</body>');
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
  console.error(`[dom-pins] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(400);
    const ev = async (name, expr, want) => {
      const got = await page.evaluate(expr).catch((e) => 'driver-threw:' + e.message);
      record(name, { ok: got === want, detail: 'got=' + JSON.stringify(got) + ' want=' + JSON.stringify(want) });
    };
    await ev("1 replaceChildren ada (M233)", "(() => String(typeof document.createElement('div').replaceChildren))()", "function");
    await ev("2 before/after ada (M233)", "(() => { const el = document.createElement('div'); return [typeof el.before, typeof el.after].join('|'); })()", "function|function");
    await ev("3 PIN cloneNode options-object truthy = deep", "(() => { const o = document.createElement('div'); o.innerHTML = '<span>a</span>'; return o.cloneNode({ deep: true }).innerHTML; })()", "<span>a</span>");
    await ev("4 PIN dirty value form tidak ikut ter-clone", "(() => { const i = document.createElement('input'); i.value = 'dirty'; return JSON.stringify(i.cloneNode(true).value); })()", "\"\"");
    await ev("5 PIN dirty checked tidak ikut ter-clone", "(() => { const i = document.createElement('input'); i.type = 'checkbox'; i.checked = true; return String(i.cloneNode(true).checked); })()", "false");
    await ev("6 PIN live range lain ter-update saat range dimutasi (M236)", "(() => { const t = document.createTextNode('0123456789'); const w = document.createElement('div'); w.appendChild(t); document.body.appendChild(w); const ra = document.createRange(); ra.setStart(t, 2); ra.setEnd(t, 8); const rb = document.createRange(); rb.setStart(t, 0); rb.setEnd(t, 10); ra.deleteContents(); const out = [t.data, rb.startOffset, rb.endOffset].join('|'); w.remove(); return out; })()", "0189|0|4");
    await ev("7 PIN MutationObserver tidak menerima record mutasi Range", "(async () => { const t = document.createTextNode('abcdef'); const w = document.createElement('div'); w.appendChild(t); document.body.appendChild(w); let n = -1; const mo = new MutationObserver((recs) => { n = recs.length; }); mo.observe(w, { childList: true, characterData: true, subtree: true }); const r = document.createRange(); r.setStart(t, 1); r.setEnd(t, 3); r.deleteContents(); await new Promise((res) => setTimeout(res, 300)); mo.disconnect(); w.remove(); return String(n); })()", "-1");
    await ev("8 PIN insertNode Document tidak throw, setStart Doctype InvalidNodeTypeError (M236)", "(() => { let a; const r1 = document.createRange(); try { r1.setStart(document, 0); r1.insertNode(document.createElement('i')); a = 'no-throw'; } catch (e) { a = e.name; } let b; const r2 = document.createRange(); try { r2.setStart(document.doctype, 0); r2.insertNode(document.createElement('i')); b = 'no-throw'; } catch (e) { b = e.name; } return a + '|' + b; })()", "no-throw|InvalidNodeTypeError");
} catch (e) {
  console.error(`[dom-pins] ERROR ${e.message}`);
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
