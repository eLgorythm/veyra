// Gate M214 (Playwright CDP): popup + fileChooser + nested
// BigInt return, all frames. Twin: puppeteer-popup-filechooser-bidi.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  const html = (b) => { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end(b); };
  switch (req.url) {
    case '/': return html(`<!doctype html><body>
      <input type="file" id="f"><label id="lab" for="f">pick</label>
      <a id="blank" href="/popup.html" target="_blank">blank</a>
      <a id="named" href="/popup.html" target="win1">named</a>
      <iframe id="fr" src="/frame.html"></iframe>
      <script>window.__change='';document.getElementById('f').addEventListener('change',e=>{window.__change=e.target.files[0]?.name||'';});</script>
      </body>`);
    case '/frame.html': return html(`<!doctype html><body>
      <input type="file" id="ff">
      <a id="fblank" href="/popup.html" target="_blank">fb</a>
      <script>window.__fchange='';document.getElementById('ff').addEventListener('change',e=>{window.__fchange=e.target.files[0]?.name||'';});</script>
      </body>`);
    case '/popup.html': return html('<!doctype html><title>Popup</title><body>popup-body</body>');
    default: res.writeHead(404); res.end('nope');
  }
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const cdpPort = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no port: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[popup-filechooser] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  page.setDefaultTimeout(15_000);
  await page.goto(origin + '/');
  await page.waitForTimeout(600);

  await runCheck('1 filechooser main click+accept+change', async () => {
    const [chooser] = await Promise.all([
      page.waitForEvent('filechooser', { timeout: 8000 }),
      page.click('#f'),
    ]);
    await chooser.setFiles({ name: 'hello.txt', mimeType: 'text/plain', buffer: Buffer.from('hi') });
    await page.waitForTimeout(300);
    const v = await page.evaluate(() => window.__change + ':' + document.getElementById('f').files.length);
    return { ok: v === 'hello.txt:1', v };
  });
  await runCheck('2 filechooser iframe click+accept', async () => {
    const frame = page.frames().find((f) => f.url().endsWith('/frame.html'));
    if (!frame) return { ok: false, v: 'no frame' };
    const [chooser] = await Promise.all([
      page.waitForEvent('filechooser', { timeout: 8000 }),
      frame.click('#ff'),
    ]);
    await chooser.setFiles({ name: 'frame.txt', mimeType: 'text/plain', buffer: Buffer.from('x') });
    await page.waitForTimeout(300);
    const v = await frame.evaluate(() => window.__fchange);
    return { ok: v === 'frame.txt', v };
  });
  await runCheck('3 popup window.open main', async () => {
    const [popup] = await Promise.all([
      page.waitForEvent('popup', { timeout: 8000 }),
      page.evaluate(() => { window.open('/popup.html'); }),
    ]);
    await popup.waitForLoadState('load').catch(() => {});
    const v = popup.url();
    return { ok: v.endsWith('/popup.html'), v };
  });
  await runCheck('4 popup target=_blank click', async () => {
    const [popup] = await Promise.all([
      page.waitForEvent('popup', { timeout: 8000 }),
      page.click('#blank'),
    ]);
    const v = popup.url();
    return { ok: v.endsWith('/popup.html'), v };
  });
  await runCheck('5 popup from iframe', async () => {
    const frame = page.frames().find((f) => f.url().endsWith('/frame.html'));
    if (!frame) return { ok: false, v: 'no frame' };
    const [popup] = await Promise.all([
      page.waitForEvent('popup', { timeout: 8000 }),
      frame.click('#fblank'),
    ]);
    const v = popup.url();
    return { ok: v.endsWith('/popup.html'), v };
  });
  await runCheck('6 nested bigint evaluate return', async () => {
    const v = await page.evaluate(() => ({ n: 12345678901234567890n, a: [1n, 'x'] }));
    return { ok: v?.n === 12345678901234567890n && v?.a?.[0] === 1n, v: String(v?.n) };
  });
  await runCheck('7 top-level bigint evaluate', async () => {
    const v = await page.evaluate(() => 9007199254740993n);
    return { ok: v === 9007199254740993n, v: String(v) };
  });
  await runCheck('8 label click filechooser + named reuse no 2nd popup', async () => {
    const [chooser] = await Promise.all([
      page.waitForEvent('filechooser', { timeout: 8000 }),
      page.click('#lab'),
    ]);
    await chooser.setFiles({ name: 'label.txt', mimeType: 'text/plain', buffer: Buffer.from('y') });
    await page.waitForTimeout(300);
    const changed = await page.evaluate(() => window.__change);
    const [popup] = await Promise.all([
      page.waitForEvent('popup', { timeout: 8000 }),
      page.click('#named'),
    ]);
    let second = null;
    page.once('popup', (p) => { second = p; });
    await page.click('#named');
    await page.waitForTimeout(1200);
    return { ok: changed === 'label.txt' && popup.url().endsWith('/popup.html') && second === null, v: changed + ':' + (second ? 'second' : 'none') };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) { console.error(`[popup-filechooser] ${e.message}`); code = 1; }
finally { proc.kill(); srv.close(); }
process.exit(code);
