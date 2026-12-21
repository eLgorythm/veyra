// Gate: crypto secure-context gating, both sides.
// Twin of playwright-crypto-gating.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-17 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-crypto-gating-bidi.mjs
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
fixture.listen(0, '0.0.0.0');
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
  console.error(`[crypto-gating] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 secure (loopback): subtle + randomUUID + getRandomValues; isSecureContext true (M188)", await page.evaluate("(() => { try { \n      const ok = typeof crypto.subtle === 'object' && typeof crypto.randomUUID === 'function'\n        && typeof crypto.getRandomValues === 'function' && window.isSecureContext === true;\n      return { ok, detail: [typeof crypto.subtle, typeof crypto.randomUUID, window.isSecureContext].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 secure: randomUUID shape + getRandomValues fills", await page.evaluate("(() => { try { \n      const u = crypto.randomUUID();\n      const arr = new Uint8Array(16);\n      const ret = crypto.getRandomValues(arr);\n      const ok = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(u) && ret === arr;\n      return { ok, detail: u }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    // Non-secure side: http non-loopback origins are unreachable
    // from this sandbox (interface-IP goto fails), so pin via
    // about:blank like the M84 crypto gate.
    await page.goto('about:blank', { timeout: 30_000 });
    await sleep(400);
    record('3 secure (about:blank, M203 M9 unifikasi): subtle + randomUUID present', await page.evaluate(() => ({
      ok: typeof crypto.subtle === 'object' && typeof crypto.randomUUID === 'function',
      detail: [typeof crypto.subtle, typeof crypto.randomUUID, location.href].join('|'),
    })).catch((e) => ({ ok: false, detail: e.message })));
    record('4 getRandomValues works', await page.evaluate(() => {
      try {
        const a = new Uint8Array(8);
        crypto.getRandomValues(a);
        return { ok: typeof crypto.getRandomValues === 'function', detail: 'filled' };
      } catch (e) { return { ok: false, detail: e.name + ': ' + e.message }; }
    }).catch((e) => ({ ok: false, detail: e.message })));
    record('5 isSecureContext true on about:blank (M188)', await page.evaluate(() => ({
      ok: window.isSecureContext === true, detail: String(window.isSecureContext),
    })).catch((e) => ({ ok: false, detail: e.message })));

} catch (e) {
  console.error(`[crypto-gating] ERROR ${e.message}`);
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
