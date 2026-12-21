// Gate: CDP screencast M224 (Puppeteer CDP via page._client(); createCDPSession unsupported by engine target model). Twin: playwright-screencast.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><body style="margin:0"><div id=box style="width:200px;height:200px;background:#ff0000"></div></body>`);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const endpoint = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no endpoint: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const runCheck = async (name, fn) => {
  try { const r = await fn(); results.push({ name, ok: r?.ok === true });
    console.error(`[m224] ${r?.ok ? 'PASS' : 'FAIL'} ${name}${r?.ok ? '' : ': ' + JSON.stringify(r)}`); }
  catch (e) { results.push({ name, ok: false }); console.error(`[m224] FAIL ${name}: ${e?.message ?? e}`); }
};
const pngSize = (b64) => { const b = Buffer.from(b64, 'base64');
  return { magic: b.subarray(0, 8).toString('hex'), w: b.readUInt32BE(16), h: b.readUInt32BE(20), len: b.length }; };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let code = 0;

try {
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  const cdp = page._client();

  const frames = [];
  cdp.on('Page.screencastFrame', (f) => frames.push(f));
  const waitFrames = async (n, ms = 8000) => {
    const t0 = Date.now();
    while (frames.length < n && Date.now() - t0 < ms) await sleep(50);
    return frames.length >= n;
  };
  await page.goto(origin + '/');
  await runCheck('1 jpeg format rejected honestly', async () => {
    try { await cdp.send('Page.startScreencast', { format: 'jpeg' }); return { ok: false }; }
    catch (e) { return { ok: /only png/.test(String(e.message ?? e)) }; }
  });
  await runCheck('2 initial frame real png + metadata', async () => {
    await cdp.send('Page.startScreencast', { format: 'png' });
    if (!await waitFrames(1)) return { ok: false, n: frames.length };
    const f = frames[0], p = pngSize(f.data);
    return { ok: p.magic === '89504e470d0a1a0a' && p.w > 0 && f.metadata.deviceWidth > 0
      && typeof f.metadata.timestamp === 'number' && f.sessionId >= 1, p, m: f.metadata };
  });
  await runCheck('3 one frame in flight until ack', async () => {
    await page.evaluate(() => { document.getElementById('box').style.background = '#00ff00'; });
    await sleep(600);
    return { ok: frames.length === 1, n: frames.length };
  });
  await runCheck('4 ack releases changed frame', async () => {
    await cdp.send('Page.screencastFrameAck', { sessionId: frames[0].sessionId });
    if (!await waitFrames(2)) return { ok: false, n: frames.length };
    return { ok: frames[1].data !== frames[0].data && frames[1].sessionId > frames[0].sessionId };
  });
  await runCheck('5 unknown ack rejected', async () => {
    try { await cdp.send('Page.screencastFrameAck', { sessionId: 99999 }); return { ok: false }; }
    catch { return { ok: true }; }
  });
  await runCheck('6 no frame when unchanged', async () => {
    await cdp.send('Page.screencastFrameAck', { sessionId: frames[1].sessionId });
    await sleep(700);
    return { ok: frames.length === 2, n: frames.length };
  });
  await runCheck('7 maxWidth downscales frame', async () => {
    await cdp.send('Page.stopScreencast');
    frames.length = 0;
    await cdp.send('Page.startScreencast', { format: 'png', maxWidth: 100, maxHeight: 100 });
    if (!await waitFrames(1)) return { ok: false, n: 0 };
    const p = pngSize(frames[0].data);
    return { ok: p.w <= 100 && p.h <= 100, p };
  });
  await runCheck('8 stop ends stream', async () => {
    await cdp.send('Page.screencastFrameAck', { sessionId: frames[0].sessionId });
    await cdp.send('Page.stopScreencast');
    const n = frames.length;
    await page.evaluate(() => { document.getElementById('box').style.background = '#0000ff'; });
    await sleep(700);
    return { ok: frames.length === n, n: frames.length };
  });

} catch (e) { console.error('[m224] fatal', e); code = 1; }
const passed = results.filter((r) => r.ok).length;
console.log(JSON.stringify({ ok: passed === 8 && code === 0, passed, failed: results.filter(r=>!r.ok).map(r=>r.name) }));
proc.kill(); srv.close();
process.exit(passed === 8 && code === 0 ? 0 : 1);
