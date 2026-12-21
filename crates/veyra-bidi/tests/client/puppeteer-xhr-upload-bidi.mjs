// M169 gate — XHR upload listeners + `ProgressEvent`
// (chain item 13).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet via BOTH drivers
// and passes only when both agree. Local HTTP fixtures
// in-script (M146/M165 pattern): main origin serves `/blank`
// (page), `/echo` (200, `no-store`), `/slow` (200 after
// ~300 ms, `no-store`); a second origin counts OPTIONS vs GET
// per path (`/__count?path=...`) and answers every request
// with `Access-Control-Allow-Origin: *`.
//
// Live-spec pins (WHATWG XHR §3.5.6 `send()` + "fire a
// progress event", read 2026-12-06 from the live `.bs` text):
// - Preflight fires when ONE OR MORE listeners are registered
//   on the upload object — ANY type, not just `progress`
//   (a set `on*` handler counts: it IS a registered listener).
// - Null body (GET, or `send()` with no argument): `upload
//   complete` is true at `send()`, so NO upload `loadstart`;
//   `processRequestEndOfBody` still runs, so the upload sees
//   `progress` → `load` → `loadend` with (0, 0, false).
// - Empty non-null body (`send('')`): `loadstart` DOES fire,
//   (0, 0, false) — `Some(vec![])` is not `None`.
// - Error path (request error steps): only `error` +
//   `loadend` at the upload object after the `loadstart`,
//   each with (0, 0); NO `progress`.
// - One `progress` per body (not two): Veyra's blocking
//   `send()` has a single body chunk, so the chunk callback
//   and the end-of-body callback collapse into one event.
// - `loadstart` does NOT fire before an `abort()` that lands
//   between `send()` and the delivery-job drain: in Veyra's
//   model `loadstart` fires in the delivery job, which the
//   abort cancels (eval §6).
//
// Checks (17): (1) upload object / `instanceof` / identity /
// `new XMLHttpRequestUpload()` throws; (2) addEventListener +
// `onprogress` get/set; (3) POST string body order exactly
// `[loadstart, progress, load, loadend]` before xhr `load`,
// progress is a `ProgressEvent` with `loaded===total===len`
// and `target === upload`; (4) upload `onload`+`onloadend`,
// xhr `load` after upload `loadend`; (5) empty-body POST:
// `send()` → no `loadstart`, (0,0,false); `send('')` →
// `loadstart` fires, (0,0,false); (6) GET with upload
// listener → `[progress, load, loadend]`, no `loadstart`,
// (0,0,false); (7) network error → upload
// `[loadstart, error, loadend]`, xhr `[error, loadend]`, no
// upload `load`, no upload `progress`; (8) `abort()` after
// `send()` vs `/slow` → upload `[abort, loadend]`, xhr
// `[abort, loadend]`, no `load` anywhere, no `loadstart`;
// (9) `removeEventListener` removes the progress listener;
// (10) `{once:true}` fires once across two sends; (11)
// `upload.dispatchEvent(new ProgressEvent('progress',
// {loaded:3, total:10}))` → listener sees 3/10, returns
// `true`; (12) standalone `ProgressEvent` getters 1/2/true,
// loaded read-only, defaults 0/0/false, `instanceof Event`;
// (13) cross-origin safelisted GET + upload `progress`
// listener → OPTIONS preflight seen; load-only listener
// sub-case → preflight seen too; (14) same WITHOUT listener
// → NO preflight; (15) upload on fresh XHR is the same
// object, pre-`open()` listeners fire; (16) upload `onerror`
// property fires on network error; (17) `upload.onprogress
// = fn` alone (no `addEventListener`) → preflight seen.
//
// Negctl vs the M168 binary: 0/17 (every check touches
// `xhr.upload` or `ProgressEvent`, both absent there).
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-xhr-upload-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const noStore = { 'cache-control': 'no-store' };
const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const p = url.pathname;
  if (p === '/blank') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end('<!doctype html><title>Blank</title><body>BLANK</body>');
  } else if (p === '/echo') {
    res.writeHead(200, { 'content-type': 'text/plain', ...noStore });
    res.end('ok');
  } else if (p === '/slow') {
    setTimeout(() => {
      res.writeHead(200, { 'content-type': 'text/plain', ...noStore });
      res.end('slow-ok');
    }, 300);
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

// Second origin: counts OPTIONS vs GET per path; every
// response carries `Access-Control-Allow-Origin: *` so the
// CORS check passes.
const counts = new Map(); // path -> { options, get }
const xorigin = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const p = url.pathname;
  if (p === '/__count') {
    const target = url.searchParams.get('path') ?? '';
    const c = counts.get(target) ?? { options: 0, get: 0 };
    res.writeHead(200, {
      'content-type': 'application/json',
      'access-control-allow-origin': '*',
      ...noStore,
    });
    res.end(JSON.stringify(c));
    return;
  }
  const c = counts.get(p) ?? { options: 0, get: 0 };
  if (req.method === 'OPTIONS') {
    c.options += 1;
    counts.set(p, c);
    res.writeHead(200, {
      'access-control-allow-origin': '*',
      'access-control-allow-methods': 'GET',
      'access-control-allow-headers': '*',
      ...noStore,
    });
    res.end();
    return;
  }
  c.get += 1;
  counts.set(p, c);
  res.writeHead(200, { 'content-type': 'text/plain', 'access-control-allow-origin': '*', ...noStore });
  res.end('x-ok');
});
await new Promise((resolve) => xorigin.listen(0, '127.0.0.1', resolve));
const xOrigin = `http://127.0.0.1:${xorigin.address().port}`;

