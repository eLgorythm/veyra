// Gate: upload file automation Tier 1 (Puppeteer BiDi uploadFile
// -> input.setFiles) (M195).
// Twin: playwright-file-upload.mjs + puppeteer-file-upload-cdp.mjs.
// Usage: node puppeteer-file-upload-bidi.mjs
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
import WebSocket from 'ws';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'veyra-upload-'));
const fileA = path.join(tmp, 'hello.txt');
const fileB = path.join(tmp, 'data.json');
fs.writeFileSync(fileA, 'hello veyra');
fs.writeFileSync(fileB, '{"n":42}');
const srv = http.createServer((req, res) => {
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>upload</title><body>
  <form id=f method=post enctype="multipart/form-data" action="/echo">
    <input type=file id=single name=single>
    <input type=file id=multi name=multi multiple>
    <input type=text id=txt name=txt>
  </form>
  <script>
    window.__events = [];
    for (const id of ['single', 'multi']) {
      const el = document.getElementById(id);
      el.addEventListener('input', () => window.__events.push(id + ':input:' + el.files.length));
      el.addEventListener('change', () => window.__events.push(id + ':change:' + el.files.length));
    }
  </script></body>`);
});
await new Promise((r) => srv.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${srv.address().port}`;
const proc = spawn(veyraBin, ['bidi', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
let out = '', err = '';
proc.stdout.on('data', (d) => { out += d; });
proc.stderr.on('data', (d) => { err += d; });
const bidiWs = await new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(new Error(`no ws url: ${err}`)), 10_000);
  const check = () => {
    const m = out.match(/(ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
    if (m) { clearTimeout(timer); resolve(m[1]); } else setTimeout(check, 50);
  };
  check();
});
const results = [];
const record = (name, ok, detail = '') => {
  results.push({ name, ok: !!ok });
  console.error(`[upload-bidi] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await puppeteer.connect({ browserWSEndpoint: bidiWs, protocol: 'webDriverBiDi' });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(origin + '/');
  const ev = (fn) => page.evaluate(fn);

  await runCheck('1 uploadFile single via input.setFiles', async () => {
    const input = await page.$('#single');
    await input.uploadFile(fileA);
    const v = await ev(async () => {
      const s = document.getElementById('single');
      const f = s.files[0];
      return [s.files.length, f.name, f.size, f.type, await f.text(), s.value,
        window.__events.join(',')].join('|');
    });
    return { ok: v === '1|hello.txt|11|text/plain|hello veyra|C:\\fakepath\\hello.txt|single:input:1,single:change:1', v };
  });
  await runCheck('2 uploadFile multiple dua file', async () => {
    const input = await page.$('#multi');
    await input.uploadFile(fileA, fileB);
    const v = await ev(() => {
      const m = document.getElementById('multi');
      return [m.files.length, [...m.files].map((f) => f.name).join(','),
        window.__events.slice(-2).join(',')].join('|');
    });
    return { ok: v === '2|hello.txt,data.json|multi:input:2,multi:change:2', v };
  });
  await runCheck('3 raw input.setFiles error: sharedId asing + bukan file input', async () => {
    const ws = new WebSocket(bidiWs);
    await new Promise((r) => ws.on('open', r));
    let id = 0;
    const pending = new Map();
    ws.on('message', (d) => {
      const m = JSON.parse(d.toString());
      if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
    });
    const send = (method, params = {}) => new Promise((res) => {
      const i = ++id; pending.set(i, res);
      ws.send(JSON.stringify({ id: i, method, params }));
    });
    await send('session.new', { capabilities: {} });
    const tree = await send('browsingContext.getTree', {});
    const context = tree.result.contexts[0].context;
    const located = await send('browsingContext.locateNodes', {
      context, locator: { type: 'css', value: '#txt' },
    });
    const txtShared = located.result?.nodes?.[0]?.sharedId;
    const e1 = await send('input.setFiles', {
      context, element: { sharedId: 'shared-999-999' }, files: [fileA],
    });
    const e2 = await send('input.setFiles', {
      context, element: { sharedId: txtShared }, files: [fileA],
    });
    const e3 = await send('input.setFiles', {
      context, element: { sharedId: txtShared }, files: [path.join(tmp, 'nope.txt')],
    });
    ws.close();
    return {
      ok: e1.error === 'no such element' && e2.error === 'invalid argument'
        && e3.error === 'invalid argument',
      e1: e1.error, e2: e2.error, e3: e3.error, txtShared,
    };
  });

  await browser.close().catch(() => {});
} catch (e) {
  console.error('[upload-bidi] FATAL', e);
  code = 1;
} finally {
  proc.kill();
  srv.close();
  fs.rmSync(tmp, { recursive: true, force: true });
}
const passed = results.filter((r) => r.ok).length;
console.error(`[upload-bidi] ${passed}/${results.length} checks passed`);
process.exit(code || (passed === results.length && results.length > 0 ? 0 : 1));
