// Gate M267 (Puppeteer BiDi): checkbox activation events.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = `<!doctype html><title>Gate</title><body><div id="root">
<input id="cb" type="checkbox"><label id="lab" for="cb">Lab</label>
<label id="lab2"><input id="cb2" type="checkbox"><span id="lab2span">Wrap</span></label>
<input id="r1" type="radio" name="g" checked><input id="r2" type="radio" name="g">
<input id="cb3" type="checkbox">
<input id="cbdis" type="checkbox" disabled><label id="labdis" for="cbdis">Dis</label>
</div></body>`;

const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m267] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/');

  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 click sees new checked, order click/input/change, untrusted', async () => ev(() => {
    const cb = document.getElementById('cb'); const log = [];
    const h = e => log.push(e.type + ':' + cb.checked + ':' + e.isTrusted);
    for (const t of ['click','input','change']) cb.addEventListener(t, h);
    cb.click();
    for (const t of ['click','input','change']) cb.removeEventListener(t, h);
    return { ok: log.join('|') === 'click:true:false|input:true:false|change:true:false' && cb.checked, log };
  }));
  await runCheck('2 preventDefault reverts, no input/change', async () => ev(() => {
    const cb = document.getElementById('cb'); const log = [];
    const h = e => { log.push(e.type); if (e.type === 'click') e.preventDefault(); };
    for (const t of ['click','input','change']) cb.addEventListener(t, h);
    cb.click();
    for (const t of ['click','input','change']) cb.removeEventListener(t, h);
    return { ok: log.join() === 'click' && cb.checked === true, log, checked: cb.checked };
  }));
  await runCheck('3 label for= forwards synthetic click', async () => ev(() => {
    const cb = document.getElementById('cb'); const log = [];
    const h = e => log.push(e.type + ':' + cb.checked);
    for (const t of ['click','input','change']) cb.addEventListener(t, h);
    document.getElementById('lab').click();
    for (const t of ['click','input','change']) cb.removeEventListener(t, h);
    return { ok: log.join('|') === 'click:false|input:false|change:false' && !cb.checked, log };
  }));
  await runCheck('4 wrapping label descendant forwards once', async () => ev(() => {
    const cb = document.getElementById('cb2'); let clicks = 0;
    cb.addEventListener('click', () => clicks++);
    document.getElementById('lab2span').click();
    return { ok: clicks === 1 && cb.checked, clicks, checked: cb.checked };
  }));
  await runCheck('5 radio group, cancel revert, checked radio silent', async () => ev(() => {
    const r1 = document.getElementById('r1'), r2 = document.getElementById('r2');
    r2.click();
    const after = [r1.checked, r2.checked];
    const log = []; const h = e => { log.push(e.type); if (e.type === 'click') e.preventDefault(); };
    for (const t of ['click','input','change']) r1.addEventListener(t, h);
    r1.click();
    for (const t of ['click','input','change']) r1.removeEventListener(t, h);
    const reverted = [r1.checked, r2.checked, log.join()];
    let changes = 0; r2.addEventListener('change', () => changes++);
    r2.click();
    return { ok: after.join() === 'false,true' && reverted.join() === 'false,true,click' && changes === 0 && r2.checked, after, reverted, changes };
  }));
  await runCheck('6 React-style root click-synthesized onChange', async () => ev(() => {
    // React DOM synthesizes checkbox onChange from the root click
    // listener and reads target.checked there (value tracker).
    const root = document.getElementById('root');
    const cb = document.getElementById('cb3');
    let state = false, tracked = false;
    const onRootClick = e => {
      if (e.target !== cb) return;
      if (cb.checked !== tracked) { tracked = cb.checked; state = e.target.checked; }
    };
    root.addEventListener('click', onRootClick);
    cb.click();
    root.removeEventListener('click', onRootClick);
    return { ok: state === true && cb.checked, state };
  }));
  await runCheck('7 disabled click() silent, label to disabled no forward', async () => ev(() => {
    const cb = document.getElementById('cbdis'); let n = 0;
    cb.addEventListener('click', () => n++);
    cb.click();
    document.getElementById('labdis').click();
    return { ok: n === 0 && !cb.checked, n };
  }));
  await runCheck('8 dispatchEvent click activation + cancel revert', async () => ev(() => {
    const cb = document.getElementById('cb3'); const seen = [];
    const h = e => seen.push(e.type + ':' + cb.checked);
    for (const t of ['click','input','change']) cb.addEventListener(t, h);
    cb.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
    for (const t of ['click','input','change']) cb.removeEventListener(t, h);
    return { ok: seen.join('|') === 'click:false|input:false|change:false' && !cb.checked, seen };
  }));

} finally { if (browser) await browser.close().catch(() => {}); proc.kill('SIGKILL'); srv.close(); }
const passed = results.filter(Boolean).length;
console.error(`[m267] ${passed}/${results.length} passed`);
process.exit(passed === 8 ? 0 : 1);
