// M162 gate: `input.name` / `placeholder` + `document.forms` +
// `form.elements` + `RadioNodeList` + form owner via `form="id"`
// (HTML §4.10.3, §4.10.5, §4.10.18.3, §4.10.19.1). CDP,
// Playwright 1.65.0. Same 14 checks as
// puppeteer-document-forms-bidi.mjs.
//
// 1: `document.forms` exists, `===` itself (SameObject),
// length 2, tree order, LIVE (append → 3, remove → 2). 2:
// `input.name` reflection via `getAttribute` (set a NEW
// value — never read-back, vacuous-pass trap, plan §3). 3:
// `input.placeholder`, same. 4: `input.form` (inside → form,
// formless → null, `form="f1"` outside → f1,
// `form="tidak-ada"` → null). 5: `form.name` reflection via
// `getAttribute` with a new value. 6: `form.elements`
// contains fieldset/output/object, NOT image input, length,
// `item(i)` + index getter. 7: `form.length ===
// form.elements.length`, `form[0] === form.elements[0]`.
// 8: named getter — single name → element, two radios →
// `RadioNodeList`, `.value` getter (`"merah"` / `"on"` /
// `""`) + setter checks the matching radio. 9: past names —
// rename `lama` → `baru` → `form["lama"]` still resolves,
// move the element to the other form → `form1["lama"]` is
// `undefined` (do NOT assert `form["baru"]` — D2 staleness,
// eval §5). 10: clobbering — `form["method"] === input` AND
// `form.method === input` (own accessors installed at wrap
// time, eval §5 D1/D2); `form.action` untouched. 11:
// `form="id"` — outside control in `form.elements`, in
// `new FormData(form)`, `reset()` restores it. 12:
// `output.form` / `output.name`. 13: no-form page —
// `document.forms.length === 0`. 14:
// `form["nama-tidak-ada"] === undefined`.
//
// Every evaluate is total (the M157 §4.1 lesson); every
// `take` is guarded so one throwing step cannot hide the
// rest. `var` throughout: one evaluate, one realm — no
// cross-evaluate const clash (M133/M134/M151 trap).
//
// The server is spawned here (debug `veyra devtools --port
// 0`; the port is parsed from its stdout) and killed in
// `finally`. The fixture is served from a loopback HTTP
// server in this script (the proven gate pattern — no
// setContent dependency).
//
// Usage: node playwright-document-forms.mjs
// Exit 0 = all 14 checks pass; exit 1 = failure (JSON
// summary on stdout, per-check lines on stderr).
import { spawn } from 'node:child_process';
import http from 'node:http';
import { chromium } from 'playwright-core';

const veyraBin = new URL('../../../../target/debug/veyra', import.meta.url).pathname;

const FIXTURE = `<!doctype html><html><head><title>Forms Fixture</title></head><body>
<form id="f1" name="satu" method="get" action="/x">
<fieldset id="fs1"><legend>grup</legend><input id="q" type="text" name="q" value="cari" placeholder="cari..."></fieldset>
<input id="hid" type="hidden" name="hid" value="h">
<input id="agree" type="checkbox" name="agree" checked>
<input id="pick" type="radio" name="warna" value="merah" checked>
<input id="pick2" type="radio" name="warna" value="biru">
<input id="t1" type="radio" name="tanpa" checked>
<input id="t2" type="radio" name="tanpa">
<input id="k1" type="radio" name="kosong" value="satu">
<input id="k2" type="radio" name="kosong" value="dua">
<input id="imgin" type="image" name="pic">
<input id="mth" type="text" name="method" value="clobber">
<input id="ren" type="text" name="lama" value="v">
<output id="out" name="hasil">42</output>
<object id="obj" type="text/html"></object>
<input id="send" type="submit" name="send" value="Kirim">
</form>
<form id="f2" name="dua"><input id="gq" type="text" name="gq" value="dua"></form>
<input id="luar" type="text" name="luar" value="luar1" form="f1">
<input id="yatim" type="text" name="yatim" value="y" form="tidak-ada">
<input id="bebas" type="text" name="bebas" value="b">
</body></html>`;

