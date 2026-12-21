// Gate: resource resolution M213 (Playwright CDP): <base> +
// srcset + @import. Twin: puppeteer-res-resolution-bidi.mjs.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
const hits = [];
const srv = http.createServer((req, res) => {
  hits.push(req.url);
  const css = (body) => { res.writeHead(200, { 'content-type': 'text/css', 'cache-control': 'no-store' }); res.end(body); };
  const html = (body) => { res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' }); res.end(body); };
  if (req.url.endsWith('.png')) { res.writeHead(200, { 'content-type': 'image/png', 'cache-control': 'no-store' }); res.end(PNG); return; }
  switch (req.url) {
    case '/dir/page.html': return html('<!doctype html><head><base href="/sub/"></head><body><img id="i" src="pic.png"><a id="a" href="next.html">n</a></body>');
    case '/srcset.html': return html('<!doctype html><body><img id="x" srcset="/one.png 1x, /two.png 2x"><img id="w" src="/fallback.png" srcset="/s400.png 400w, /s800.png 800w, /s1600.png 1600w" sizes="400px"></body>');
    case '/main.css': return css("@import url('/mid.css'); #a { color: rgb(255, 0, 0); } #b { color: rgb(255, 0, 0); }");
    case '/mid.css': return css("@import '/leaf.css'; #b { color: rgb(0, 0, 255); }");
    case '/leaf.css': return css('#a { color: rgb(0, 0, 255); } #c { color: rgb(0, 128, 0); }');
    case '/import.html': return html('<!doctype html><head><link rel="stylesheet" href="/main.css"></head><body><div id="a">a</div><div id="b">b</div><div id="c">c</div></body>');
    case '/inline.html': return html("<!doctype html><head><style>@import url('/leaf.css');</style></head><body><div id=\"c\">c</div></body>");
    case '/cyc1.css': return css("@import '/cyc2.css'; #a { color: rgb(255, 0, 0); }");
    case '/cyc2.css': return css("@import '/cyc1.css'; #b { color: rgb(0, 0, 255); }");
    case '/cycle.html': return html('<!doctype html><head><link rel="stylesheet" href="/cyc1.css"></head><body><div id="a">a</div><div id="b">b</div></body>');
    case '/dyn.html': return html('<!doctype html><head><base href="/sub/"></head><body></body>');
    default: res.writeHead(404, { 'content-type': 'text/plain' }); res.end('nope');
  }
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
  console.error(`[res-resolution] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
let browser;
try {
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  const goto = (url) => page.goto(url, { timeout: 30_000 });
  const ev = (fn) => page.evaluate(fn);

  await runCheck('1 base href: img resolves under /sub/ + loads', async () => {
    await goto(origin + '/dir/page.html');
    const v = await ev(() => {
      const i = document.getElementById('i');
      return { currentSrc: i.currentSrc, nw: i.naturalWidth, complete: i.complete };
    });
    return { ok: v.currentSrc === origin + '/sub/pic.png' && v.nw > 0 && hits.includes('/sub/pic.png'), v };
  });
  await runCheck('2 document.baseURI + anchor href honor base', async () => {
    const v = await ev(() => ({
      baseURI: document.baseURI,
      href: document.getElementById('a').href,
    }));
    return { ok: v.baseURI === origin + '/sub/' && v.href === origin + '/sub/next.html', v };
  });
  await runCheck('3 srcset-only x descriptors: 1x chosen + loads', async () => {
    await goto(origin + '/srcset.html');
    const v = await ev(() => {
      const i = document.getElementById('x');
      return { currentSrc: i.currentSrc, nw: i.naturalWidth };
    });
    return { ok: v.currentSrc === origin + '/one.png' && v.nw > 0 && hits.includes('/one.png') && !hits.includes('/two.png'), v };
  });
  await runCheck('4 srcset w + sizes=400px: 400w chosen over src', async () => {
    const v = await ev(() => {
      const i = document.getElementById('w');
      return { currentSrc: i.currentSrc, nw: i.naturalWidth };
    });
    return { ok: v.currentSrc === origin + '/s400.png' && v.nw > 0 && hits.includes('/s400.png') && !hits.includes('/fallback.png'), v };
  });
  await runCheck('5 @import chain + cascade order (own rule wins)', async () => {
    await goto(origin + '/import.html');
    const v = await ev(() => {
      const c = (id) => getComputedStyle(document.getElementById(id)).getPropertyValue('color');
      return { a: c('a'), b: c('b'), c: c('c') };
    });
    // leaf #a blue imported first, main #a red later -> red;
    // mid #b blue imported, main #b red later -> red;
    // leaf #c green only -> green (chain reached).
    return { ok: v.a === '#ff0000' && v.b === '#ff0000' && v.c === '#008000', v };
  });
  await runCheck('6 @import in inline <style>', async () => {
    await goto(origin + '/inline.html');
    const v = await ev(() => getComputedStyle(document.getElementById('c')).getPropertyValue('color'));
    return { ok: v === '#008000', v };
  });
  await runCheck('7 @import cycle terminates, both sheets apply', async () => {
    await goto(origin + '/cycle.html');
    const v = await ev(() => {
      const c = (id) => getComputedStyle(document.getElementById(id)).getPropertyValue('color');
      return { a: c('a'), b: c('b') };
    });
    return { ok: v.a === '#ff0000' && v.b === '#0000ff', v };
  });
  await runCheck('8 dynamic img srcset-only under base loads', async () => {
    await goto(origin + '/dyn.html');
    const v = await ev(async () => {
      const i = document.createElement('img');
      const done = new Promise((res) => { i.onload = () => res('load'); i.onerror = () => res('error'); });
      i.srcset = 'dyn1.png 1x, dyn2.png 2x';
      document.body.appendChild(i);
      const r = await Promise.race([done, new Promise((res) => setTimeout(() => res('timeout'), 5000))]);
      return { r, currentSrc: i.currentSrc, nw: i.naturalWidth };
    });
    return { ok: v.r === 'load' && v.currentSrc === origin + '/sub/dyn1.png' && v.nw > 0 && hits.includes('/sub/dyn1.png'), v };
  });

  const passed = results.filter((r) => r.ok).length;
  console.log(JSON.stringify({ ok: passed === results.length, passed, total: results.length }));
  if (passed !== results.length) code = 1;
} catch (e) {
  console.error('[res-resolution] FATAL ' + (e?.stack ?? e));
  code = 1;
} finally {
  try { await browser.close(); } catch {}
  proc.kill();
  srv.close();
}
process.exit(code);
