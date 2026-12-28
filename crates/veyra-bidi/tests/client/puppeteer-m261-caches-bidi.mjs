// Gate M261 (Puppeteer BiDi): Cache Storage Tier 1.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  if (req.url === '/') { res.writeHead(200, { 'content-type': 'text/html' }); res.end('<!doctype html><title>Gate</title><body>x</body>'); }
  else if (req.url === '/missing.txt') { res.writeHead(404); res.end('nope'); }
  else { res.writeHead(200, { 'content-type': 'text/plain' }); res.end(req.url === '/data.txt' ? 'data-body' : 'body:' + req.url); }
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m261] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 open/put/match + storage match/keys/has', async () => ev(async () => {
    const c = await caches.open('v1');
    await c.put('/a.txt', new Response('hello', { headers: { 'content-type': 'text/plain' } }));
    const r = await c.match('/a.txt');
    const text = r && await r.text();
    const r2 = await caches.match('/a.txt');
    const keys = await caches.keys();
    return { ok: text === 'hello' && !!r2 && keys.join() === 'v1' && await caches.has('v1') && c instanceof Cache && caches instanceof CacheStorage, text, keys };
  }));
  await runCheck('2 add + addAll fetch real responses', async () => ev(async () => {
    const c = await caches.open('v1');
    await c.add('/data.txt');
    await c.addAll(['/b.txt', '/c.txt']);
    const t = await (await c.match('/data.txt')).text();
    const all = await c.matchAll();
    const reqs = await c.keys();
    return { ok: t === 'data-body' && all.length === 4 && reqs.length === 4 && reqs[0] instanceof Request, t, n: all.length };
  }));
  await runCheck('3 addAll atomic rollback on 404', async () => ev(async () => {
    const c = await caches.open('v2');
    let err = '';
    try { await c.addAll(['/ok.txt', '/missing.txt']); } catch (e) { err = e.name; }
    const keys = await c.keys();
    return { ok: err === 'TypeError' && keys.length === 0, err, n: keys.length };
  }));
  await runCheck('4 put TypeErrors non-GET/206/Vary:*', async () => ev(async () => {
    const c = await caches.open('v1');
    const errs = [];
    for (const [req, res] of [
      [new Request('/x', { method: 'POST' }), new Response('x')],
      ['/x', new Response('x', { status: 206 })],
      ['/x', new Response('x', { headers: { vary: '*' } })],
    ]) { try { await c.put(req, res); errs.push('none'); } catch (e) { errs.push(e.name); } }
    return { ok: errs.join() === 'TypeError,TypeError,TypeError', errs };
  }));
  await runCheck('5 ignoreSearch/ignoreMethod + delete', async () => ev(async () => {
    const c = await caches.open('v1');
    await c.put('/q.txt?a=1', new Response('q'));
    const miss = await c.match('/q.txt?a=2');
    const hit = await c.match('/q.txt?a=2', { ignoreSearch: true });
    const post = new Request('/q.txt?a=1', { method: 'POST' });
    const noMethod = await c.match(post);
    const yesMethod = await c.match(post, { ignoreMethod: true });
    const del = await c.delete('/q.txt', { ignoreSearch: true });
    return { ok: !miss && !!hit && !noMethod && !!yesMethod && del === true, del };
  }));
  await runCheck('6 Vary matching + ignoreVary', async () => ev(async () => {
    const c = await caches.open('v1');
    const reqEn = new Request('/lang.txt', { headers: { 'accept-language': 'en' } });
    await c.put(reqEn, new Response('en-body', { headers: { vary: 'Accept-Language' } }));
    const hit = await c.match(new Request('/lang.txt', { headers: { 'accept-language': 'en' } }));
    const miss = await c.match(new Request('/lang.txt', { headers: { 'accept-language': 'fr' } }));
    const ignored = await c.match(new Request('/lang.txt', { headers: { 'accept-language': 'fr' } }), { ignoreVary: true });
    return { ok: !!hit && !miss && !!ignored };
  }));
  await runCheck('7 illegal constructors + identity', async () => ev(async () => {
    let e1 = '', e2 = '';
    try { new Cache(); } catch (e) { e1 = e.name; }
    try { new CacheStorage(); } catch (e) { e2 = e.name; }
    const a = await caches.open('v1'); const b = await caches.open('v1');
    return { ok: e1 === 'TypeError' && e2 === 'TypeError' && caches === caches && a !== b, e1, e2 };
  }));
  await runCheck('8 storage delete + cacheName match', async () => ev(async () => {
    const named = await caches.match('/a.txt', { cacheName: 'v1' });
    const wrong = await caches.match('/a.txt', { cacheName: 'v2' });
    const del = await caches.delete('v2');
    const keys = await caches.keys();
    return { ok: !!named && !wrong && del === true && keys.join() === 'v1', keys };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m261] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
