// Gate M212: Puppeteer 26.3 bump cases (BiDi).
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  const html = (body) => { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end(`<!doctype html><title>G</title><body>${body}</body>`); };
  if (req.url === '/') return html('<iframe id="f" src="/frame"></iframe><div id="x">x</div>');
  if (req.url === '/frame') return html('<button id="open" onclick="window.open(\'/popup\')">open</button><input id="file" type="file">');
  if (req.url === '/popup') return html('<div id="p">popup</div>');
  res.writeHead(404); res.end('nope');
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
const record = (name, ok, detail = '') => { results.push({ name, ok: !!ok }); console.error(`[pptr26] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`); };
const runCheck = async (name, fn) => { try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); } catch (e) { record(name, false, String(e?.message ?? e)); } };
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(origin + '/');
  await new Promise((r) => setTimeout(r, 800));

  await runCheck('1 bigint nested in plain object arg', async () => {
    const v = await page.evaluate((o) => typeof o.n + ':' + o.n.toString(), { n: 9007199254740993n });
    return { ok: v === 'bigint:9007199254740993', v };
  });
  await runCheck('2 bigint nested return', async () => {
    const v = await page.evaluate(() => ({ n: 12345678901234567890n }));
    // M214: nested bigint return round-trips.
    return { ok: v?.n === 12345678901234567890n, v: String(v?.n) };
  });
  await runCheck('3 sparse array holes as undefined arg', async () => {
    const sparse = [1, , 3];
    const v = await page.evaluate((a) => a.length + ':' + String(a[0]) + ':' + String(a[1]) + ':' + String(a[2]), sparse);
    return { ok: v === '3:1:undefined:3', v };
  });
  await runCheck('4 popup from iframe emits popup', async () => {
    const popupP = new Promise((res) => { page.once('popup', res); setTimeout(() => res(null), 6000); });
    const frame = page.frames().find((f) => f.url().endsWith('/frame'));
    if (!frame) return { ok: false, v: 'no frame ' + page.frames().map((f) => f.url()).join(',') };
    await frame.evaluate(() => document.getElementById('open').click());
    const popup = await popupP;
    // M214: popup from iframe emits popup.
    return { ok: popup !== null, v: popup ? popup.url() : 'null' };
  });
  await runCheck('5 waitForFileChooser in iframe', async () => {
    const frame = page.frames().find((f) => f.url().endsWith('/frame'));
    if (!frame) return { ok: false, v: 'no frame' };
    const chooserP = page.waitForFileChooser({ timeout: 6000 }).catch((e) => null);
    await frame.evaluate(() => document.getElementById('file').click());
    const chooser = await chooserP;
    // M214: waitForFileChooser in iframe resolves.
    return { ok: chooser !== null, v: chooser ? 'chooser' : 'null' };
  });
  await runCheck('6 evaluate basic still works', async () => {
    const v = await page.evaluate(() => 1 + 2);
    return { ok: v === 3, v };
  });
  await runCheck('7 click main frame', async () => {
    await page.evaluate(() => { window.__c = 0; document.getElementById('x').onclick = () => window.__c++; });
    await page.click('#x');
    const v = await page.evaluate(() => window.__c);
    return { ok: v === 1, v };
  });
  await runCheck('8 keyboard type', async () => {
    await page.evaluate(() => { const i = document.createElement('input'); i.id = 't'; document.body.appendChild(i); i.focus(); });
    await page.keyboard.type('aB');
    const v = await page.evaluate(() => document.getElementById('t').value);
    return { ok: v === 'aB', v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) { console.error(`[pptr26] ${e.message}`); code = 1; }
finally { proc.kill(); srv.close(); }
process.exit(code);
