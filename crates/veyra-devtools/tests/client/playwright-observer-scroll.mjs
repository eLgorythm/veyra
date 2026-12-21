// Gate: observer/scroll batch M216 (Playwright CDP).
// Twin: puppeteer-observer-scroll-bidi.mjs. Usage: node playwright-observer-scroll.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><style>body{margin:0;height:4000px}</style><body>
    <div id="box" style="width:200px;height:100px;overflow:auto">
      <div id="in" style="width:100px;height:50px"></div>
      <div style="height:100px"></div>
      <div id="belowIn" style="width:100px;height:50px"></div>
      <div style="height:300px"></div>
    </div>
    <div id="clip" style="width:200px;height:100px;overflow:hidden;margin-top:20px">
      <div style="height:50px"></div><div id="kid" style="width:100px;height:100px"></div>
    </div>
    <div id="scroller" style="width:200px;height:100px;overflow:auto">
      <div style="height:500px"></div>
    </div>
    </body>`);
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
    const m = out.match(/listening on 127\.0\.0\.1:(\d+)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[observer-scroll] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${endpoint}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage();
  page.setDefaultTimeout(30_000);
  await page.setViewportSize({ width: 800, height: 600 });
  await page.goto(origin + '/');
  const ev = (expr) => page.evaluate(expr);

  await runCheck('1 element root bounds + outside-root target', async () => {
    const v = await ev(async () => {
      const seen = [];
      const box = document.getElementById('box');
      const o = new IntersectionObserver((es) => {
        for (const e of es) seen.push(`${e.target.id}:${e.isIntersecting}:${e.intersectionRatio}:${e.rootBounds.width}x${e.rootBounds.height}`);
      }, { root: box });
      o.observe(document.getElementById('in'));
      o.observe(document.getElementById('belowIn'));
      await new Promise((r) => setTimeout(r, 300));
      return seen.join('|') + '@' + (o.root === box);
    });
    return { ok: v === 'in:true:1:200x100|belowIn:false:0:200x100@true', v };
  });

  await runCheck('2 rootMargin dilates element root', async () => {
    const v = await ev(async () => {
      const seen = [];
      const o = new IntersectionObserver((es) => {
        for (const e of es) seen.push(`${e.isIntersecting}:${e.intersectionRatio}:${e.rootBounds.height}`);
      }, { root: document.getElementById('box'), rootMargin: '0px 0px 100px 0px' });
      o.observe(document.getElementById('belowIn'));
      await new Promise((r) => setTimeout(r, 300));
      return seen.join('|');
    });
    return { ok: v === 'true:1:200', v };
  });

  await runCheck('3 takeRecords drains synchronously, no callback refire', async () => {
    const v = await ev(async () => {
      let calls = 0;
      const o = new IntersectionObserver(() => { calls += 1; });
      o.observe(document.getElementById('in'));
      const taken = o.takeRecords().map((e) => `${e.target.id}:${e.isIntersecting}`).join('|');
      const again = o.takeRecords().length;
      await new Promise((r) => setTimeout(r, 300));
      return `${taken}@${again}@${calls}`;
    });
    return { ok: v === 'in:true@0@0', v };
  });

  await runCheck('4 takeRecords after root scroll change', async () => {
    const v = await ev(async () => {
      const seen = [];
      const box = document.getElementById('box');
      const o = new IntersectionObserver((es) => {
        for (const e of es) seen.push(e.isIntersecting);
      }, { root: box });
      o.observe(document.getElementById('belowIn'));
      await new Promise((r) => setTimeout(r, 300));
      box.scrollTop = 100;
      const taken = o.takeRecords().map((e) => e.isIntersecting).join('|');
      await new Promise((r) => setTimeout(r, 300));
      box.scrollTop = 0;
      return `${seen.join(',')}@${taken}@${seen.length}`;
    });
    return { ok: v === 'false@true@1', v };
  });

  await runCheck('5 ancestor clipping shrinks ratio', async () => {
    const v = await ev(async () => {
      const seen = [];
      const o = new IntersectionObserver((es) => {
        for (const e of es) seen.push(`${e.intersectionRatio}:${e.intersectionRect.height}`);
      });
      o.observe(document.getElementById('kid'));
      await new Promise((r) => setTimeout(r, 300));
      return seen.join('|');
    });
    return { ok: v === '0.5:50', v };
  });

  await runCheck('6 document scrollend after scroll', async () => {
    const v = await ev(async () => {
      window.scrollTo(0, 0);
      await new Promise((r) => setTimeout(r, 200));
      const seen = [];
      document.addEventListener('scroll', () => seen.push('scroll'));
      document.addEventListener('scrollend', (e) => seen.push('scrollend:' + (e.target === document) + ':' + e.bubbles));
      window.scrollTo(0, 300);
      await new Promise((r) => setTimeout(r, 600));
      return seen.join('|');
    });
    return { ok: v === 'scroll|scrollend:true:true', v };
  });

  await runCheck('7 element scrollend once after continuous scroll', async () => {
    const v = await ev(async () => {
      window.scrollTo(0, 0);
      const seen = [];
      const sc = document.getElementById('scroller');
      sc.addEventListener('scroll', () => seen.push('scroll'));
      sc.onscrollend = (e) => seen.push('scrollend:' + e.target.id + ':' + e.bubbles);
      sc.scrollTop = 100;
      await new Promise((r) => setTimeout(r, 50));
      sc.scrollTop = 200;
      await new Promise((r) => setTimeout(r, 700));
      return seen.join('|');
    });
    const parts = v.split('|');
    return { ok: parts[parts.length - 1] === 'scrollend:scroller:false' &&
      parts.filter((p) => p.startsWith('scrollend')).length === 1 &&
      parts.filter((p) => p === 'scroll').length >= 1, v };
  });

  await runCheck('8 root validation + document root', async () => {
    const v = await ev(async () => {
      window.scrollTo(0, 0);
      await new Promise((r) => setTimeout(r, 200));
      let bad = 'none';
      try { new IntersectionObserver(() => {}, { root: 42 }); } catch (e) { bad = e.name; }
      const seen = [];
      const o = new IntersectionObserver((es) => {
        for (const e of es) seen.push(e.isIntersecting);
      }, { root: document });
      o.observe(document.getElementById('in'));
      await new Promise((r) => setTimeout(r, 300));
      return `${bad}@${o.root === document}@${seen.join(',')}`;
    });
    return { ok: v === 'TypeError@true@true', v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) {
  console.error(`[observer-scroll] ${e.message}`);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
process.exit(code);
