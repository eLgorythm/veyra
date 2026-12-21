// Gate: dynamic loading img/script/link M211 (Playwright CDP).
// Twin: puppeteer-dyn-load-bidi.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
const srv = http.createServer((req, res) => {
  const routes = {
    '/dyn1.js': ['text/javascript', "window.__order.push('one');"],
    '/dyn2.js': ['text/javascript', "window.__order.push('two');"],
    '/dyn.css': ['text/css', '#x { color: rgb(255, 0, 0); }'],
  };
  if (req.url === '/img.png') { res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'no-store' }); res.end(PNG); return; }
  const r = routes[req.url];
  if (r) { res.writeHead(200, { 'content-type': r[0], 'cache-control': 'no-store' }); res.end(r[1]); return; }
  if (req.url === '/') { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end('<!doctype html><title>Gate</title><body><div id="x">x</div></body>'); return; }
  res.writeHead(404, { 'content-type': 'text/plain' }); res.end('nope');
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
  console.error(`[dyn-load] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(origin + '/');
  const ev = (expr) => page.evaluate(expr);

  await runCheck('1 dynamic script executes in order + load', async () => {
    const v = await ev(async () => {
      window.__order = [];
      const load = (src) => new Promise((res) => {
        const s = document.createElement('script');
        s.onload = () => res('load'); s.onerror = () => res('error');
        s.src = src; document.head.appendChild(s);
      });
      const a = load('/dyn1.js'); const b = load('/dyn2.js');
      const r = await Promise.race([Promise.all([a, b]), new Promise((r) => setTimeout(() => r(['timeout']), 4000))]);
      return window.__order.join(',') + '|' + r.join(',');
    });
    return { ok: v === 'one,two|load,load', v };
  });
  await runCheck('2 dynamic inline script executes', async () => {
    const v = await ev(async () => {
      const s = document.createElement('script');
      s.textContent = 'window.__inline = 42;';
      document.body.appendChild(s);
      await new Promise((r) => setTimeout(r, 500));
      return String(window.__inline);
    });
    return { ok: v === '42', v };
  });
  await runCheck('3 dynamic stylesheet applies + load', async () => {
    const v = await ev(async () => {
      const r = await new Promise((res) => {
        const l = document.createElement('link');
        l.rel = 'stylesheet'; l.href = '/dyn.css';
        l.onload = () => res('load'); l.onerror = () => res('error');
        document.head.appendChild(l);
        setTimeout(() => res('timeout'), 4000);
      });
      await new Promise((r2) => setTimeout(r2, 200));
      return r + '|' + getComputedStyle(document.getElementById('x')).getPropertyValue('color');
    });
    return { ok: v.startsWith('load|') && /255,\s*0,\s*0|red|#ff0000/i.test(v), v };
  });
  await runCheck('4 dynamic img loads + natural size', async () => {
    const v = await ev(async () => {
      const img = document.createElement('img');
      const r = await new Promise((res) => {
        img.onload = () => res('load'); img.onerror = () => res('error');
        img.src = '/img.png'; document.body.appendChild(img);
        setTimeout(() => res('timeout'), 4000);
      });
      return [r, img.complete, img.naturalWidth, img.naturalHeight].join('|');
    });
    return { ok: v === 'load|true|1|1', v };
  });
  await runCheck('5 img src change to 404 fires error', async () => {
    const v = await ev(async () => {
      const img = document.querySelector('img');
      const r = await new Promise((res) => {
        img.onload = () => res('load'); img.onerror = () => res('error');
        img.src = '/nope.png';
        setTimeout(() => res('timeout'), 4000);
      });
      return [r, img.complete, img.naturalWidth].join('|');
    });
    return { ok: v === 'error|true|0', v };
  });
  await runCheck('6 blob script executes', async () => {
    const v = await ev(async () => {
      const url = URL.createObjectURL(new Blob(['window.__blob = 7;'], { type: 'text/javascript' }));
      const r = await new Promise((res) => {
        const s = document.createElement('script');
        s.onload = () => res('load'); s.onerror = () => res('error');
        s.src = url; document.head.appendChild(s);
        setTimeout(() => res('timeout'), 4000);
      });
      return r + '|' + String(window.__blob);
    });
    return { ok: v === 'load|7', v };
  });
  await runCheck('7 blob img loads', async () => {
    const v = await ev(async () => {
      const bin = atob('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==');
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      const url = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
      const img = document.createElement('img');
      const r = await new Promise((res) => {
        img.onload = () => res('load'); img.onerror = () => res('error');
        img.src = url; document.body.appendChild(img);
        setTimeout(() => res('timeout'), 4000);
      });
      return [r, img.naturalWidth].join('|');
    });
    return { ok: v === 'load|1', v };
  });
  await runCheck('8 script/link 404 fire error', async () => {
    const v = await ev(async () => {
      const one = (make) => new Promise((res) => {
        const el = make();
        el.onload = () => res('load'); el.onerror = () => res('error');
        document.head.appendChild(el);
        setTimeout(() => res('timeout'), 4000);
      });
      const a = await one(() => { const s = document.createElement('script'); s.src = '/nope.js'; return s; });
      const b = await one(() => { const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/nope.css'; return l; });
      return a + '|' + b;
    });
    return { ok: v === 'error|error', v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) {
  console.error(`[dyn-load] ${e.message}`);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
process.exit(code);
