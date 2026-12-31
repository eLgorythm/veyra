// Gate M270 (BiDi): service worker disk tier 1 + freshness.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { mkdtempSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
let pageVersion = 1;
let swVersion = 1;
const PAGE = () => `<!doctype html><title>SW</title><body><h1 id=v>page-v${pageVersion}</h1></body>`;
const SW = () => `
self.addEventListener('install', e => { e.waitUntil((async () => {
  const c = await caches.open('v1');
  await c.put('/cached.txt', new Response('from-cache-v${swVersion}'));
})()); });
self.addEventListener('activate', e => { e.waitUntil(clients.claim()); });
self.addEventListener('fetch', e => {
  const u = new URL(e.request.url);
  if (u.pathname === '/api') { e.respondWith(new Response('sw-api-v${swVersion}', {headers:{'content-type':'text/plain'}})); }
  else if (u.pathname === '/cached.txt') { e.respondWith(caches.match('/cached.txt')); }
  else if (e.request.mode === 'navigate' && u.pathname === '/offline-page') {
    e.respondWith(fetch(e.request).catch(() => new Response('<!doctype html><title>off</title><h1 id=v>offline-fallback</h1>', {headers:{'content-type':'text/html'}})));
  }
});
self.addEventListener('message', e => {
  if (e.data === 'ping') {
    e.waitUntil((async () => {
      const all = await clients.matchAll(); for (const c of all) c.postMessage('pong:' + all.length);
      for (const c of all) c.postMessage('pong:' + all.length);
    })());
  }
  if (e.data === 'skip') self.skipWaiting();
});
`;
const srv = http.createServer((req, res) => {
  if (req.url === '/sw.js') {
    res.writeHead(200, { 'content-type': 'text/javascript', 'cache-control': 'max-age=3600' });
    res.end(SW());
  } else if (req.url === '/api') {
    res.writeHead(200, { 'content-type': 'text/plain' }); res.end('network-api');
  } else if (req.url === '/cached.txt') {
    res.writeHead(200, { 'content-type': 'text/plain' }); res.end('network-cached');
  } else {
    res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'max-age=3600' });
    res.end(PAGE());
  }
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const profile = mkdtempSync(join(tmpdir(), 'veyra-m270-'));

async function launch() {
  const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, VEYRA_PROFILE_DIR: profile } });
  let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
  const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' });
  const page = await browser.newPage(); page.setDefaultTimeout(60000);
  return { proc, browser, page, getErr: () => err };
}
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m270] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };

let { proc, browser, page, getErr } = await launch();
try {
  await page.goto(origin + '/');
  await new Promise(r => setTimeout(r, 300));
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 register + lifecycle + controller', async () => ev(async () => {
    const reg = await navigator.serviceWorker.register('/sw.js');
    const ready = await navigator.serviceWorker.ready;
    return {
      ok: reg.scope === location.origin + '/' && !!reg.active &&
        reg.active.state === 'activated' && ready.scope === reg.scope &&
        !!navigator.serviceWorker.controller,
      scope: reg.scope, state: reg.active?.state,
      controller: !!navigator.serviceWorker.controller,
    };
  }));
  await runCheck('2 fetch interception + caches', async () => ev(async () => {
    const api = await (await fetch('/api')).text();
    const cached = await (await fetch('/cached.txt')).text();
    const keys = await caches.keys();
    return { ok: api === 'sw-api-v1' && cached === 'from-cache-v1' && keys.includes('v1'), api, cached, keys };
  }));
  await runCheck('3 message + clients.matchAll', async () => {
    await ev(() => {
      window.__pong = null;
      navigator.serviceWorker.addEventListener('message', e => { window.__pong = e.data; });
      navigator.serviceWorker.controller.postMessage('ping');
    });
    await page.waitForFunction(() => window.__pong, { timeout: 10000 }).catch(() => {});
    const data = await ev(() => window.__pong);
    return { ok: String(data).startsWith('pong:'), data };
  });
  await runCheck('4 honest absent push/sync/preload/module', async () => ev(async () => {
    const reg = await navigator.serviceWorker.getRegistration();
    let moduleRejected = false;
    try { await navigator.serviceWorker.register('/sw.js', { type: 'module' }); }
    catch { moduleRejected = true; }
    return {
      ok: reg.pushManager === undefined && reg.sync === undefined &&
        reg.navigationPreload === undefined && moduleRejected,
      moduleRejected,
    };
  }));
  await runCheck('5 freshness: document revalidates despite max-age', async () => {
    pageVersion = 2;
    await page.goto(origin + '/');
    await new Promise(r => setTimeout(r, 300));
    const text = await ev(() => document.getElementById('v').textContent);
    return { ok: text === 'page-v2', text };
  });
  await runCheck('6 update check revalidates SW script', async () => {
    swVersion = 2;
    const r = await ev(async () => {
      const reg = await navigator.serviceWorker.getRegistration();
      await reg.update();
      return { waiting: !!reg.waiting, active: reg.active?.state };
    });
    return { ok: r.waiting === true, ...r };
  });
  await runCheck('7 skipWaiting activates update', async () => ev(async () => {
    const reg = await navigator.serviceWorker.getRegistration();
    reg.waiting?.postMessage('skip');
    await new Promise(r => setTimeout(r, 500));
    const api = await (await fetch('/api')).text();
    const reg2 = await navigator.serviceWorker.getRegistration();
    return { ok: api === 'sw-api-v2' && !reg2.waiting, api, waiting: !!reg2.waiting };
  }));

  // Restart process: registration + caches must persist.
  await browser.close().catch(() => {});
  proc.kill('SIGKILL');
  await new Promise(r => setTimeout(r, 500));
  ({ proc, browser, page, getErr } = await launch());
  await runCheck('8 persistence across process restart', async () => {
    const onDisk = existsSync(join(profile, 'service-workers.json')) &&
      existsSync(join(profile, 'caches.json'));
    await page.goto(origin + '/');
    await new Promise(r => setTimeout(r, 300));
    const r = await page.evaluate(async () => {
      const reg = await navigator.serviceWorker.getRegistration();
      const api = await (await fetch('/api')).text();
      const cached = await (await fetch('/cached.txt')).text();
      return { scope: reg?.scope, active: reg?.active?.state, api, cached };
    });
    return {
      ok: onDisk && r.active === 'activated' && r.api === 'sw-api-v2' &&
        r.cached === 'from-cache-v2',
      onDisk, ...r,
    };
  });
  await runCheck('9 unregister', async () => page.evaluate(async () => {
    const reg = await navigator.serviceWorker.getRegistration();
    const gone = await reg.unregister();
    const after = await navigator.serviceWorker.getRegistration();
    return { ok: gone === true && after === undefined, gone, after: String(after) };
  }));
} finally {
  await browser.close().catch(() => {});
  proc.kill('SIGKILL');
  srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m270] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 9 ? 0 : 1);
