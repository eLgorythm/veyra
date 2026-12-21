// Gate: frameLocator kedalaman (nesting/role/detach) (Puppeteer BiDi).
// Twin of playwright-framelocator-depth.mjs (same checks; transport differs).
// Build 12 tes re-run 8 (El 2026-12-12), T8-02 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. PIN checks assert the
// documented deviation as-is, labeled explicitly.
// Usage: node puppeteer-framelocator-depth-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  if (url.pathname === '/leaf.html') {
    return res.end(`<!doctype html><title>Leaf</title><body>
      <button id=btn onclick="window.__clicks=(window.__clicks||0)+1">LeafHit</button>
      <input id=inp>
      <div class=item>one</div><div class=item>two</div><div class=item>three</div>
    </body>`);
  }
  if (url.pathname === '/mid.html') {
    return res.end(`<!doctype html><title>Mid</title><body>
      <iframe id=leaf src="/leaf.html" width="300" height="150"></iframe>
    </body>`);
  }
  res.end(`<!doctype html><title>Main</title><body>
    <iframe id=mid src="/mid.html" width="400" height="250"></iframe>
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
  console.error(`[framelocator-depth] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(1000);
    const leaf = page.frames().find((fr) => fr.url().includes('/leaf.html'));
    record('1 frames bersarang terlihat (main+mid+leaf)', { ok: !!leaf && page.frames().length === 3, detail: page.frames().map((f) => f.url()).join(',') });
    try { await leaf.click('#btn'); } catch (e) {}
    await sleep(400);
    record('2 leaf frame.click mendarat (beda CDP nested pin)', await leaf.evaluate(() => ({ ok: window.__clicks === 1, detail: 'clicks=' + window.__clicks })).catch((e) => ({ ok: false, detail: e.message })));
    try { await leaf.type('#inp', 'nested'); } catch (e) {}
    await sleep(400);
    record('3 leaf frame.type mendarat', await leaf.evaluate(() => ({ ok: document.getElementById('inp').value === 'nested', detail: document.getElementById('inp').value })).catch((e) => ({ ok: false, detail: e.message })));
    record('4 leaf $$ items = 3', await leaf.$$('.item').then((a) => ({ ok: a.length === 3, detail: String(a.length) })).catch((e) => ({ ok: false, detail: e.message.split('\n')[0] })));
    await page.evaluate(() => { window.__mid = document.getElementById('mid'); window.__mid.remove(); });
    await sleep(600);
    record('5 frame detach: frames tinggal main', { ok: page.frames().length === 1, detail: page.frames().map((f) => f.url()).join(',') });
    await page.evaluate(() => document.body.appendChild(window.__mid));
    await sleep(1200);
    const leaf2 = page.frames().find((fr) => fr.url().includes('/leaf.html'));
    record('6 frame re-add: leaf resolve ulang + evaluate', leaf2 ? await leaf2.evaluate(() => ({ ok: document.title === 'Leaf', detail: document.title })).catch((e) => ({ ok: false, detail: e.message })) : { ok: false, detail: 'no leaf frame after re-add' });
} catch (e) {
  console.error(`[framelocator-depth] ERROR ${e.message}`);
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
