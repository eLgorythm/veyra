// Gate: upload file automation Tier 1 (Playwright CDP) (M195).
// Twin: puppeteer-file-upload-cdp.mjs + puppeteer-file-upload-bidi.mjs.
// Usage: node playwright-file-upload.mjs
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'veyra-upload-'));
const fileA = path.join(tmp, 'hello.txt');
const fileB = path.join(tmp, 'data.json');
fs.writeFileSync(fileA, 'hello veyra');
fs.writeFileSync(fileB, '{"n":42}');
let lastPost = null;
const srv = http.createServer((req, res) => {
  if (req.url.startsWith('/echo')) {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      lastPost = { ct: req.headers['content-type'] || '', body: Buffer.concat(chunks).toString('utf8') };
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end('<!doctype html><title>echo</title><body>echoed</body>');
    });
    return;
  }
  if (req.url.startsWith('/worker.js')) {
    res.writeHead(200, { 'content-type': 'text/javascript' });
    return res.end(`onmessage = () => {
      const f = new File(['wk'], 'w.txt', { type: 'text/plain' });
      postMessage([f.name, f.size, f instanceof File, f instanceof Blob, Object.prototype.toString.call(f)].join('|'));
    };`);
  }
  res.writeHead(200, { 'content-type': 'text/html', 'cache-control': 'no-store' });
  res.end(`<!doctype html><title>upload</title><body>
  <form id=f method=post enctype="multipart/form-data" action="/echo">
    <input type=file id=single name=single>
    <input type=file id=multi name=multi multiple>
    <input type=text id=txt name=txt value=hi>
    <input type=submit id=go value=Go>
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
  console.error(`[upload] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};
