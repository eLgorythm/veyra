// Gate M260 (Puppeteer BiDi): flush hemat — split style/layout
// generations, same-value no-op, shared style cache.
// Twin: playwright-m260-flush.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end('<!doctype html><title>Gate</title><body>x</body>');
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m260] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 setup + thrash correctness (changed attr/class reads)', async () => ev(() => {
    document.head.innerHTML = '<style>.item{width:50px;height:10px}.hot{width:60px}input:valid{color:rgb(0,128,0)}input:invalid{color:rgb(255,0,0)}</style>';
    document.body.innerHTML = '<div id=root></div><input id=inp required>';
    const root = document.getElementById('root'); const N = 200; window.__N = N;
    for (let i=0;i<N;i++){const d=document.createElement('div');d.className='item';d.textContent='x'+i;root.appendChild(d);}
    const items = root.children; let sink = items[0].offsetWidth; const t = {};
    const timeit = (name, fn) => { const t0 = Date.now(); fn(); t[name] = Date.now()-t0; };
    timeit('changed', () => { for(let i=0;i<N;i++){items[i].setAttribute('data-x',String(i));sink+=items[i].offsetWidth;} });
    timeit('same', () => { for(let i=0;i<N;i++){items[i].setAttribute('data-x',String(i));sink+=items[i].offsetWidth;} });
    const inp = document.getElementById('inp');
    timeit('input', () => { for(let i=0;i<N;i++){inp.value='v'+i;sink+=items[0].offsetWidth;} });
    timeit('gcsOffset', () => { for(let i=0;i<100;i++){items[i].classList.toggle('hot');sink+=getComputedStyle(items[i]).width.length;sink+=items[i].offsetWidth;} });
    timeit('offsetOnly', () => { for(let i=0;i<100;i++){items[i].classList.toggle('hot');sink+=items[i].offsetWidth;} });
    timeit('reads', () => { for(let i=0;i<N;i++) sink+=items[i].offsetWidth; });
    window.__t = t;
    items[0].classList.add('hot'); const hotW = items[0].offsetWidth;
    items[0].classList.remove('hot'); const coldW = items[0].offsetWidth;
    return { ok: hotW === 60 && coldW === 50 && sink > 0, t, hotW, coldW };
  }));

  await runCheck('2 flush-count observable: same-value << changed', async () => ev(() => {
    const t = window.__t;
    return { ok: t.same * 4 < t.changed, t };
  }));

  await runCheck('3 same-value setAttribute: no mutation record', async () => ev(async () => {
    const el = document.getElementById('root').children[1];
    let records = 0;
    const mo = new MutationObserver(rs => { records += rs.length; });
    mo.observe(el, { attributes: true });
    el.setAttribute('data-x', el.getAttribute('data-x'));
    el.removeAttribute('data-absent');
    await new Promise(r => setTimeout(r, 30));
    mo.disconnect();
    return { ok: records === 0, records };
  }));

  await runCheck('4 input.value write: no layout flush (timing)', async () => ev(() => {
    const t = window.__t;
    return { ok: t.input * 4 < t.changed, t };
  }));

  await runCheck('5 :valid restyle still synchronous after value write', async () => ev(() => {
    const inp = document.getElementById('inp');
    inp.value = '';
    const invalid = getComputedStyle(inp).color;
    inp.value = 'hello';
    const valid = getComputedStyle(inp).color;
    const w = inp.offsetWidth;
    return { ok: invalid !== valid && w > 0, invalid, valid, w };
  }));

  await runCheck('6 gCS then offsetWidth: single restyle', async () => ev(() => {
    const t = window.__t;
    // One restyle + layout per iteration, not two restyles:
    // gcs+offset must stay well under 1.5x offset-only.
    return { ok: t.gcsOffset < t.offsetOnly * 1.5 + 50, t };
  }));

  await runCheck('7 consecutive reads O(1) preserved (M232)', async () => ev(() => {
    const t = window.__t;
    return { ok: t.reads * 10 < t.changed, t };
  }));

  await runCheck('8 dynamic style insert + remove restyles', async () => ev(() => {
    const el = document.getElementById('root').children[2];
    const before = el.offsetWidth;
    const st = document.createElement('style');
    st.textContent = '.item{width:77px}';
    document.head.appendChild(st);
    const during = el.offsetWidth;
    const gcs = getComputedStyle(el).width;
    st.remove();
    const after = el.offsetWidth;
    return { ok: before === 50 && during === 77 && after === 50, before, during, after, gcs };
  }));

} finally {
  try { await browser?.close(); } catch {}
  proc.kill(); srv.close();
}
const passed = results.filter(Boolean).length;
console.error(`[m260] ${passed}/${results.length} passed`);
process.exit(passed === results.length && results.length === 8 ? 0 : 1);
