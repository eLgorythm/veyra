// Gate: frameLocator kedalaman (nesting/role/detach) (Playwright CDP).
// Twin of puppeteer-framelocator-depth-bidi.mjs (same checks; transport differs).
// Build 12 tes re-run 8 (El 2026-12-12), T8-02 in
// docs/TESTING_GAPS_PROPOSED_RERUN8.md. M190 flipped the nested
// click PIN to positive + added nested fill (check 2b).
// Usage: node playwright-framelocator-depth.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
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
  console.error(`[framelocator-depth] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  try {
    await page.goto(origin + '/', { timeout: 30_000 });
    await sleep(1000);
    const leaf = page.frameLocator('#mid').frameLocator('#leaf');
    record('1 nested frameLocator button visible', await leaf.locator('#btn').isVisible()
      .then((v) => ({ ok: v === true, detail: String(v) }))
      .catch((e) => ({ ok: false, detail: e.message.split('\n')[0] })));
    // M190: nested click mendarat (dulu PIN timeout — root
    // cause DOM.resolveNode membuang executionContextId, owner
    // element dibungkus di realm top). Setara BiDi leaf.click.
    let clickErr = '';
    try { await leaf.locator('#btn').click({ timeout: 5_000 }); } catch (e) { clickErr = e.message.split('\n')[0]; }
    await sleep(400);
    const clicks = await page.evaluate(() => document.getElementById('mid').contentDocument.getElementById('leaf').contentWindow.__clicks).catch(() => 'eval-err');
    record('2 nested frameLocator click mendarat', { ok: clickErr === '' && clicks === 1, detail: 'err=' + clickErr + ' clicks=' + clicks });
    // M190: nested fill — jalur hit-target yang sama; setara
    // BiDi leaf.type check 3.
    let fillErr = '';
    try { await leaf.locator('#inp').fill('nested', { timeout: 5_000 }); } catch (e) { fillErr = e.message.split('\n')[0]; }
    await sleep(400);
    const inpVal = await page.evaluate(() => document.getElementById('mid').contentDocument.getElementById('leaf').contentDocument.getElementById('inp').value).catch(() => 'eval-err');
    record('2b nested frameLocator fill mendarat', { ok: fillErr === '' && inpVal === 'nested', detail: 'err=' + fillErr + ' val=' + inpVal });
    record('3 getByRole button di leaf count 1', await leaf.getByRole('button', { name: 'LeafHit' }).count()
      .then((n) => ({ ok: n === 1, detail: String(n) }))
      .catch((e) => ({ ok: false, detail: e.message.split('\n')[0] })));
    record('4 locator count di leaf = 3', await leaf.locator('.item').count()
      .then((n) => ({ ok: n === 3, detail: String(n) }))
      .catch((e) => ({ ok: false, detail: e.message.split('\n')[0] })));
    const first = await leaf.locator('.item').first().textContent().catch((e) => 'ERR');
    const nth = await leaf.locator('.item').nth(1).textContent().catch((e) => 'ERR');
    record('5 first/nth textContent di leaf', { ok: first === 'one' && nth === 'two', detail: first + '|' + nth });
    await page.evaluate(() => { window.__mid = document.getElementById('mid'); window.__mid.remove(); });
    await sleep(600);
    const detCount = await leaf.locator('#btn').count().catch(() => -1);
    const detVisible = await leaf.locator('#btn').isVisible().catch(() => 'err');
    record('6 frame detach: locator lama count 0 + tidak visible', { ok: detCount === 0 && detVisible === false, detail: detCount + '|' + detVisible });
    await page.evaluate(() => document.body.appendChild(window.__mid));
    await sleep(1200);
    record('7 frame re-add: locator resolve ulang visible', await leaf.locator('#btn').isVisible()
      .then((v) => ({ ok: v === true, detail: String(v) }))
      .catch((e) => ({ ok: false, detail: e.message.split('\n')[0] })));
    const leafFrame = page.frames().find((fr) => fr.url().includes('/leaf.html'));
    record('8 leaf frame.evaluate baseline', leafFrame ? await leafFrame.evaluate(() => ({ ok: document.title === 'Leaf', detail: document.title })).catch((e) => ({ ok: false, detail: e.message })) : { ok: false, detail: 'no leaf frame' });
  } finally { await browser.close(); }
} catch (e) {
  console.error(`[framelocator-depth] ERROR ${e.message}`);
  code = 1;
} finally {
  server.kill();
  fixture.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
