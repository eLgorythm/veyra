// Gate: MutationObserver merge rule, takeRecords, transient, ordering.
// Twin of playwright-mutation-observer-merge.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-11 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-mutation-observer-merge-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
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
  console.error(`[mutation-observer-merge] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 PIN merge: two registrations same node, LAST wins (matrix said first)", await page.evaluate("(async () => { try { \n      const host = document.createElement('div'); document.body.appendChild(host);\n      const seen = [];\n      const mo = new MutationObserver((recs) => { for (const r of recs) seen.push(r.type + ':' + (r.attributeName || '')); });\n      mo.observe(host, { attributes: true, attributeFilter: ['data-a'] });\n      mo.observe(host, { attributes: true, attributeFilter: ['data-b'] });\n      host.setAttribute('data-a', '1');\n      host.setAttribute('data-b', '2');\n      await new Promise((r) => setTimeout(r, 300));\n      mo.disconnect(); host.remove();\n      const ok = seen.includes('attributes:data-b') && !seen.includes('attributes:data-a');\n      return { ok, detail: JSON.stringify(seen) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 takeRecords drains synchronously", await page.evaluate("(async () => { try { \n      const host = document.createElement('div'); document.body.appendChild(host);\n      const mo = new MutationObserver(() => {});\n      mo.observe(host, { childList: true });\n      host.appendChild(document.createElement('span'));\n      const recs = mo.takeRecords();\n      const again = mo.takeRecords();\n      mo.disconnect(); host.remove();\n      const ok = recs.length === 1 && recs[0].type === 'childList' && recs[0].addedNodes.length === 1 && again.length === 0;\n      return { ok, detail: [recs.length, again.length].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 transient observer: removed subtree still reports", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      const child = document.createElement('div');\n      host.appendChild(child); document.body.appendChild(host);\n      const seen = [];\n      const mo = new MutationObserver((recs) => { for (const r of recs) seen.push(r.type); });\n      mo.observe(host, { childList: true, subtree: true });\n      host.remove();\n      child.appendChild(document.createElement('span'));\n      await new Promise((r) => setTimeout(r, 300));\n      mo.disconnect();\n      const ok = seen.includes('childList');\n      return { ok, detail: JSON.stringify(seen) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 microtask delivery ordering vs Promise", await page.evaluate("(async () => { try { \n      const host = document.createElement('div'); document.body.appendChild(host);\n      const order = [];\n      const mo = new MutationObserver(() => order.push('mo'));\n      mo.observe(host, { childList: true });\n      host.appendChild(document.createElement('span'));\n      Promise.resolve().then(() => order.push('promise'));\n      order.push('sync');\n      await new Promise((r) => setTimeout(r, 300));\n      mo.disconnect(); host.remove();\n      const ok = order[0] === 'sync' && order.includes('mo') && order.includes('promise')\n        && order.indexOf('mo') < 3 && order.indexOf('promise') < 3;\n      return { ok, detail: JSON.stringify(order) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 characterData + oldValue", await page.evaluate("(async () => { try { \n      const host = document.createElement('div');\n      const t = document.createTextNode('before');\n      host.appendChild(t); document.body.appendChild(host);\n      const seen = [];\n      const mo = new MutationObserver((recs) => { for (const r of recs) seen.push(r.type + ':' + r.oldValue); });\n      mo.observe(host, { characterData: true, characterDataOldValue: true, subtree: true });\n      t.data = 'after';\n      await new Promise((r) => setTimeout(r, 300));\n      mo.disconnect(); host.remove();\n      const ok = seen.includes('characterData:before');\n      return { ok, detail: JSON.stringify(seen) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[mutation-observer-merge] ERROR ${e.message}`);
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