const runCheck = async (name, fn) => {
  try { const r = await fn(); record(name, r?.ok === true, JSON.stringify(r)); }
  catch (e) { record(name, false, String(e?.message ?? e)); }
};
let code = 0;
try {
  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
  const ctx = browser.contexts()[0] || await browser.newContext();
  const page = await ctx.newPage(); page.setDefaultTimeout(30_000);
  await page.goto(origin + '/');
  const ev = (fn, arg) => page.evaluate(fn, arg);

  await runCheck('1 File constructor surface', async () => {
    const v = await ev(async () => {
      const f = new File(['hello'], 'a.txt', { type: 'text/plain', lastModified: 123 });
      return [f.name, f.size, f.type, f.lastModified, f instanceof File, f instanceof Blob,
        Object.prototype.toString.call(f), await f.text(),
        new File(['x'], 'b').type === '', typeof FileList].join('|');
    });
    return { ok: v === 'a.txt|5|text/plain|123|true|true|[object File]|hello|true|function', v };
  });
  await runCheck('2 input.files kosong + value "" + text input files null', async () => {
    const v = await ev(() => {
      const s = document.getElementById('single');
      return [s.files instanceof FileList, s.files.length, String(s.files.item(0)), s.value,
        String(document.getElementById('txt').files)].join('|');
    });
    return { ok: v === 'true|0|null||null', v };
  });
  await runCheck('3 setInputFiles single: name/size/type/text/fakepath/events', async () => {
    await page.setInputFiles('#single', fileA);
    const v = await ev(async () => {
      const s = document.getElementById('single');
      const f = s.files[0];
      return [s.files.length, f.name, f.size, f.type, f instanceof File, await f.text(),
        s.value, window.__events.join(',')].join('|');
    });
    return { ok: v === '1|hello.txt|11|text/plain|true|hello veyra|C:\\fakepath\\hello.txt|single:input:1,single:change:1', v };
  });
  await runCheck('4 setInputFiles multiple: length/item/index/iterable', async () => {
    await page.setInputFiles('#multi', [fileA, fileB]);
    const v = await ev(() => {
      const m = document.getElementById('multi');
      return [m.files.length, m.files.item(1).name, m.files[1].type,
        [...m.files].map((f) => f.name).join(','), String(m.files.item(9)),
        window.__events.slice(-2).join(',')].join('|');
    });
    return { ok: v === '2|data.json|application/json|hello.txt,data.json|null|multi:input:2,multi:change:2', v };
  });
  await runCheck('5 clear [] kosongkan selection', async () => {
    await page.setInputFiles('#single', []);
    const v = await ev(() => {
      const s = document.getElementById('single');
      return [s.files.length, s.value, window.__events.slice(-2).join(',')].join('|');
    });
    return { ok: v === '0||single:input:0,single:change:0', v };
  });
  await runCheck('6 value setter: non-kosong InvalidStateError, "" clear', async () => {
    await page.setInputFiles('#single', fileA);
    const v = await ev(() => {
      const s = document.getElementById('single');
      let name = 'ok';
      try { s.value = 'C:\\fakepath\\x.txt'; } catch (e) { name = e.name + ':' + (e instanceof DOMException); }
      s.value = '';
      return [name, s.files.length, s.value].join('|');
    });
    return { ok: v === 'InvalidStateError:true|0|', v };
  });
  await runCheck('7 FormData(form) file entry + append File default filename', async () => {
    await page.setInputFiles('#single', fileA);
    const v = await ev(() => {
      document.getElementById('multi').value = '';
      const fd = new FormData(document.getElementById('f'));
      const entry = fd.get('single');
      const fd2 = new FormData();
      fd2.append('up', new File(['zz'], 'mine.txt', { type: 'text/plain' }));
      const e2 = fd2.get('up');
      const empty = fd.get('multi');
      return [entry instanceof File, entry.name, entry.size,
        e2 instanceof File, e2.name, empty instanceof File, empty.name, empty.type].join('|');
    });
    return { ok: v === 'true|hello.txt|11|true|mine.txt|true||application/octet-stream', v };
  });
  await runCheck('8 input.files setter copy FileList antar input', async () => {
    const v = await ev(() => {
      const s = document.getElementById('single');
      const m = document.getElementById('multi');
      m.files = s.files;
      let name = 'ok';
      try { m.files = null; } catch (e) { name = e.name; }
      return [m.files.length, m.files[0].name, name].join('|');
    });
    return { ok: v === '1|hello.txt|TypeError', v };
  });
  await runCheck('9 multipart submit: boundary + filename + isi sampai server', async () => {
    await page.setInputFiles('#multi', [fileA, fileB]);
    await page.click('#go');
    await sleep(600);
    const ok = !!lastPost
      && lastPost.ct.startsWith('multipart/form-data; boundary=')
      && lastPost.body.includes('name="single"; filename="hello.txt"')
      && lastPost.body.includes('hello veyra')
      && lastPost.body.includes('name="multi"; filename="data.json"')
      && lastPost.body.includes('{"n":42}')
      && lastPost.body.includes('name="txt"');
    return { ok, ct: lastPost?.ct, body: lastPost?.body?.slice(0, 400) };
  });
  await page.goto(origin + '/');
  await runCheck('10 buffer payload setInputFiles {name,mimeType,buffer}', async () => {
    let outcome = 'ok';
    try {
      await page.setInputFiles('#single', { name: 'buf.txt', mimeType: 'text/plain', buffer: Buffer.from('from buffer') });
    } catch (e) { outcome = 'err:' + e.message.slice(0, 160); }
    const v = await ev(async () => {
      const s = document.getElementById('single');
      return s.files.length ? [s.files[0].name, s.files[0].type, await s.files[0].text()].join('|') : 'empty';
    });
    return { ok: outcome === 'ok' && v === 'buf.txt|text/plain|from buffer', outcome, v };
  });
  await runCheck('11 raw CDP error: node bukan file input + file tak ada', async () => {
    const cdp = await ctx.newCDPSession(page);
    const doc = await cdp.send('DOM.getDocument', { depth: -1 });
    const find = (node, pred) => {
      if (pred(node)) return node;
      for (const c of node.children || []) { const r = find(c, pred); if (r) return r; }
      return null;
    };
    const attr = (node, name) => {
      const a = node.attributes || [];
      const i = a.indexOf(name);
      return i >= 0 ? a[i + 1] : null;
    };
    const txt = find(doc.root, (n) => attr(n, 'id') === 'txt');
    const single = find(doc.root, (n) => attr(n, 'id') === 'single');
    const attempt = async (params) => {
      try { await cdp.send('DOM.setFileInputFiles', params); return 'ok'; }
      catch (e) { return e.message; }
    };
    const e1 = await attempt({ files: [fileA], nodeId: txt.nodeId });
    const e2 = await attempt({ files: [path.join(tmp, 'nope.txt')], nodeId: single.nodeId });
    const e3 = await attempt({ files: [fileB], backendNodeId: single.backendNodeId });
    const v = await ev(() => document.getElementById('single').files[0]?.name || 'empty');
    return {
      ok: e1.includes('not a file input') && e2.includes('Failed to load file') && e3 === 'ok' && v === 'data.json',
      e1, e2, e3, v,
    };
  });
  await runCheck('12 File di worker scope', async () => {
    const v = await ev(() => new Promise((resolve) => {
      const w = new Worker('/worker.js');
      w.onmessage = (e) => resolve(e.data);
      w.onerror = (e) => resolve('err:' + e.message);
      w.postMessage('go');
      setTimeout(() => resolve('timeout'), 5000);
    }));
    return { ok: v === 'w.txt|2|true|true|[object File]', v };
  });

  await browser.close().catch(() => {});
} catch (e) {
  console.error('[upload] FATAL', e);
  code = 1;
} finally {
  proc.kill();
  srv.close();
  fs.rmSync(tmp, { recursive: true, force: true });
}
const passed = results.filter((r) => r.ok).length;
console.error(`[upload] ${passed}/${results.length} checks passed`);
process.exit(code || (passed === results.length && results.length > 0 ? 0 : 1));
