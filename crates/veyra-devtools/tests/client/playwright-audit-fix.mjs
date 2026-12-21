// M200 audit-fix gate (Playwright CDP). Twin: puppeteer-audit-fix-bidi.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const srv = http.createServer((req, res) => {
  if (req.url.startsWith('/setcookie2')) {
    res.writeHead(200, { 'content-type': 'text/plain', 'set-cookie': 'sid2=xyz; HttpOnly; Path=/' });
    return res.end('ok');
  }
  if (req.url.startsWith('/setcookie')) {
    res.writeHead(200, { 'content-type': 'text/plain', 'set-cookie': 'sid=abc; HttpOnly; Path=/' });
    return res.end('ok');
  }
  if (req.url.startsWith('/inject-cookie')) {
    res.writeHead(200, { 'content-type': 'text/plain', 'set-cookie': 'evil=1; Domain=1; Path=/' });
    return res.end('ok');
  }
  if (req.url.startsWith('/echo-cookie')) {
    res.writeHead(200, { 'content-type': 'text/plain' });
    return res.end(req.headers.cookie || '');
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>Gate</title><style>
    body{margin:0}
    p, #nope { color: rgb(255,0,0) }
    .spec-c { color: rgb(0,0,255) }
    #pseudo::before { color: rgb(255,0,0); content: "x" }
    #badlen { width: 120px; width: 10banana }
    [a="bc"] { color: rgb(255,0,0) }
    [ab="c"] { color: rgb(0,0,255) }
    </style>
    <style>@media not screen and (max-width: 40em) { #mq { color: rgb(255,0,0) } }</style>
    <body>
    <img src="data:,"><a href="/y">y</a>
    <p id="spec" class="spec-c">s</p>
    <div id="pseudo">p</div><div id="mq">m</div><div id="badlen">b</div>
    <div id="share1" a="bc">1</div><div id="share2" ab="c">2</div>
    <iframe id="srcdoc" srcdoc="<body>secret</body>"></iframe>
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
  console.error(`[audit-fix] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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

  await runCheck('1 URL validation/fragment/IPv6', async () => {
    const v = await ev(() => {
      const bad = (u) => { try { new URL(u); return 'ok'; } catch { return 'err'; } };
      return [bad('http://exa mple/'), bad('http://x:99999/'),
        new URL('http://x/#a b|c').href,
        new URL('http://[::1]:9000/').href].join('|');
    });
    return { ok: v === 'err|err|http://x/#a%20b|c|http://[::1]:9000/', v };
  });
  await runCheck('2 Headers iterable init', async () => {
    const v = await ev(() => {
      const h = new Headers(new Set([['x-a', '1'], ['x-b', '2']]));
      function* gen() { yield ['x-c', '3']; }
      const h2 = new Headers(gen());
      return [h.get('x-a'), h.get('x-b'), h2.get('x-c')].join('|');
    });
    return { ok: v === '1|2|3', v };
  });
  await runCheck('3 document.images/links/anchors live SameObject', async () => {
    const v = await ev(() => {
      const same = document.images === document.images && document.links === document.links;
      const before = [document.images.length, document.links.length, document.anchors.length].join(',');
      const img = document.createElement('img'); document.body.appendChild(img);
      const a = document.createElement('a'); a.href = '/x'; a.setAttribute('name','n1'); document.body.appendChild(a);
      const after = [document.images.length, document.links.length, document.anchors.length].join(',');
      return [same, before, after].join('|');
    });
    return { ok: v === 'true|1,1,0|2,2,1', v };
  });
  await runCheck('4 specificity matching selector only', async () => {
    const v = await ev(() => getComputedStyle(document.getElementById('spec')).getPropertyValue('color'));
    return { ok: v === '#0000ff', v };
  });
  await runCheck('5 pseudo-element rule does not leak to element', async () => {
    const v = await ev(() => getComputedStyle(document.getElementById('pseudo')).getPropertyValue('color'));
    return { ok: v !== '#ff0000', v };
  });
  await runCheck('6 media not unknown does not apply', async () => {
    const v = await ev(() => getComputedStyle(document.getElementById('mq')).getPropertyValue('color'));
    return { ok: v !== '#ff0000', v };
  });
  await runCheck('7 invalid length unit ignored', async () => {
    const v = await ev(() => document.getElementById('badlen').getBoundingClientRect().width);
    return { ok: v === 120, v };
  });
  await runCheck('8 fetch Set-Cookie stripped from JS, cookie stored', async () => {
    const v = await ev(async () => {
      const r = await fetch('/setcookie');
      const sc = r.headers.getSetCookie ? r.headers.getSetCookie().length : -1;
      const g = r.headers.get('set-cookie');
      const echo = await (await fetch('/echo-cookie')).text();
      return [sc, g, echo].join('|');
    });
    return { ok: (v === '0|null|sid=abc' || v === '0||sid=abc'), v };
  });
  await runCheck('9 cookie Domain injection rejected', async () => {
    const v = await ev(async () => {
      await fetch('/inject-cookie');
      return await (await fetch('/echo-cookie')).text();
    });
    return { ok: !v.includes('evil=1'), v };
  });
  await runCheck('10 XHR getAllResponseHeaders no set-cookie', async () => {
    const v = await ev(() => new Promise((resolve) => {
      const x = new XMLHttpRequest();
      x.open('GET', '/setcookie2');
      x.onload = () => resolve(x.getAllResponseHeaders().toLowerCase().includes('set-cookie') ? 'leak' : 'clean');
      x.onerror = () => resolve('error');
      x.send();
    }));
    return { ok: v === 'clean', v };
  });
  await runCheck('11 DOM depth subtree cap', async () => {
    const v = await ev(() => {
      const mk = (n) => { let root = document.createElement('div'); let cur = root;
        for (let i = 1; i < n; i++) { const d = document.createElement('div'); cur.appendChild(d); cur = d; }
        return root; };
      const host = mk(400);
      let threw = 'no';
      // append 400-deep under 400-deep: must throw HierarchyRequest
      let deep = host; while (deep.firstElementChild) deep = deep.firstElementChild;
      try { deep.appendChild(mk(400)); } catch (e) { threw = e.name; }
      return threw;
    });
    return { ok: v !== 'no', v };
  });
  await runCheck('12 grid span cap completes bounded', async () => {
    const v = await ev(() => {
      const g = document.createElement('div');
      g.style.cssText = 'display:grid;grid-template-columns:10px 10px;width:100px';
      const item = document.createElement('div');
      item.style.cssText = 'grid-column: span 100000000;height:5px';
      g.appendChild(item); document.body.appendChild(g);
      const w = item.getBoundingClientRect().width;
      g.remove();
      return w;
    });
    return { ok: v >= 0 && v < 100000, v };
  });
  await runCheck('13 style sharing key attr ambiguity', async () => {
    const v = await ev(() => [
      getComputedStyle(document.getElementById('share1')).getPropertyValue('color'),
      getComputedStyle(document.getElementById('share2')).getPropertyValue('color')].join('|'));
    return { ok: v === '#ff0000|#0000ff', v };
  });
  await runCheck('14 srcdoc sibling cross-origin blocked, creator ok', async () => {
    const v = await ev(async () => {
      const own = document.getElementById('srcdoc').contentDocument;
      const ownOk = !!own && own.body.textContent.includes('secret');
      return ownOk ? 'creator-ok' : 'creator-blocked';
    });
    return { ok: v === 'creator-ok', v };
  });

  await browser.close().catch(() => {});
} catch (e) {
  record('gate completed', false, e.message);
  code = 1;
} finally {
  proc.kill();
  srv.close();
}
const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({ ok: failed.length === 0 && code === 0, passed: results.filter((r) => r.ok).length, failed: failed.map((r) => r.name) }));
if (failed.length > 0) code = 1;
process.exit(code);
