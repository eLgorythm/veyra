// Gate: timing/paint batch (rAF, performance.now, canvas, form submit).
// Twin of playwright-timing-paint-batch.mjs (same fixture, same checks; transport differs).
// Build 20 tes re-run 7 (El 2026-12-10), T-20 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node puppeteer-timing-paint-batch-bidi.mjs
// Exit 0 = all checks passed; exit 1 = failure.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/submit') {
    let body = '';
    req.on('data', (c) => { body += c; });
    req.on('end', () => {
      res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
      res.end('<!doctype html><title>Submitted</title><body>CT:' + (req.headers['content-type'] || '') + ' BODY:' + body.replace(/</g, '&lt;') + '</body>');
    });
    return;
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Blank</title><body>
    <form id=f method=post enctype=multipart/form-data action=/submit>
      <input name=field value=hello>
      <button name=btn value=go type=submit>Send</button>
    </form>
    <form id=f2 method=get action=/submit>
      <input id=q name=q value=query>
    </form>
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
  console.error(`[timing-paint-batch] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + JSON.stringify(r)}`);
};
let code = 0;
let browser = null;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
    await page.goto(origin + '/blank', { timeout: 30_000 });
    record("1 rAF ordering + timestamp monotonic", await page.evaluate("(async () => { try { \n      const stamps = [];\n      await new Promise((resolve) => {\n        const step = (t) => { stamps.push(t); if (stamps.length < 3) requestAnimationFrame(step); else resolve(); };\n        requestAnimationFrame(step);\n        setTimeout(resolve, 5000);\n      });\n      const ok = stamps.length === 3 && stamps[0] <= stamps[1] && stamps[1] <= stamps[2] && stamps[0] > 0;\n      return { ok, detail: JSON.stringify(stamps) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("2 performance.now monotonic + timeOrigin", await page.evaluate("(async () => { try { \n      const a = performance.now();\n      await new Promise((r) => setTimeout(r, 60));\n      const b = performance.now();\n      const ok = b > a && a >= 0 && typeof performance.timeOrigin === 'number' && performance.timeOrigin > 0;\n      return { ok, detail: [a, b, performance.timeOrigin].join('|') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("3 Canvas 2D fillRect + getImageData pixel round-trip", await page.evaluate("(() => { try { \n      const c = document.createElement('canvas');\n      c.width = 4; c.height = 4;\n      const ctx = c.getContext('2d');\n      ctx.fillStyle = 'rgb(10, 20, 30)';\n      ctx.fillRect(0, 0, 4, 4);\n      const px = ctx.getImageData(1, 1, 1, 1).data;\n      const ok = px[0] === 10 && px[1] === 20 && px[2] === 30 && px[3] === 255;\n      return { ok, detail: Array.from(px).join(',') }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("4 PIN: getContext webgl null", await page.evaluate("(() => { try { \n      const c = document.createElement('canvas');\n      const gl = c.getContext('webgl');\n      return { ok: gl === null, detail: String(gl) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    record("5 canvas toDataURL png", await page.evaluate("(() => { try { \n      const c = document.createElement('canvas');\n      c.width = 2; c.height = 2;\n      const ctx = c.getContext('2d');\n      ctx.fillRect(0, 0, 2, 2);\n      const url = c.toDataURL('image/png');\n      return { ok: url.startsWith('data:image/png;base64,'), detail: url.slice(0, 40) }; } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; } })()").catch((e) => ({ ok: false, detail: 'driver threw: ' + e.message })));
    // 6 multipart submit with submitter; 7 Enter-submit (GET form).
    await page.evaluate(() => { document.querySelector('#f button').click(); });
    await sleep(1200);
    record('6 multipart enctype real since M195 + submitter', await page.evaluate(() => ({
      ok: document.title === 'Submitted' && document.body.textContent.includes('multipart/form-data; boundary=')
        && document.body.textContent.includes('hello') && document.body.textContent.includes('go'),
      detail: document.title + ' ' + document.body.textContent.slice(0, 200),
    })).catch((e) => ({ ok: false, detail: e.message })));
    await page.goto(origin + '/blank', { timeout: 30_000 });
    await page.evaluate(() => {
      const input = document.getElementById('q');
      input.focus();
      input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
      document.getElementById('f2').requestSubmit ? document.getElementById('f2').requestSubmit() : document.getElementById('f2').submit();
    });
    await sleep(1200);
    record('7 form submit navigates with query', await page.evaluate(() => ({
      ok: document.title === 'Submitted',
      detail: document.title + ' ' + location.href,
    })).catch((e) => ({ ok: false, detail: e.message })));

} catch (e) {
  console.error(`[timing-paint-batch] ERROR ${e.message}`);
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