// Checks 1–12 + 14, in order (6/7 run BEFORE 9 moves #ren
// out of f1, so the elements count is still 16).
const PROBE = () => {
  const obs = {};
  const take = (k, fn) => {
    try { obs[k] = { ok: true, v: fn() }; }
    catch (e) { obs[k] = { ok: false, err: String((e && e.message) || e) }; }
  };
  // 1: document.forms — SameObject, length 2, tree order, LIVE.
  take('c1', () => {
    const fs = document.forms;
    if (fs !== document.forms) return 'not-same-object';
    if (fs.length !== 2) return 'len=' + fs.length;
    if (fs[0].id !== 'f1' || fs[1].id !== 'f2') return 'order';
    const f3 = document.createElement('form');
    f3.id = 'f3';
    document.body.appendChild(f3);
    const n1 = document.forms.length;
    document.body.removeChild(f3);
    const n2 = document.forms.length;
    return n1 === 3 && n2 === 2 ? 'ok' : `live ${n1}/${n2}`;
  });
  // 2: input.name reflection — via the ATTRIBUTE side.
  take('c2', () => {
    const i = document.getElementById('bebas');
    i.name = 'x';
    if (i.getAttribute('name') !== 'x') return 'set-attr';
    i.name = '';
    if (i.getAttribute('name') !== '' || i.name !== '') return 'empty-removes'; // M232: DOMString reflection keeps empty attr (spec)
    i.setAttribute('name', 'y');
    i.removeAttribute('name');
    if (i.name !== '') return 'remove-attr';
    return 'ok';
  });
  // 3: input.placeholder reflection — via the ATTRIBUTE side.
  take('c3', () => {
    const i = document.getElementById('bebas');
    i.placeholder = 'ketik';
    if (i.getAttribute('placeholder') !== 'ketik') return 'set-attr';
    i.placeholder = '';
    if (i.getAttribute('placeholder') !== '' || i.placeholder !== '') return 'empty-removes'; // M232 spec reflection
    return 'ok';
  });
  // 4: input.form — inside / formless / form="f1" / bad id.
  take('c4', () => {
    const f1 = document.getElementById('f1');
    return [
      document.getElementById('q').form === f1,
      document.getElementById('bebas').form === null,
      document.getElementById('luar').form === f1,
      document.getElementById('yatim').form === null,
    ].join(',');
  });
  // 5: form.name reflection — via the ATTRIBUTE side.
  take('c5', () => {
    const f1 = document.getElementById('f1');
    f1.name = 'ganti';
    return f1.getAttribute('name') === 'ganti' ? 'ok' : 'attr=' + f1.getAttribute('name');
  });
  // 6: form.elements — fieldset/output/object in, image
  // input out; length 16; item(0) + index getter.
  take('c6', () => {
    const f1 = document.getElementById('f1');
    const els = f1.elements;
    if (els.length !== 16) return 'len=' + els.length;
    if (els.item(0).id !== 'fs1') return 'item0';
    if (els[15].id !== 'luar') return 'idx15';
    if (els.namedItem('luar') === null || els.namedItem('luar').id !== 'luar') return 'named-luar';
    const ids = [];
    for (let i = 0; i < els.length; i++) ids.push(els[i].id);
    if (!ids.includes('fs1') || !ids.includes('out') || !ids.includes('obj')) return 'missing:' + ids.join(',');
    if (ids.includes('imgin')) return 'has-image-input';
    if (!(els instanceof HTMLFormControlsCollection) || !(els instanceof HTMLCollection)) return 'instanceof';
    return 'ok';
  });
  // 7: form.length === form.elements.length, form[0] identity.
  take('c7', () => {
    const f1 = document.getElementById('f1');
    return f1.length === f1.elements.length && f1.length === 16 && f1[0] === f1.elements[0]
      ? 'ok'
      : `len=${f1.length}/${f1.elements.length}`;
  });
  // 8: named getter — single → element, shared radio name →
  // RadioNodeList; .value getter + setter.
  take('c8', () => {
    const f1 = document.getElementById('f1');
    if (f1['q'].id !== 'q') return 'single';
    const w = f1['warna'];
    if (!(w instanceof RadioNodeList)) return 'not-rnl';
    if (w.length !== 2) return 'rnl-len=' + w.length;
    if (w.value !== 'merah') return 'val=' + w.value;
    if (f1['tanpa'].value !== 'on') return 'on';
    if (f1['kosong'].value !== '') return 'empty';
    w.value = 'biru';
    const pick = document.getElementById('pick');
    const pick2 = document.getElementById('pick2');
    if (w.value !== 'biru' || !pick2.checked || pick.checked) return 'setter';
    return 'ok';
  });
  // 9: past names — rename keeps the old name resolving;
  // moving the element to f2 drops f1's entry.
  take('c9', () => {
    const f1 = document.getElementById('f1');
    const f2 = document.getElementById('f2');
    const ren = document.getElementById('ren');
    if (f1['lama'].id !== 'ren') return 'first';
    ren.setAttribute('name', 'baru');
    if (f1['lama'].id !== 'ren') return 'past-name';
    f2.appendChild(ren);
    if (f1['lama'] !== undefined) return 'still-resolves';
    return 'ok';
  });
  // 10: DOM clobbering — bracket AND dot access return the
  // input; an unclaimed built-in (action) is untouched.
  take('c10', () => {
    const f1 = document.getElementById('f1');
    const mth = document.getElementById('mth');
    if (f1['method'] !== mth) return 'bracket';
    if (f1.method !== mth) return 'dot';
    if (typeof f1.action !== 'string') return 'action-clobbered';
    return 'ok';
  });
  // 11: form="id" — outside control in elements, in
  // FormData, restored by reset().
  take('c11', () => {
    const f1 = document.getElementById('f1');
    const luar = document.getElementById('luar');
    if (f1.elements.namedItem('luar') !== luar) return 'not-in-elements';
    const fd = new FormData(f1);
    if (fd.get('luar') !== 'luar1') return 'fd=' + fd.get('luar');
    const q = document.getElementById('q');
    luar.value = 'diubah';
    q.value = 'diubah2';
    f1.reset();
    if (luar.value !== 'luar1' || q.value !== 'cari') return `reset luar=${luar.value} q=${q.value}`;
    return 'ok';
  });
  // 12: output.form / output.name.
  take('c12', () => {
    const f1 = document.getElementById('f1');
    const out = document.getElementById('out');
    if (out.form !== f1) return 'form';
    out.name = 'x';
    if (out.getAttribute('name') !== 'x') return 'name-attr';
    return 'ok';
  });
  // 14: unknown name → undefined, not a throw.
  take('c14', () => {
    const f1 = document.getElementById('f1');
    return f1['nama-tidak-ada'] === undefined ? 'ok' : 'not-undefined';
  });
  return obs;
};