// One XHR round-trip, recording upload + xhr events as
// `who:type:loaded/total/lengthComputable` (upload) or
// `who:type` (xhr). Resolves on xhr `loadend` (success or
// error). `bodyArg` is JS source for the `send()` argument
// (`undefined` = no argument). `setup` is JS source run
// against `(x, up, seen)` before `open()`.
const xhrRun = (path, method, bodyArg, setup) => `(async () => {
  try {
    const evs = await new Promise((resolve, reject) => {
      const x = new XMLHttpRequest();
      const up = x.upload;
      const seen = [];
      const rec = (who) => (e) => {
        if (who === 'u') seen.push(who + ':' + e.type + ':' + e.loaded + '/' + e.total + '/' + e.lengthComputable + '/' + (e instanceof ProgressEvent) + '/' + (e.target === up));
        else seen.push(who + ':' + e.type);
      };
      ${setup}
      x.addEventListener('load', rec('x'));
      x.addEventListener('error', rec('x'));
      x.addEventListener('loadend', () => { seen.push('x:loadend'); resolve(seen); });
      x.open(${JSON.stringify(method)}, ${JSON.stringify(path)});
      x.send(${bodyArg});
    });
    return { ok: true, evs };
  } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
})()`;

// A preflight-count probe: GET the x-origin counter for a
// path (itself a simple cross-origin GET, no preflight).
const countSrc = (path) => `(async () => {
  try {
    const r = await fetch(${JSON.stringify(xOrigin + '/__count?path=' + path)});
    const c = await r.json();
    return { ok: true, options: c.options, get: c.get };
  } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
})()`;

