// Gate: frameLocator click/fill (Playwright) + frame click/type (Puppeteer).
// Twin of puppeteer-framelocator-bidi.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-01 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node playwright-framelocator.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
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
const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let serverOut = ''; let serverErr = '';
server.stdout.on('data', (d) => { serverOut += d; });
server.stderr.on('data', (d) => { serverErr += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port in 10s: ${serverErr}`)), 10_000);
  const check = () => {
    const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50);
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
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  try {

    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(800);
    const fl = page.frameLocator('#f');
    // M184: frameLocator resolves into the child (DOM.Node
    // frameId + child layout geometry + input descend).
    record('1 frameLocator button visible', await fl.locator('#btn').isVisible()
      .then((v) => ({ ok: v === true, detail: String(v) }))
      .catch((e) => ({ ok: false, detail: e.message })));
    try { await fl.locator('#btn').click({ timeout: 5_000 }); } catch (e) {}
    await sleep(400);
    record('2 frameLocator click lands', await page.evaluate(() => {
      const w = document.getElementById('f').contentWindow;
      return { ok: w.__clicks === 1, detail: 'clicks=' + w.__clicks };
    }).catch((e) => ({ ok: false, detail: e.message })));
    try { await fl.locator('#inp').fill('hello-frame', { timeout: 5_000 }); } catch (e) {}
    await sleep(400);
    record('3 frameLocator fill lands', await page.evaluate(() => {
      const v = document.getElementById('f').contentDocument.getElementById('inp').value;
      return { ok: v === 'hello-frame', detail: 'value=' + v };
    }).catch((e) => ({ ok: false, detail: e.message })));
    const child = page.frames().find((fr) => fr.url().includes('/child.html'));
    record('4 page.frames() sees child (baseline)', { ok: !!child, detail: page.frames().map((f) => f.url()).join(',') });
    record('5 frame.evaluate works (baseline)', await child.evaluate(() => ({
      ok: document.title === 'Child', detail: document.title,
    })).catch((e) => ({ ok: false, detail: e.message })));
    record('6 frameLocator textContent resolves', await fl.locator('#out').textContent({ timeout: 5_000 })
      .then((t) => ({ ok: t === 'idle', detail: 'resolved: ' + t }))
      .catch((e) => ({ ok: false, detail: e.message.split('\n')[0] })));

  } finally { await browser.close(); }
} catch (e) {
  console.error(`[framelocator] ERROR ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();

}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
