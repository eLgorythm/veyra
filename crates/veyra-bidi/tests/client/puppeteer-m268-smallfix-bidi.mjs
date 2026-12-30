// Gate M268 (Puppeteer BiDi): small-fix batch + hash-filter.
import http from 'node:http';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const PAGE = `<!doctype html><title>Gate</title><body>
<a id="a" href="#/active">A</a><div id="d">x</div><p id="p">hello world</p>
</body>`;

const srv = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'text/html' }); res.end(PAGE); });
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = ''; proc.stdout.on('data', d => out += d); proc.stderr.on('data', d => err += d);
const endpoint = await new Promise((resolve, reject) => { const t = setTimeout(() => reject(new Error(err)), 10000); const c = () => { const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/); if (m) { clearTimeout(t); resolve(m[1]); } else setTimeout(c, 50); }; c(); });
const results = []; const record = (n, ok, d = '') => { results.push(!!ok); console.error(`[m268] ${ok ? 'PASS' : 'FAIL'} ${n}${ok ? '' : ': ' + d}`); };
const runCheck = async (n, fn) => { try { const r = await fn(); record(n, r?.ok === true, JSON.stringify(r)); } catch (e) { record(n, false, String(e?.message ?? e)); } };
let browser;
try {
  browser = await puppeteer.connect({ browserWSEndpoint: endpoint, protocol: 'webDriverBiDi' }); const page = await browser.newPage(); page.setDefaultTimeout(60000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);
  await runCheck('1 hash nav fires popstate before hashchange', async () => ev(async () => {
    const log = [];
    const hp = () => log.push('pop:' + location.hash);
    const hh = e => log.push('hash:' + location.hash + ':' + (e instanceof HashChangeEvent));
    addEventListener('popstate', hp); addEventListener('hashchange', hh);
    document.getElementById('a').click();
    await new Promise(r => setTimeout(r, 600));
    removeEventListener('popstate', hp); removeEventListener('hashchange', hh);
    return { ok: log.join('|') === 'pop:#/active|hash:#/active:true', log };
  }));
  await runCheck('2 script click is MouseEvent button 0 modifiers false', async () => ev(() => {
    let seen = null;
    const h = e => { seen = [e instanceof MouseEvent, e.button, e.buttons, e.metaKey, e.ctrlKey, e.altKey, e.shiftKey, e.detail]; };
    const d = document.getElementById('d');
    d.addEventListener('click', h); d.click(); d.removeEventListener('click', h);
    return { ok: JSON.stringify(seen) === '[true,0,0,false,false,false,false,0]', seen };
  }));
  await runCheck('3 pointer capture set/has/release + events + throw', async () => ev(() => {
    const d = document.getElementById('d'); const log = [];
    d.addEventListener('gotpointercapture', () => log.push('got'));
    d.addEventListener('lostpointercapture', () => log.push('lost'));
    d.setPointerCapture(1);
    const held = d.hasPointerCapture(1);
    d.releasePointerCapture(1);
    let threw = '';
    try { d.releasePointerCapture(1); } catch (e) { threw = e.name; }
    return { ok: held && !d.hasPointerCapture(1) && log.join() === 'got,lost' && threw === 'NotFoundError', log, threw };
  }));
  await runCheck('4 getHTML/setHTMLUnsafe roundtrip', async () => ev(() => {
    const d = document.getElementById('d');
    d.setHTMLUnsafe('<b>hi</b> text');
    const html = d.getHTML();
    return { ok: html === '<b>hi</b> text' && d.querySelector('b').textContent === 'hi', html };
  }));
  await runCheck('5 Selection.modify character/word/move', async () => ev(() => {
    const p = document.getElementById('p'); const sel = getSelection();
    sel.setBaseAndExtent(p.firstChild, 1, p.firstChild, 4);
    sel.modify('extend', 'forward', 'character');
    const a = sel.toString();
    sel.modify('extend', 'forward', 'word');
    const b = sel.toString();
    sel.modify('move', 'backward', 'character');
    return { ok: a === 'ello' && b === 'ello world' && sel.isCollapsed, a, b, collapsed: sel.isCollapsed };
  }));
  await runCheck('6 FileReader progress sequence ProgressEvent', async () => ev(async () => {
    const log = [];
    const fr = new FileReader();
    for (const t of ['loadstart', 'progress', 'load', 'loadend'])
      fr.addEventListener(t, e => log.push(t + ':' + e.loaded + '/' + e.total + ':' + (e instanceof ProgressEvent)));
    fr.readAsText(new Blob(['hello']));
    await new Promise(r => setTimeout(r, 600));
    return { ok: log.join('|') === 'loadstart:0/5:true|progress:5/5:true|load:5/5:true|loadend:5/5:true' && fr.result === 'hello', log };
  }));
  await runCheck('7 cookieStore set/get/getAll/delete', async () => ev(async () => {
    await cookieStore.set('m268gate', 'v1');
    const got = await cookieStore.get('m268gate');
    const all = await cookieStore.getAll('m268gate');
    await cookieStore.delete('m268gate');
    const after = await cookieStore.get('m268gate');
    return { ok: got?.value === 'v1' && all.length === 1 && after === null, got, after };
  }));
  await runCheck('8 CompressionStream gzip/deflate roundtrip + bad format', async () => ev(async () => {
    const data = new TextEncoder().encode('hello veyra hello veyra');
    const roundtrip = async (format) => {
      const cs = new CompressionStream(format);
      const writer = cs.writable.getWriter(); writer.write(data); writer.close();
      const readAll = async (stream) => { const r = stream.getReader(); const chunks = []; for (;;) { const { done, value } = await r.read(); if (done) break; chunks.push(value); } const total = chunks.reduce((n, c) => n + c.length, 0); const out = new Uint8Array(total); let o = 0; for (const c of chunks) { out.set(c, o); o += c.length; } return out; };
      const compressed = await readAll(cs.readable);
      const ds = new DecompressionStream(format);
      const w2 = ds.writable.getWriter(); w2.write(compressed); w2.close();
      const out = await readAll(ds.readable);
      return [compressed.length, new TextDecoder().decode(out)];
    };
    const gz = await roundtrip('gzip');
    const df = await roundtrip('deflate');
    let threw = '';
    try { new CompressionStream('br'); } catch (e) { threw = e.name; }
    return { ok: gz[1] === 'hello veyra hello veyra' && df[1] === gz[1] && gz[0] > 0 && threw === 'TypeError', gz, df, threw };
  }));

} finally { if (browser) await browser.close().catch(() => {}); proc.kill('SIGKILL'); srv.close(); }
const passed = results.filter(Boolean).length;
console.error(`[m268] ${passed}/${results.length} passed`);
process.exit(passed === 8 ? 0 : 1);