const CHECKS = [
  {
    name: '1 upload object / instanceof / identity / new throws',
    src: `(async () => {
      try {
        const x = new XMLHttpRequest();
        const u = x.upload;
        const same = x.upload === u;
        const inst = u instanceof XMLHttpRequestUpload;
        const hasMethods = typeof u.addEventListener === 'function' && typeof u.removeEventListener === 'function' && typeof u.dispatchEvent === 'function';
        let threw = null;
        try { new XMLHttpRequestUpload(); } catch (e) { threw = e.name; }
        const ok = u !== undefined && u !== null && same && inst && hasMethods && threw === 'TypeError';
        return { ok, detail: ok ? '' : 'same=' + same + ' inst=' + inst + ' methods=' + hasMethods + ' threw=' + threw };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '2 addEventListener + onprogress get/set',
    src: `(async () => {
      try {
        const x = new XMLHttpRequest();
        const up = x.upload;
        const fn = () => {};
        up.onprogress = fn;
        const got = up.onprogress === fn;
        up.onprogress = null;
        const cleared = up.onprogress === null;
        let threw = null;
        try { up.addEventListener('progress', fn); up.removeEventListener('progress', fn); } catch (e) { threw = e.name; }
        const ok = got && cleared && threw === null;
        return { ok, detail: ok ? '' : 'got=' + got + ' cleared=' + cleared + ' threw=' + threw };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '3 POST string body order [loadstart, progress, load, loadend] before xhr load',
    src: xhrRun('/echo', 'POST', `'hello'`, `
      up.addEventListener('loadstart', rec('u'));
      up.addEventListener('progress', rec('u'));
      up.addEventListener('load', rec('u'));
      up.addEventListener('loadend', rec('u'));`),
    want: ['u:loadstart:0/5/true/true/true', 'u:progress:5/5/true/true/true', 'u:load:5/5/true/true/true', 'u:loadend:5/5/true/true/true', 'x:load', 'x:loadend'],
  },
  {
    name: '4 upload onload+onloadend properties, xhr load after upload loadend',
    src: `(async () => {
      try {
        const evs = await new Promise((resolve) => {
          const x = new XMLHttpRequest();
          const up = x.upload;
          const seen = [];
          up.onload = () => seen.push('u:load');
          up.onloadend = () => seen.push('u:loadend');
          x.onload = () => seen.push('x:load');
          x.onloadend = () => { seen.push('x:loadend'); resolve(seen); };
          x.open('POST', '/echo');
          x.send('hello');
        });
        const ok = JSON.stringify(evs) === JSON.stringify(['u:load', 'u:loadend', 'x:load', 'x:loadend']);
        return { ok, detail: ok ? '' : JSON.stringify(evs) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '5 empty-body POST: send() no loadstart, send(\'\') loadstart fires, both (0,0,false)',
    src: `(async () => {
      try {
        const runOne = (bodyArg) => new Promise((resolve) => {
          const x = new XMLHttpRequest();
          const up = x.upload;
          const seen = [];
          const rec = (who) => (e) => {
            if (who === 'u') seen.push(who + ':' + e.type + ':' + e.loaded + '/' + e.total + '/' + e.lengthComputable);
            else seen.push(who + ':' + e.type);
          };
          up.addEventListener('loadstart', rec('u'));
          up.addEventListener('progress', rec('u'));
          up.addEventListener('load', rec('u'));
          up.addEventListener('loadend', rec('u'));
          x.addEventListener('load', rec('x'));
          x.addEventListener('error', rec('x'));
          x.addEventListener('loadend', () => { seen.push('x:loadend'); resolve(seen); });
          x.open('POST', '/echo');
          if (bodyArg === undefined) x.send(); else x.send(bodyArg);
        });
        const r1 = await runOne(undefined);
        const r2 = await runOne('');
        const want1 = ['u:progress:0/0/false', 'u:load:0/0/false', 'u:loadend:0/0/false', 'x:load', 'x:loadend'];
        const want2 = ['u:loadstart:0/0/false', 'u:progress:0/0/false', 'u:load:0/0/false', 'u:loadend:0/0/false', 'x:load', 'x:loadend'];
        const ok = JSON.stringify(r1) === JSON.stringify(want1) && JSON.stringify(r2) === JSON.stringify(want2);
        return { ok, detail: ok ? '' : 'send()=' + JSON.stringify(r1) + ' send("")=' + JSON.stringify(r2) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '6 GET with upload listener: [progress, load, loadend], no loadstart, (0,0,false)',
    src: xhrRun('/echo', 'GET', 'undefined', `
      up.addEventListener('loadstart', rec('u'));
      up.addEventListener('progress', rec('u'));
      up.addEventListener('load', rec('u'));
      up.addEventListener('loadend', rec('u'));`),
    want: ['u:progress:0/0/false/true/true', 'u:load:0/0/false/true/true', 'u:loadend:0/0/false/true/true', 'x:load', 'x:loadend'],
  },
  {
    name: '7 network error: upload [loadstart, error, loadend], xhr [error, loadend], no progress/load',
    src: xhrRun('http://127.0.0.1:1/x', 'POST', `'hello'`, `
      up.addEventListener('loadstart', rec('u'));
      up.addEventListener('progress', rec('u'));
      up.addEventListener('load', rec('u'));
      up.addEventListener('error', rec('u'));
      up.addEventListener('loadend', rec('u'));`),
    want: ['u:loadstart:0/5/true/true/true', 'u:error:0/0/false/true/true', 'u:loadend:0/0/false/true/true', 'x:error', 'x:loadend'],
  },
  {
    name: '8 abort() after send() vs /slow: upload [abort, loadend], xhr [abort, loadend], no load',
    src: `(async () => {
      try {
        const evs = await new Promise((resolve) => {
          const x = new XMLHttpRequest();
          const up = x.upload;
          const seen = [];
          const rec = (who) => (e) => {
            if (who === 'u') seen.push(who + ':' + e.type + ':' + e.loaded + '/' + e.total + '/' + e.lengthComputable);
            else seen.push(who + ':' + e.type);
          };
          up.addEventListener('loadstart', rec('u'));
          up.addEventListener('progress', rec('u'));
          up.addEventListener('load', rec('u'));
          up.addEventListener('abort', rec('u'));
          up.addEventListener('loadend', rec('u'));
          x.addEventListener('load', rec('x'));
          x.addEventListener('abort', rec('x'));
          x.addEventListener('loadend', () => { seen.push('x:loadend'); resolve(seen); });
          x.open('POST', '/slow');
          x.send('hello');
          x.abort();
        });
        const want = ['u:abort:0/0/false', 'u:loadend:0/0/false', 'x:abort', 'x:loadend'];
        const ok = JSON.stringify(evs) === JSON.stringify(want);
        return { ok, detail: ok ? '' : JSON.stringify(evs) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '9 removeEventListener removes the progress listener',
    src: `(async () => {
      try {
        const evs = await new Promise((resolve) => {
          const x = new XMLHttpRequest();
          const up = x.upload;
          const seen = [];
          const onProgress = () => seen.push('u:progress');
          up.addEventListener('progress', onProgress);
          up.removeEventListener('progress', onProgress);
          up.addEventListener('load', () => seen.push('u:load'));
          x.addEventListener('loadend', () => { seen.push('x:loadend'); resolve(seen); });
          x.open('POST', '/echo');
          x.send('hello');
        });
        const ok = JSON.stringify(evs) === JSON.stringify(['u:load', 'x:loadend']);
        return { ok, detail: ok ? '' : JSON.stringify(evs) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '10 {once:true} progress fires once across two sends on the SAME XHR',
    src: `(async () => {
      try {
        const counts = { progress: 0, load: 0 };
        const x = new XMLHttpRequest();
        const up = x.upload;
        up.addEventListener('progress', () => { counts.progress += 1; }, { once: true });
        up.addEventListener('load', () => { counts.load += 1; });
        const sendOnce = () => new Promise((resolve) => {
          x.addEventListener('loadend', () => resolve(), { once: true });
          x.open('POST', '/echo');
          x.send('hi');
        });
        await sendOnce();
        await sendOnce();
        const ok = counts.progress === 1 && counts.load === 2;
        return { ok, detail: ok ? '' : JSON.stringify(counts) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '11 upload.dispatchEvent(new ProgressEvent) sees 3/10, returns true',
    src: `(async () => {
      try {
        const x = new XMLHttpRequest();
        const up = x.upload;
        let got = null;
        up.addEventListener('progress', (e) => { got = [e.loaded, e.total, e.lengthComputable, e instanceof ProgressEvent, e.target === up]; });
        const ret = up.dispatchEvent(new ProgressEvent('progress', { loaded: 3, total: 10 }));
        const ok = ret === true && JSON.stringify(got) === JSON.stringify([3, 10, false, true, true]);
        return { ok, detail: ok ? '' : 'ret=' + ret + ' got=' + JSON.stringify(got) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '12 standalone ProgressEvent getters 1/2/true, loaded read-only, defaults 0/0/false',
    src: `(async () => {
      try {
        const e = new ProgressEvent('progress', { loaded: 1, total: 2, lengthComputable: true });
        const d = new ProgressEvent('load');
        e.loaded = 99;
        const ok = e.loaded === 1 && e.total === 2 && e.lengthComputable === true
          && d.loaded === 0 && d.total === 0 && d.lengthComputable === false
          && e instanceof ProgressEvent && e instanceof Event && e.type === 'progress';
        return { ok, detail: ok ? '' : 'loaded=' + e.loaded + ' total=' + e.total + ' lc=' + e.lengthComputable + ' d=' + d.loaded + '/' + d.total + '/' + d.lengthComputable };
      } catch (e2) { return { ok: false, detail: 'threw ' + e2.name + ': ' + e2.message }; }
    })()`,
  },
  {
    name: '13 cross-origin GET + upload progress listener -> preflight seen (load-only too)',
    src: `(async () => {
      try {
        const go = (path, setup) => new Promise((resolve, reject) => {
          const x = new XMLHttpRequest();
          const up = x.upload;
          setup(up);
          x.onload = () => resolve('load');
          x.onerror = () => reject(new Error('xhr error'));
          x.open('GET', ${JSON.stringify(xOrigin)} + path);
          x.send();
        });
        const count = async (path) => { const r = await fetch(${JSON.stringify(xOrigin)} + '/__count?path=' + path); return r.json(); };
        await go('/x13', (up) => up.addEventListener('progress', () => {}));
        const c1 = await count('/x13');
        await go('/x13b', (up) => up.addEventListener('load', () => {}));
        const c2 = await count('/x13b');
        const ok = c1.options >= 1 && c1.get >= 1 && c2.options >= 1 && c2.get >= 1;
        return { ok, detail: ok ? '' : 'x13=' + JSON.stringify(c1) + ' x13b=' + JSON.stringify(c2) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '14 cross-origin GET WITHOUT upload listener -> NO preflight',
    src: `(async () => {
      try {
        await new Promise((resolve, reject) => {
          const x = new XMLHttpRequest();
          x.onload = () => resolve();
          x.onerror = () => reject(new Error('xhr error'));
          x.open('GET', ${JSON.stringify(xOrigin)} + '/x14');
          x.send();
        });
        const r = await fetch(${JSON.stringify(xOrigin)} + '/__count?path=/x14');
        const c = await r.json();
        const ok = c.options === 0 && c.get >= 1;
        return { ok, detail: ok ? '' : JSON.stringify(c) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '15 upload on fresh XHR same object, pre-open() listeners fire',
    src: `(async () => {
      try {
        const x = new XMLHttpRequest();
        const u1 = x.upload;
        const u2 = x.upload;
        const same = u1 === u2;
        const evs = await new Promise((resolve) => {
          const seen = [];
          u1.addEventListener('progress', (e) => seen.push('u:progress:' + e.loaded + '/' + e.total + '/' + e.lengthComputable));
          u1.addEventListener('loadend', () => { seen.push('u:loadend'); });
          x.addEventListener('loadend', () => { seen.push('x:loadend'); resolve(seen); });
          x.open('POST', '/echo');
          x.send('hi');
        });
        const ok = same && JSON.stringify(evs) === JSON.stringify(['u:progress:2/2/true', 'u:loadend', 'x:loadend']);
        return { ok, detail: ok ? '' : 'same=' + same + ' evs=' + JSON.stringify(evs) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '16 upload onerror property fires on network error',
    src: `(async () => {
      try {
        const seen = await new Promise((resolve) => {
          const x = new XMLHttpRequest();
          const up = x.upload;
          const out = [];
          up.onerror = () => out.push('u:error');
          x.onerror = () => out.push('x:error');
          x.onloadend = () => { out.push('x:loadend'); resolve(out); };
          x.open('POST', 'http://127.0.0.1:1/x');
          x.send('hello');
        });
        const ok = JSON.stringify(seen) === JSON.stringify(['u:error', 'x:error', 'x:loadend']);
        return { ok, detail: ok ? '' : JSON.stringify(seen) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '17 upload.onprogress = fn alone (no addEventListener) -> preflight seen',
    src: `(async () => {
      try {
        await new Promise((resolve, reject) => {
          const x = new XMLHttpRequest();
          x.upload.onprogress = () => {};
          x.onload = () => resolve();
          x.onerror = () => reject(new Error('xhr error'));
          x.open('GET', ${JSON.stringify(xOrigin)} + '/x17');
          x.send();
        });
        const r = await fetch(${JSON.stringify(xOrigin)} + '/__count?path=/x17');
        const c = await r.json();
        const ok = c.options >= 1 && c.get >= 1;
        return { ok, detail: ok ? '' : JSON.stringify(c) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
];

const results = [];
const check = (name, bidi, cdp) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail });
  console.error(`[xhr-upload] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M168 gate.)
async function startBoth() {
  const server = spawn(veyraBin, ['both', '--cdp-port', '0', '--bidi-port', '0'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let serverErr = '';
  server.stderr.on('data', (d) => { serverErr += d.toString(); });
  const urls = await new Promise((resolve, reject) => {
    const found = {};
    const timer = setTimeout(
      () => reject(new Error(`server did not print both ws URLs in 10s: ${serverErr}`)),
      10_000,
    );
    server.stdout.on('data', (chunk) => {
      for (const line of chunk.toString().split('\n')) {
        const m = line.match(/webSocketDebuggerUrl: (ws:\/\/127\.0\.0\.1:\d+\/\S*)/);
        if (!m) continue;
        const url = m[1];
        if (url.includes('/devtools/browser/')) found.cdp = url;
        else if (/\/session\//.test(url)) found.bidi = url;
        if (found.cdp && found.bidi) { clearTimeout(timer); resolve(found); }
      }
    });
    server.on('exit', (c) => {
      clearTimeout(timer);
      reject(new Error(`server exited early with code ${c}: ${serverErr}`));
    });
  });
  const cdpPort = Number(new URL(urls.cdp).port);
  return { server, cdpWs: urls.cdp, bidiWs: urls.bidi, cdpPort };
}

let code = 0;
let server = null;
let bidiBrowser = null;
let cdpBrowser = null;
try {
  const both = await startBoth();
  server = both.server;

  // Puppeteer over BiDi owns the main tab; Playwright over
  // CDP attaches to that same tab.
  bidiBrowser = await puppeteer.connect({ browserWSEndpoint: both.bidiWs, protocol: 'webDriverBiDi' });
  const page = await bidiBrowser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(`${origin}/blank`, { timeout: 15_000 });

  cdpBrowser = await chromium.connectOverCDP(`http://127.0.0.1:${both.cdpPort}`, { timeout: 10_000 });
  const cdpCtx = cdpBrowser.contexts()[0] ?? (await cdpBrowser.newContext());
  const cdpPage = cdpCtx.pages().find((p) => p.url().includes('/blank'));
  if (!cdpPage) throw new Error(`Playwright CDP did not list the BiDi tab; pages: ${JSON.stringify(cdpCtx.pages().map((p) => p.url()))}`);
  cdpPage.setDefaultTimeout(30_000);

  // One evaluate per driver; a snippet that throws at the
  // driver level (not inside the snippet) is a failure with
  // the driver error as the detail. Checks with a `want`
  // array compare the snippet's `evs` against it.
  const runOne = async (pg, c) => {
    try {
      const r = await pg.evaluate(c.src);
      if (!r || typeof r !== 'object' || !('ok' in r)) {
        return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
      }
      if (c.want !== undefined) {
        if (r.ok !== true || !Array.isArray(r.evs)) {
          return { ok: false, detail: `no evs: ${JSON.stringify(r)}` };
        }
        const ok = JSON.stringify(r.evs) === JSON.stringify(c.want);
        return ok ? { ok: true } : { ok: false, detail: `evs=${JSON.stringify(r.evs)} want=${JSON.stringify(c.want)}` };
      }
      return r;
    } catch (e) {
      return { ok: false, detail: `driver threw: ${e.message}` };
    }
  };

  for (const c of CHECKS) {
    const bidi = await runOne(page, c);
    const cdp = await runOne(cdpPage, c);
    check(c.name, bidi, cdp);
  }
} catch (error) {
  console.error(`[xhr-upload] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  const raceClose = (p) => Promise.race([p.catch(() => {}), sleep(5000)]);
  if (cdpBrowser) await raceClose(cdpBrowser.close());
  if (bidiBrowser) await raceClose(bidiBrowser.disconnect());
  if (server && server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
  xorigin.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
