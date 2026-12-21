// Gate: pin deviasi M187 event (Puppeteer BiDi).
// Twin of playwright-event-deviation-pins.mjs (same checks; transport differs).
// Build 12 tes re-run 8 (El 2026-12-12), T8-04 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. PIN checks assert the
// documented deviation as-is, labeled explicitly.
// Usage: node puppeteer-event-deviation-pins-bidi.mjs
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
  console.error(`[event-pins] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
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
    await ev("1 PIN timeStamp origin bukan performance origin (offset + monoton)", "(async () => { const e1 = new Event('x'); const off = Math.abs(e1.timeStamp - performance.now()); await new Promise(r => setTimeout(r, 40)); const e2 = new Event('x'); return [off > 5, e2.timeStamp > e1.timeStamp].join('|'); })()", "true|true");
    await ev("2 PIN IDBDatabase tanpa metode EventTarget (passive tak bisa didaftarkan)", "(async () => { const reqP = (r) => new Promise((res, rej) => { r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); }); const open = indexedDB.open('pin-db', 1); open.onupgradeneeded = () => { open.result.createObjectStore('s'); }; const db = await reqP(open); return [typeof db.addEventListener, typeof db.removeEventListener, typeof db.dispatchEvent].join('|'); })()", "undefined|undefined|undefined");
    await ev("3 PIN konstanta fase absen di konstruktor subclass", "(() => [typeof CustomEvent.CAPTURING_PHASE, typeof CustomEvent.AT_TARGET, typeof MouseEvent.BUBBLING_PHASE].join('|'))()", "undefined|undefined|undefined");
    await ev("4 PIN cancelBubble=false setter no-op", "(() => { const host = document.createElement('div'); const kid = document.createElement('span'); host.appendChild(kid); document.body.appendChild(host); let saw = 0; host.addEventListener('y', () => saw++); kid.addEventListener('y', (e) => { e.cancelBubble = true; e.cancelBubble = false; }); kid.dispatchEvent(new Event('y', { bubbles: true })); host.remove(); return String(saw); })()", "0");
    await ev("5 PIN returnValue=true setter no-op", "(() => { const ev = new Event('z', { cancelable: true }); ev.preventDefault(); ev.returnValue = true; return String(ev.defaultPrevented); })()", "true");
    await ev("6 konstanta fase di Event + instance mewarisi", "(() => { const e = new CustomEvent('c'); return [Event.CAPTURING_PHASE, Event.AT_TARGET, Event.BUBBLING_PHASE, e.CAPTURING_PHASE].join('|'); })()", "1|2|3|1");
} catch (e) {
  console.error(`[event-pins] ERROR ${e.message}`);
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