// 13: a FRESH about:blank page (never navigated).
const NOFORMS = () => {
  try { return document.forms.length; }
  catch (e) { return 'ERR:' + String((e && e.message) || e); }
};

async function main() {
  const fixtureServer = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'content-type': 'text/html' });
      res.end(FIXTURE);
    } else {
      res.writeHead(404);
      res.end();
    }
  });
  const fixturePort = await new Promise((resolve) => {
    fixtureServer.listen(0, '127.0.0.1', () => resolve(fixtureServer.address().port));
  });
  const fixtureUrl = `http://127.0.0.1:${fixturePort}/`;

  const server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  let serverOut = '';
  server.stdout.on('data', (d) => { serverOut += d.toString(); });
  const port = await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error('no port in 10s: ' + serverErr)), 10_000);
    const poll = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    };
    server.stdout.on('data', poll);
    server.on('exit', (c) => { clearTimeout(t); reject(new Error(`server exited ${c}: ${serverErr}`)); });
    poll();
  });

  const results = [];
  const check = (name, ok, detail) => {
    results.push({ name, ok: !!ok, detail: String(detail ?? '') });
    console.error(`[${ok ? 'PASS' : 'FAIL'}] ${name}${detail ? `: ${detail}` : ''}`);
  };

  let browser;
  try {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const ctx = browser.contexts()[0] ?? (await browser.newContext());
    const page = await ctx.newPage();
    await page.goto(fixtureUrl);

    const obs = await page.evaluate(PROBE);
    const v = (k) => obs[k]?.v;
    const ok = (k) => obs[k]?.ok === true;
    check('1-document-forms', ok('c1') && v('c1') === 'ok', `v=${v('c1')} err=${obs.c1?.err}`);
    check('2-input-name', ok('c2') && v('c2') === 'ok', `v=${v('c2')} err=${obs.c2?.err}`);
    check('3-input-placeholder', ok('c3') && v('c3') === 'ok', `v=${v('c3')} err=${obs.c3?.err}`);
    check('4-input-form', ok('c4') && v('c4') === 'true,true,true,true', `v=${v('c4')} err=${obs.c4?.err}`);
    check('5-form-name', ok('c5') && v('c5') === 'ok', `v=${v('c5')} err=${obs.c5?.err}`);
    check('6-form-elements', ok('c6') && v('c6') === 'ok', `v=${v('c6')} err=${obs.c6?.err}`);
    check('7-form-length-index', ok('c7') && v('c7') === 'ok', `v=${v('c7')} err=${obs.c7?.err}`);
    check('8-named-getter-radiolist', ok('c8') && v('c8') === 'ok', `v=${v('c8')} err=${obs.c8?.err}`);
    check('9-past-names', ok('c9') && v('c9') === 'ok', `v=${v('c9')} err=${obs.c9?.err}`);
    check('10-clobbering', ok('c10') && v('c10') === 'ok', `v=${v('c10')} err=${obs.c10?.err}`);
    check('11-form-attr-id', ok('c11') && v('c11') === 'ok', `v=${v('c11')} err=${obs.c11?.err}`);
    check('12-output', ok('c12') && v('c12') === 'ok', `v=${v('c12')} err=${obs.c12?.err}`);
    check('14-unknown-name', ok('c14') && v('c14') === 'ok', `v=${v('c14')} err=${obs.c14?.err}`);

    // 13: a FRESH about:blank page (never navigated).
    const page2 = await ctx.newPage();
    const nForms = await page2.evaluate(NOFORMS);
    check('13-no-form-page', nForms === 0, `v=${nForms}`);
    await page2.close();
  } finally {
    if (browser) await browser.close().catch(() => {});
    server.kill();
    fixtureServer.close();
  }

  const passed = results.filter((r) => r.ok).length;
  const failed = results.filter((r) => !r.ok).map((r) => r.name);
  console.log(JSON.stringify({ ok: failed.length === 0, passed, failed, total: results.length }));
  if (failed.length) process.exitCode = 1;
}

main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
