// Gate: reload/assign/replace on about:blank (M174 A2 pin).
// Twin of playwright-location-aboutblank.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-03 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-location-aboutblank-bidi.mjs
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
  console.error(`[location-aboutblank] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);

    await page.goto('about:blank', { timeout: 30_000 });
    await sleep(400);
    record('1 about:blank url + evaluate', await page.evaluate(() => ({
      ok: location.href === 'about:blank' && typeof document.createElement === 'function',
      detail: location.href,
    })).catch((e) => ({ ok: false, detail: e.message })));
    await page.evaluate(() => { location.reload(); }).catch(() => {});
    await sleep(800);
    record('2 reload() on about:blank: no crash, url unchanged', await page.evaluate(() => ({
      ok: location.href === 'about:blank', detail: location.href,
    })).catch((e) => ({ ok: false, detail: e.message })));
    await page.evaluate((u) => { location.assign(u); }, origin + '/blank').catch(() => {});
    await sleep(1200);
    record('3 assign() from about:blank to http', await page.evaluate(() => ({
      ok: location.href.endsWith('/blank') && document.title === 'Blank', detail: location.href,
    })).catch((e) => ({ ok: false, detail: e.message })));
    await page.goto('about:blank', { timeout: 30_000 });
    await sleep(400);
    await page.evaluate((u) => { location.replace(u); }, origin + '/blank').catch(() => {});
    await sleep(1200);
    record('4 replace() from about:blank to http', await page.evaluate(() => ({
      ok: location.href.endsWith('/blank') && document.title === 'Blank', detail: location.href,
    })).catch((e) => ({ ok: false, detail: e.message })));

} catch (e) {
  console.error(`[location-aboutblank] ERROR ${e.message}`);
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
