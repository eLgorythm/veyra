// Gate: frameLocator click/fill (Playwright) + frame click/type (Puppeteer).
// Twin of playwright-framelocator.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-01 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-framelocator-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  if (url.pathname === '/child.html') {
    return res.end(`<!doctype html><title>Child</title><body>
      <button id=btn onclick="window.__clicks=(window.__clicks||0)+1">Hit</button>
      <input id=inp>
      <div id=out>idle</div>
    </body>`);
  }
  res.end(`<!doctype html><title>Main</title><body>
    <iframe id=f src="/child.html" width="400" height="200"></iframe>
  </body>`);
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
  console.error(`[framelocator] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);

    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(800);
    const frames = page.frames();
    const child = frames.find((fr) => fr.url().includes('/child.html'));
    record('1 page.frames() sees child', { ok: !!child, detail: frames.map((f) => f.url()).join(',') });
    try { await child.click('#btn'); } catch (e) {}
    await sleep(400);
    record('2 frame.click lands', await page.evaluate(() => {
      const w = document.getElementById('f').contentWindow;
      return { ok: w.__clicks === 1, detail: 'clicks=' + w.__clicks };
    }).catch((e) => ({ ok: false, detail: e.message })));
    try { await child.type('#inp', 'hello-frame'); } catch (e) {}
    await sleep(400);
    record('3 frame.type lands', await page.evaluate(() => {
      const v = document.getElementById('f').contentDocument.getElementById('inp').value;
      return { ok: v === 'hello-frame', detail: 'value=' + v };
    }).catch((e) => ({ ok: false, detail: e.message })));
    record('4 frame.evaluate works (baseline)', await child.evaluate(() => ({
      ok: document.title === 'Child', detail: document.title,
    })).catch((e) => ({ ok: false, detail: e.message })));

} catch (e) {
  console.error(`[framelocator] ERROR ${e.message}`);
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
