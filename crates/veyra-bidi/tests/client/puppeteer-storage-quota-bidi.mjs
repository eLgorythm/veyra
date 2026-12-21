// Gate: storage quota (5 MiB) + origin partition + session scope.
// Twin of playwright-storage-quota.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-16 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-storage-quota-bidi.mjs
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
const fixture2 = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Other</title><body>OTHER</body>');
});
await new Promise((r) => fixture2.listen(0, '127.0.0.1', r));
const origin2 = `http://127.0.0.1:${fixture2.address().port}`;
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
  console.error(`[storage-quota] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 localStorage over 5MiB quota throws QuotaExceededError", await page.evaluate("(() => { try { \n      localStorage.clear();\n      let name = 'none';\n      try { localStorage.setItem('big', 'x'.repeat(6 * 1024 * 1024)); } catch (e) { name = e.name; }\n      const stored = localStorage.getItem('big');\n      localStorage.clear();\n      return { ok: name === 'QuotaExceededError' && stored === null, detail: name + ' stored=' + (stored && stored.length) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 under-quota write succeeds, cumulative quota enforced", await page.evaluate("(() => { try { \n      localStorage.clear();\n      localStorage.setItem('a', 'x'.repeat(3 * 1024 * 1024));\n      let name = 'none';\n      try { localStorage.setItem('b', 'y'.repeat(3 * 1024 * 1024)); } catch (e) { name = e.name; }\n      const aOk = (localStorage.getItem('a') || '').length === 3 * 1024 * 1024;\n      localStorage.clear();\n      return { ok: aOk && name === 'QuotaExceededError', detail: 'aOk=' + aOk + ' second=' + name }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 sessionStorage quota throws too", await page.evaluate("(() => { try { \n      sessionStorage.clear();\n      let name = 'none';\n      try { sessionStorage.setItem('big', 'x'.repeat(6 * 1024 * 1024)); } catch (e) { name = e.name; }\n      sessionStorage.clear();\n      return { ok: name === 'QuotaExceededError', detail: name }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 key/length/clear semantics", await page.evaluate("(() => { try { \n      localStorage.clear();\n      localStorage.setItem('k1', 'v1'); localStorage.setItem('k2', 'v2');\n      const keys = [localStorage.key(0), localStorage.key(1)].sort().join(',');\n      const len = localStorage.length;\n      localStorage.removeItem('k1');\n      const ok = keys === 'k1,k2' && len === 2 && localStorage.length === 1 && localStorage.getItem('k1') === null;\n      localStorage.clear();\n      return { ok, detail: keys + '|' + len }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    // 5 origin partition: other origin (different port) does not
    // see this origin's localStorage; sessionStorage is per-tab.
    await page.evaluate(() => { localStorage.setItem('part-k', 'part-v'); sessionStorage.setItem('sess-k', 'sess-v'); });
    await page.goto(origin2 + '/blank', { timeout: 30_000 });
    record('5 localStorage partitioned per origin', await page.evaluate(() => ({
      ok: localStorage.getItem('part-k') === null, detail: String(localStorage.getItem('part-k')),
    })).catch((e) => ({ ok: false, detail: e.message })));
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record('6 local+session storage survive same-tab navigation', await page.evaluate(() => ({
      ok: localStorage.getItem('part-k') === 'part-v' && sessionStorage.getItem('sess-k') === 'sess-v',
      detail: [localStorage.getItem('part-k'), sessionStorage.getItem('sess-k')].join('|'),
    })).catch((e) => ({ ok: false, detail: e.message })));
    await page.evaluate(() => { localStorage.clear(); sessionStorage.clear(); });

} catch (e) {
  console.error(`[storage-quota] ERROR ${e.message}`);
  code = 1;
} finally {
  if (browser) await Promise.race([browser.disconnect().catch(() => {}), sleep(5000)]);
  server.kill();
  fixture.close();
  fixture2.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
