// Gate: IntersectionObserver Tier 2 + scroll events M210
// (Playwright CDP). Twin: puppeteer-io-scroll-bidi.mjs.
// Usage: node playwright-io-scroll.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><style>body{margin:0;height:4000px}</style><body>
    <div id="a" style="width:100px;height:100px"></div>
    <div id="b" style="width:100px;height:100px;margin-top:1400px"></div>
    <div id="d" style="width:100px;height:100px;margin-top:900px"></div>
    <div id="scroller" style="position:absolute;top:0;right:0;width:200px;height:100px;overflow:auto">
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
  console.error(`[io-scroll] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  await page.setViewportSize({ width: 800, height: 600 });
  await page.goto(origin + '/');
  const ev = (expr) => page.evaluate(expr);

  await runCheck('1 initial entry async (not in observe)', async () => {
    const v = await ev(async () => {
      window.__e1 = [];
      const o = new IntersectionObserver((es) => {
        for (const e of es) window.__e1.push(`${e.isIntersecting}:${e.intersectionRatio}:${e.target.id}`);
      });
      o.observe(document.getElementById('a'));
      o.observe(document.getElementById('b'));
      const sync = window.__e1.length;
      await new Promise((r) => setTimeout(r, 300));
      return sync + '|' + window.__e1.join('|');
    });
    return { ok: v === '0|true:1:a|false:0:b', v };
  });

  await runCheck('2 rootMargin expands root', async () => {
    const v = await ev(async () => {
      const seen = [];
      const o = new IntersectionObserver((es) => {
        for (const e of es) seen.push(`${e.isIntersecting}:${e.intersectionRatio}:${e.rootBounds.height}`);
      }, { rootMargin: '0px 0px 1000px 0px' });
      o.observe(document.getElementById('b'));
      await new Promise((r) => setTimeout(r, 300));
      return seen.join('|') + '@' + window.innerHeight;
    });
    const [got, ih] = v.split('@');
    return { ok: got === 'true:1:' + (Number(ih) + 1000), v };
  });

  await runCheck('3 root/rootMargin/thresholds props', async () => {
    const v = await ev(() => {
      const o = new IntersectionObserver(() => {}, { rootMargin: '10%', threshold: [0.5, 0.25] });
      const d = new IntersectionObserver(() => {});
      return [String(o.root), o.rootMargin, o.thresholds.join(','), Object.isFrozen(o.thresholds),
        d.rootMargin, d.thresholds.join(',')].join('|');
    });
    return { ok: v === 'null|10% 10% 10% 10%|0.25,0.5|true|0px 0px 0px 0px|0', v };
  });

  await runCheck('4 validation SyntaxError/RangeError', async () => {
    const v = await ev(() => {
      const names = [];
      for (const opts of [{ rootMargin: '10em' }, { rootMargin: '1px 2px 3px 4px 5px' },
                          { threshold: 1.5 }, { threshold: [0, -0.1] }]) {
        try { new IntersectionObserver(() => {}, opts); names.push('none'); }
        catch (e) { names.push(e.name); }
      }
      return names.join('|');
    });
    return { ok: v === 'SyntaxError|SyntaxError|RangeError|RangeError', v };
  });

  await runCheck('5 threshold crossings on scroll', async () => {
    const v = await ev(async () => {
      window.__e5 = [];
      const o = new IntersectionObserver((es) => {
        for (const e of es) window.__e5.push(e.intersectionRatio);
      }, { threshold: [0, 0.5, 1] });
      o.observe(document.getElementById('d'));
      await new Promise((r) => setTimeout(r, 300));
      window.scrollTo(0, 2550 - window.innerHeight); // #d y=2500 h=100: half visible
      await new Promise((r) => setTimeout(r, 300));
      window.scrollTo(0, 2650 - window.innerHeight); // fully visible
      await new Promise((r) => setTimeout(r, 300));
      return window.__e5.join(',');
    });
    return { ok: v === '0,0.5,1', v };
  });

  await runCheck('6 document/window scroll event', async () => {
    const v = await ev(async () => {
      window.scrollTo(0, 0);
      await new Promise((r) => setTimeout(r, 200));
      const seen = [];
      document.addEventListener('scroll', (e) => seen.push('doc:' + (e.target === document) + ':' + e.bubbles));
      window.addEventListener('scroll', (e) => seen.push('win:' + (e.target === document)));
      window.scrollTo(0, 300);
      const sync = seen.length;
      await new Promise((r) => setTimeout(r, 300));
      return sync + '|' + seen.join('|');
    });
    return { ok: v === '0|doc:true:true|win:true', v };
  });

  await runCheck('7 element scroll event (no bubble, capture sees)', async () => {
    const v = await ev(async () => {
      const seen = [];
      const sc = document.getElementById('scroller');
      sc.addEventListener('scroll', (e) => seen.push('el:' + e.target.id + ':' + e.bubbles));
      document.body.addEventListener('scroll', () => seen.push('body-bubble'));
      document.addEventListener('scroll', (e) => { if (e.target.id === 'scroller') seen.push('doc-capture'); }, true);
      sc.scrollTop = 200;
      await new Promise((r) => setTimeout(r, 300));
      return seen.join('|') + ':' + sc.scrollTop;
    });
    return { ok: v === 'doc-capture|el:scroller:false:200', v };
  });

  await runCheck('8 unobserve stops re-delivery', async () => {
    const v = await ev(async () => {
      window.scrollTo(0, 0);
      await new Promise((r) => setTimeout(r, 200));
      window.__e8 = [];
      const o = new IntersectionObserver((es) => {
        for (const e of es) window.__e8.push(e.intersectionRatio);
      });
      o.observe(document.getElementById('a'));
      await new Promise((r) => setTimeout(r, 300));
      o.unobserve(document.getElementById('a'));
      window.scrollTo(0, 1000);
      await new Promise((r) => setTimeout(r, 300));
      window.scrollTo(0, 0);
      await new Promise((r) => setTimeout(r, 300));
      return window.__e8.join(',');
    });
    return { ok: v === '1', v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, failed: results.filter((r) => !r.ok).map((r) => r.name) }));
  if (passed !== results.length) code = 1;
  await browser.close().catch(() => {});
} catch (e) {
  console.error(`[io-scroll] ${e.message}`);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
process.exit(code);
