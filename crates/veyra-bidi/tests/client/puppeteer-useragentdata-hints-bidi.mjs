// Gate: navigator.userAgentData high-entropy hints + deviation pins.
// Twin of playwright-useragentdata-hints.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-18 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-useragentdata-hints-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/ua-worker.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'no-store' });
    return res.end('self.onmessage = () => self.postMessage(JSON.stringify({ brands: navigator.userAgentData && navigator.userAgentData.brands, platform: navigator.userAgentData && navigator.userAgentData.platform }));');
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
  console.error(`[useragentdata-hints] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 low-entropy brands/mobile/platform", await page.evaluate("(() => { try { \n      const ua = navigator.userAgentData;\n      const ok = !!ua && Array.isArray(ua.brands) && ua.brands.length >= 1\n        && typeof ua.mobile === 'boolean' && typeof ua.platform === 'string' && ua.platform.length > 0;\n      return { ok, detail: JSON.stringify(ua && { brands: ua.brands, mobile: ua.mobile, platform: ua.platform }) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 getHighEntropyValues known hints", await page.evaluate("(async () => { try { \n      const v = await navigator.userAgentData.getHighEntropyValues(['platform', 'platformVersion', 'architecture', 'bitness', 'model', 'uaFullVersion', 'fullVersionList']);\n      const ok = v && typeof v === 'object' && 'platform' in v;\n      return { ok, detail: JSON.stringify(v) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 PIN deviation: formFactors/wow64 ignored", await page.evaluate("(async () => { try { \n      const v = await navigator.userAgentData.getHighEntropyValues(['formFactors', 'wow64']);\n      const ok = v && !('formFactors' in v) && !('wow64' in v);\n      return { ok, detail: JSON.stringify(v) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 PIN gap: userAgentData absent in worker", await page.evaluate("(async () => { try { \n      const w = new Worker('/ua-worker.js');\n      const p = new Promise((resolve) => { w.onmessage = (m) => resolve(m.data); setTimeout(() => resolve('timeout'), 8000); });\n      w.postMessage('go');\n      const data = await p;\n      w.terminate();\n      let parsed = null;\n      try { parsed = JSON.parse(data); } catch (e) {}\n      const ok = !!parsed && parsed.brands === undefined && parsed.platform === undefined\n        && !!navigator.userAgentData;\n      return { ok, detail: String(data) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[useragentdata-hints] ERROR ${e.message}`);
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
