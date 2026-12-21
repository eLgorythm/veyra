// Gate: upload file automation Tier 1 (Puppeteer CDP uploadFile) (M195).
// Twin: playwright-file-upload.mjs + puppeteer-file-upload-bidi.mjs.
// Usage: node puppeteer-file-upload-cdp.mjs
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import puppeteer from 'puppeteer-core';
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
  console.error(`[upload-cdp] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await puppeteer.connect({ browserURL: `http://127.0.0.1:${cdpPort}` });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(origin + '/');
  const ev = (fn) => page.evaluate(fn);

  await runCheck('1 uploadFile single: name/size/type/text/fakepath/events', async () => {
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
  await runCheck('3 FormData(form) baca file terpilih', async () => {
    const v = await ev(() => {
      const fd = new FormData(document.getElementById('f'));
      const all = fd.getAll('multi').map((f) => f.name).join(',');
      return [fd.get('single').name, all].join('|');
    });
    return { ok: v === 'hello.txt|hello.txt,data.json', v };
  });
  await runCheck('4 uploadFile file tak ada error jujur', async () => {
    const input = await page.$('#single');
    let outcome = 'ok';
    try { await input.uploadFile(path.join(tmp, 'nope.txt')); }
    catch (e) { outcome = e.message.slice(0, 200); }
    const v = await ev(() => document.getElementById('single').files[0]?.name || 'empty');
    return { ok: outcome.includes('Failed to load file') && v === 'hello.txt', outcome, v };
  });

  await browser.close().catch(() => {});
} catch (e) {
  console.error('[upload-cdp] FATAL', e);
  code = 1;
} finally {
  proc.kill();
  srv.close();
  fs.rmSync(tmp, { recursive: true, force: true });
}
const passed = results.filter((r) => r.ok).length;
console.error(`[upload-cdp] ${passed}/${results.length} checks passed`);
process.exit(code || (passed === results.length && results.length > 0 ? 0 : 1));
