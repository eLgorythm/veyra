// Gate M249 (Puppeteer BiDi client): emulateTimezone /
// emulateLocale / setUserAgent / setViewport surface that
// standard scripts actually send.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body><p>hi</p></body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m249p] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' });
  const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);

  await runCheck('1 emulateTimezone', async () => {
    await page.emulateTimezone('Asia/Jakarta');
    const off = await page.evaluate(() => new Date(2026, 0, 15, 12).getTimezoneOffset());
    await page.emulateTimezone(null);
    return { ok: off === -420, off };
  });
  await runCheck('2 emulateLocale', async () => {
    await page.emulateLocale('id-ID');
    const lang = await page.evaluate(() => navigator.language);
    await page.emulateLocale(null);
    return { ok: lang === 'id-ID', lang };
  });
  await runCheck('3 setUserAgent', async () => {
    await page.setUserAgent('PuppeteerGateUA/1.0');
    const ua = await page.evaluate(() => navigator.userAgent);
    return { ok: ua === 'PuppeteerGateUA/1.0', ua };
  });
  await runCheck('4 setViewport orientation+touch', async () => {
    await page.setViewport({ width: 400, height: 800, isLandscape: false, hasTouch: true });
    await sleep(300);
    const vals = await page.evaluate(() => [screen.orientation.type, navigator.maxTouchPoints, innerWidth].join('|'));
    return { ok: vals === 'portrait-primary|1|400', vals };
  });
} finally {
  try { await browser?.disconnect(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m249p] ${passed}/4 passed`);
process.exit(passed === 4 ? 0 : 1);
