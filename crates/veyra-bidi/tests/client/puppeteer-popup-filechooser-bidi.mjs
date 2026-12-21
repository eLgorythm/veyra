// Gate M214 (Puppeteer BiDi): popup + fileChooser + nested
// BigInt return, all frames. Twin: playwright-popup-filechooser.mjs.
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const tmpFile = path.join(os.tmpdir(), 'veyra-m214-upload.txt');
fs.writeFileSync(tmpFile, 'hello m214');
const srv = http.createServer((req, res) => {
  const html = (b) => { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end(b); };
  switch (req.url) {
    case '/': return html(`<!doctype html><body>
      <input type="file" id="f"><label id="lab" for="f">pick</label>
      <a id="blank" href="/popup.html" target="_blank">blank</a>
      <iframe id="fr" src="/frame.html"></iframe>
      <script>window.__change='';document.getElementById('f').addEventListener('change',e=>{window.__change=e.target.files[0]?.name||'';});</script>
      </body>`);
    case '/frame.html': return html(`<!doctype html><body>
      <input type="file" id="ff">
      <button id="fopen" onclick="window.open('/popup.html')">open</button>
      <script>window.__fchange='';document.getElementById('ff').addEventListener('change',e=>{window.__fchange=e.target.files[0]?.name||'';});</script>
      </body>`);
    case '/popup.html': return html('<!doctype html><title>Popup</title><body>popup-body</body>');
    default: res.writeHead(404); res.end('nope');
  }
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => { results.push({ name, ok: !!ok }); console.error(`[popup-filechooser-bidi] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
const runCheck = async (name, fn) => { try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); } catch (e) { record(name, false, String(e?.message ?? e)); } };
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(15_000);
  await page.goto(origin + '/');
  await new Promise((r) => setTimeout(r, 800));

  await runCheck('1 waitForFileChooser main accept', async () => {
    const [chooser] = await Promise.all([
      page.waitForFileChooser({ timeout: 8000 }),
      page.click('#f'),
    ]);
    await chooser.accept([tmpFile]);
    await new Promise((r) => setTimeout(r, 300));
    const v = await page.evaluate(() => window.__change);
    return { ok: v === 'veyra-m214-upload.txt', v };
  });
  await runCheck('2 waitForFileChooser iframe accept', async () => {
    const frame = page.frames().find((f) => f.url().endsWith('/frame.html'));
    if (!frame) return { ok: false, v: 'no frame' };
    const [chooser] = await Promise.all([
      page.waitForFileChooser({ timeout: 8000 }),
      frame.click('#ff'),
    ]);
    await chooser.accept([tmpFile]);
    await new Promise((r) => setTimeout(r, 300));
    const v = await frame.evaluate(() => window.__fchange);
    return { ok: v === 'veyra-m214-upload.txt', v };
  });
  await runCheck('3 popup event window.open main', async () => {
    const popupP = new Promise((res) => { page.once('popup', res); setTimeout(() => res(null), 8000); });
    await page.evaluate(() => { window.open('/popup.html'); });
    const popup = await popupP;
    return { ok: !!popup && popup.url().endsWith('/popup.html'), v: popup ? popup.url() : 'null' };
  });
  await runCheck('4 targetcreated target=_blank', async () => {
    const targetP = new Promise((res) => { browser.once('targetcreated', res); setTimeout(() => res(null), 8000); });
    await page.click('#blank');
    const target = await targetP;
    return { ok: !!target && target.url().endsWith('/popup.html'), v: target ? target.url() : 'null' };
  });
  await runCheck('5 popup from iframe opener frame', async () => {
    const frame = page.frames().find((f) => f.url().endsWith('/frame.html'));
    if (!frame) return { ok: false, v: 'no frame' };
    const popupP = new Promise((res) => { page.once('popup', res); setTimeout(() => res(null), 8000); });
    await frame.click('#fopen');
    const popup = await popupP;
    return { ok: !!popup && popup.url().endsWith('/popup.html'), v: popup ? popup.url() : 'null' };
  });
  await runCheck('6 nested bigint evaluate return', async () => {
    const v = await page.evaluate(() => ({ n: 12345678901234567890n, a: [1n, 'x'] }));
    return { ok: v?.n === 12345678901234567890n && v?.a?.[0] === 1n, v: String(v?.n) };
  });
  await runCheck('7 top-level bigint evaluate', async () => {
    const v = await page.evaluate(() => 9007199254740993n);
    return { ok: v === 9007199254740993n, v: String(v) };
  });
  await runCheck('8 label click filechooser', async () => {
    const [chooser] = await Promise.all([
      page.waitForFileChooser({ timeout: 8000 }),
      page.click('#lab'),
    ]);
    await chooser.accept([tmpFile]);
    await new Promise((r) => setTimeout(r, 300));
    const v = await page.evaluate(() => window.__change);
    return { ok: v === 'veyra-m214-upload.txt', v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) { console.error(`[popup-filechooser-bidi] ${e.message}`); code = 1; }
finally { proc.kill(); srv.close(); }
process.exit(code);
