// Gate: location.hash percent-encoding (M174 A1). Settled value is
// spec-correct; the deviation is the ASYNC setter (immediate read
// returns the old hash; spec: synchronous). encode_fragment
// over-encoding shows only in the transient pending URL.
// Twin of playwright-location-fragment-encode.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-04 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-location-fragment-encode-bidi.mjs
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
  console.error(`[location-fragment-encode] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 PIN deviation: hash setter async, immediate read is old value", await page.evaluate("(async () => { try { \n      location.hash = 'first';\n      await new Promise((r) => setTimeout(r, 400));\n      location.hash = 'second';\n      const imm = location.hash;\n      await new Promise((r) => setTimeout(r, 400));\n      const ok = imm === '#first' && location.hash === '#second';\n      return { ok, detail: 'imm=' + imm + ' later=' + location.hash }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 spec: # stays literal after settle (#a#b)", await page.evaluate("(async () => { try { \n      location.hash = 'a#b';\n      await new Promise((r) => setTimeout(r, 400));\n      const ok = location.hash === '#a#b' && location.href.endsWith('#a#b');\n      return { ok, detail: 'hash=' + location.hash }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 spec: brackets/brace/pipe/backslash/caret literal after settle", await page.evaluate("(async () => { try { \n      location.hash = 'x[y]z{w}v|u\\\\t^s';\n      await new Promise((r) => setTimeout(r, 400));\n      const ok = location.hash === '#x[y]z{w}v|u\\\\t^s';\n      return { ok, detail: 'hash=' + location.hash }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 spec set encoded: space, quote, angle, backtick", await page.evaluate("(async () => { try { \n      location.hash = 'a b\"c<d>e`f';\n      await new Promise((r) => setTimeout(r, 400));\n      const ok = location.hash === '#a%20b%22c%3Cd%3Ee%60f';\n      return { ok, detail: 'hash=' + location.hash }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 encoded form preserved", await page.evaluate("(async () => { try { \n      location.hash = '%41%42';\n      await new Promise((r) => setTimeout(r, 400));\n      const ok = location.hash === '#%41%42';\n      return { ok, detail: 'hash=' + location.hash }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
} catch (e) {
  console.error(`[location-fragment-encode] ERROR ${e.message}`);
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
