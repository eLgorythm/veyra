// Gate: bfcache eligibility deviation pins (no-store/unload/websocket).
// Twin of playwright-bfcache-eligibility.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-08 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-bfcache-eligibility-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const { WebSocketServer } = await import('ws');
const wss = new WebSocketServer({ port: 0 });
await new Promise((r) => wss.on('listening', r));
const wsPort = wss.address().port;
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const p = url.pathname;
  const page = (title, extra) => `<!doctype html><title>${title}</title><body>${title}<script>window.__marker = '${title}'; ${extra || ''}</script></body>`;
  if (p === '/nostore') {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
    return res.end(page('NoStore'));
  }
  if (p === '/unload') {
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(page('Unload', "window.addEventListener('unload', () => {});"));
  }
  if (p === '/ws') {
    res.writeHead(200, { 'content-type': 'text/html' });
    return res.end(page('WsPage', `window.__ws = new WebSocket('ws://127.0.0.1:${wsPort}/');`));
  }
  res.writeHead(200, { 'content-type': 'text/html' });
  res.end(page('Other'));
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
  console.error(`[bfcache-eligibility] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);

    const probe = async (path, marker) => {
      await page.goto(origin + path, { timeout: 30_000 });
      await sleep(500);
      await page.evaluate(() => { window.__state = 'alive'; });
      await page.goto(origin + '/other', { timeout: 30_000 });
      await sleep(500);
      await page.goBack({ timeout: 15_000 }).catch(() => null);
      await sleep(800);
      return page.evaluate((m) => ({
        ok: window.__marker === m && window.__state === 'alive',
        detail: 'marker=' + window.__marker + ' state=' + window.__state + ' url=' + location.href,
      }), marker).catch((e) => ({ ok: false, detail: e.message }));
    };
    // PIN deviation (spec: not bfcache-eligible, must reload fresh
    // and lose __state): all three are parked + restored today.
    record('1 PIN deviation: Cache-Control no-store page restored from bfcache', await probe('/nostore', 'NoStore'));
    record('2 PIN deviation: unload-handler page restored from bfcache', await probe('/unload', 'Unload'));
    record('3 PIN deviation: open-WebSocket page restored from bfcache', await probe('/ws', 'WsPage'));

} catch (e) {
  console.error(`[bfcache-eligibility] ERROR ${e.message}`);
  code = 1;
} finally {
  if (browser) await Promise.race([browser.disconnect().catch(() => {}), sleep(5000)]);
  server.kill();
  fixture.close();
  wss.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
