// Gate M250 (Puppeteer BiDi client): setGeolocation /
// setOfflineMode / setJavaScriptEnabled surface that
// standard scripts actually send. Media features have no
// Puppeteer BiDi path (CDP-only emulateMediaFeatures), so
// the raw gate covers them; not claimed here.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  if (req.url === '/script') {
    res.end('<!doctype html><title>S</title><body><script>window.__ran=1</script></body>');
    return;
  }
  res.end('<!doctype html><title>Gate</title><body><p>hi</p></body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m250p] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
const sleep = ms => new Promise(r => setTimeout(r, ms));
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' });
  const page = await browser.newPage(); page.setDefaultTimeout(30000);
  await page.goto(origin + '/'); await sleep(300);

  await runCheck('1 setGeolocation', async () => {
    await page.setGeolocation({ latitude: -7.4, longitude: 109.2 });
    const got = await page.evaluate(() => new Promise(res => {
      navigator.geolocation.getCurrentPosition(
        p => res([p.coords.latitude, p.coords.longitude, p.coords.accuracy].join('|')),
        e => res('err:' + e.code));
      setTimeout(() => res('TIMEOUT'), 4000);
    }));
    // Puppeteer sends accuracy: 0 explicitly.
    return { ok: got === '-7.4|109.2|0', got };
  });
  await runCheck('2 setOfflineMode', async () => {
    await page.setOfflineMode(true);
    const off = await page.evaluate(() => navigator.onLine);
    await page.setOfflineMode(false);
    const on = await page.evaluate(() => navigator.onLine);
    return { ok: off === false && on === true, off, on };
  });
  await runCheck('3 setJavaScriptEnabled false', async () => {
    await page.setJavaScriptEnabled(false);
    await page.goto(origin + '/script'); await sleep(400);
    const ran = await page.evaluate(() => typeof window.__ran);
    await page.setJavaScriptEnabled(true);
    await page.goto(origin + '/script'); await sleep(400);
    const ranAfter = await page.evaluate(() => window.__ran);
    return { ok: ran === 'undefined' && ranAfter === 1, ran, ranAfter };
  });
} finally {
  try { await browser?.disconnect(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m250p] ${passed}/3 passed`);
process.exit(passed === 3 ? 0 : 1);
