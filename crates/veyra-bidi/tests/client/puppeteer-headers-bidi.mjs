// M166 gate — `Headers` set / append / delete + constructor (chain item 10).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet via BOTH drivers
// and passes only when both agree. Local HTTP fixture in-script
// (M146/M165 pattern): `/blank` (page), `/plain` (header
// `X-Plain: yes`, for the immutable-guard + clone check),
// `/set-cookie` (two `Set-Cookie` headers), `/echo-headers`
// (JSON of the request headers the server saw).
//
// Checks (14): (1) `new Headers()` empty + instanceof +
// toStringTag + `Headers.length` 0; (2) record init (lowercase
// storage, sorted iteration); (3) sequence init, duplicate
// names combine with ", "; (4) Headers-init copy is
// independent; (5) `set` replaces all values; (6) `append`
// combines; (7) `delete` removes all; (8) invalid name →
// `TypeError`; (9) invalid value → `TypeError`; (10)
// `response.headers` mutations throw `TypeError` naming the
// `immutable` guard (all three) + `Response.clone()` keeps the
// headers; (11) `getSetCookie()` — two separate values, while
// `get('set-cookie')` COMBINES (live Fetch Standard §2.2 — the
// plan's §0.1.1 premise was wrong, the live text wins, see the
// eval §4); (12) iteration — keys/values/entries/for...of/
// forEach sorted, values combined, `set-cookie` one entry per
// value; (13) `fetch()` interop — a `Headers` init actually
// sends its headers (`read_init_headers` downcast); (14) case
// normalization end-to-end.
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-headers-bidi.mjs

import { spawn } from 'node:child_process';
import http from 'node:http';
import puppeteer from 'puppeteer-core';
import { chromium } from 'playwright-core';

const veyraBin = process.env.VEYRA_BIN || new URL(
  '../../../../target/debug/veyra',
  import.meta.url,
).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const p = url.pathname;
  const noStore = { 'cache-control': 'no-store' };
  if (p === '/blank') {
    res.writeHead(200, { 'content-type': 'text/html', ...noStore });
    res.end('<!doctype html><title>Blank</title><body>BLANK</body>');
  } else if (p === '/plain') {
    res.writeHead(200, { 'content-type': 'text/html', 'x-plain': 'yes', ...noStore });
    res.end('<!doctype html><title>Plain</title><body>PLAIN</body>');
  } else if (p === '/set-cookie') {
    res.writeHead(200, {
      'content-type': 'text/html',
      'set-cookie': ['a=1; Path=/', 'b=2; Path=/'],
      ...noStore,
    });
    res.end('<!doctype html><title>Cookies</title><body>COOKIES</body>');
  } else if (p === '/echo-headers') {
    res.writeHead(200, { 'content-type': 'application/json', ...noStore });
    res.end(JSON.stringify(req.headers));
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

// Each check is a snippet string evaluated in the page; it
// returns { ok, detail } and never throws (total by
// construction). NOTE: `\\n` inside a snippet is a newline
// escape IN THE SNIPPET — write it doubled in this file.
const CHECKS = [
  {
    name: '1 empty ctor + instanceof + toStringTag + length 0',
    src: `(() => {
      try {
        const h = new Headers();
        const ok = h.get('x') === null && h.has('x') === false && [...h].length === 0
          && h instanceof Headers && Object.prototype.toString.call(h) === '[object Headers]'
          && Headers.length === 0 && typeof h.set === 'function' && typeof h.append === 'function'
          && typeof h.delete === 'function' && typeof h.getSetCookie === 'function';
        return { ok, detail: ok ? '' : 'empty/instance checks failed' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '2 record init lowercases + sorts',
    src: `(() => {
      try {
        const h = new Headers({ 'X-Foo': 'bar', 'Content-Type': 'text/html' });
        const entries = [...h];
        const ok = h.get('x-foo') === 'bar' && h.get('X-FOO') === 'bar'
          && entries.length === 2 && entries[0][0] === 'content-type' && entries[1][0] === 'x-foo';
        return { ok, detail: ok ? '' : JSON.stringify(entries) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '3 sequence init combines duplicates',
    src: `(() => {
      try {
        const h = new Headers([['X-A', '1'], ['X-A', '2']]);
        const ok = h.get('x-a') === '1, 2';
        return { ok, detail: ok ? '' : JSON.stringify(h.get('x-a')) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '4 Headers-init copy is independent',
    src: `(() => {
      try {
        const a = new Headers([['x', '1']]);
        const b = new Headers(a);
        b.set('x', '2');
        const ok = a.get('x') === '1' && b.get('x') === '2';
        return { ok, detail: ok ? '' : 'a=' + a.get('x') + ' b=' + b.get('x') };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '5 set replaces all values',
    src: `(() => {
      try {
        const h = new Headers();
        h.append('x-a', '1'); h.append('x-a', '2'); h.set('x-a', '3');
        const ok = h.get('x-a') === '3' && [...h].filter(([k]) => k === 'x-a').length === 1;
        return { ok, detail: ok ? '' : JSON.stringify([...h]) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '6 append combines with comma-space',
    src: `(() => {
      try {
        const h = new Headers();
        h.append('x-b', '1'); h.append('x-b', '2');
        const ok = h.get('x-b') === '1, 2';
        return { ok, detail: ok ? '' : JSON.stringify(h.get('x-b')) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '7 delete removes all',
    src: `(() => {
      try {
        const h = new Headers([['x-a', '1'], ['x-a', '2'], ['x-b', '3']]);
        h.delete('x-a');
        const ok = h.get('x-a') === null && h.has('x-a') === false
          && ![...h].some(([k]) => k === 'x-a') && h.get('x-b') === '3';
        return { ok, detail: ok ? '' : JSON.stringify([...h]) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '8 invalid name throws TypeError',
    src: `(() => {
      try {
        const h = new Headers();
        const throws = (fn) => { try { fn(); return false; } catch (e) { return e instanceof TypeError; } };
        const ok = throws(() => h.set('Bad Name', 'v')) && throws(() => h.append('Bad Name', 'v'))
          && throws(() => h.delete('Bad Name')) && throws(() => h.get('Bad Name'))
          && throws(() => h.set('', 'v')) && throws(() => new Headers({ 'Bad Name': 'v' }));
        return { ok, detail: ok ? '' : 'some invalid-name call did not throw TypeError' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '9 invalid value throws TypeError',
    src: `(() => {
      try {
        const h = new Headers();
        const throws = (fn) => { try { fn(); return false; } catch (e) { return e instanceof TypeError; } };
        const ok = throws(() => h.set('x', 'a\\nb')) && throws(() => h.append('x', 'a\\nb'))
          && throws(() => new Headers([['x', 'a\\nb']]));
        return { ok, detail: ok ? '' : 'some invalid-value call did not throw TypeError' };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '10 response.headers immutable + clone keeps headers',
    src: `(async () => {
      try {
        const r = await fetch('/plain');
        const got = r.headers.get('x-plain');
        const bad = [];
        for (const m of ['set', 'append', 'delete']) {
          try {
            if (m === 'delete') r.headers.delete('x-plain'); else r.headers[m]('x-new', '1');
            bad.push(m + ':no-throw');
          } catch (e) {
            if (!(e instanceof TypeError) || !String(e.message).includes('immutable')) bad.push(m + ':wrong:' + e.name + ':' + e.message);
          }
        }
        const c = r.clone();
        const cloneOk = c.headers.get('x-plain') === 'yes' && c !== r && c.headers !== r.headers && c.status === r.status;
        const ok = got === 'yes' && bad.length === 0 && cloneOk;
        return { ok, detail: ok ? '' : 'got=' + got + ' mut=' + JSON.stringify(bad) + ' cloneOk=' + cloneOk };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '11 getSetCookie stripped from fetch (M200 A200-H1; was separate+combined)',
    src: `(async () => {
      try {
        const r = await fetch('/set-cookie');
        const sc = r.headers.getSetCookie();
        const combined = r.headers.get('set-cookie');
        const ok = Array.isArray(sc) && sc.length === 0 && combined === null;
        return { ok, detail: ok ? '' : 'sc=' + JSON.stringify(sc) + ' combined=' + JSON.stringify(combined) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '12 iteration sorted + combined, set-cookie per value',
    src: `(() => {
      try {
        const h = new Headers();
        h.append('z-last', '1'); h.append('a-first', '2'); h.append('m-mid', '3'); h.append('a-first', '4');
        h.append('set-cookie', 's=1'); h.append('set-cookie', 's=2');
        const keys = [...h.keys()];
        const values = [...h.values()];
        const entries = [...h.entries()];
        const forOf = [...h];
        const seen = [];
        h.forEach((v, k) => seen.push([k, v]));
        const wantKeys = ['a-first', 'm-mid', 'set-cookie', 'set-cookie', 'z-last'];
        const wantValues = ['2, 4', '3', 's=1', 's=2', '1'];
        const wantEntries = wantKeys.map((k, i) => [k, wantValues[i]]);
        const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);
        const ok = eq(keys, wantKeys) && eq(values, wantValues) && eq(entries, wantEntries) && eq(forOf, wantEntries) && eq(seen, wantEntries);
        return { ok, detail: ok ? '' : 'keys=' + JSON.stringify(keys) + ' values=' + JSON.stringify(values) + ' entries=' + JSON.stringify(entries) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '13 fetch sends Headers init',
    src: `(async () => {
      try {
        const r = await fetch('/echo-headers', { headers: new Headers([['X-Test', 'yes']]) });
        const j = await r.json();
        const ok = j['x-test'] === 'yes';
        return { ok, detail: ok ? '' : JSON.stringify(j) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '14 case normalization end-to-end',
    src: `(() => {
      try {
        const h = new Headers();
        h.set('X-MiXeD', 'v');
        const entries = [...h];
        const ok = entries.length === 1 && entries[0][0] === 'x-mixed' && entries[0][1] === 'v'
          && h.get('X-MIXED') === 'v' && h.has('x-mixed');
        return { ok, detail: ok ? '' : JSON.stringify(entries) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
];

const results = [];
const check = (name, bidi, cdp) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail });
  console.error(`[headers] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M165 gate.)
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
  // the driver error as the detail.
  const runOne = async (pg, src) => {
    try {
      const r = await pg.evaluate(src);
      if (r && typeof r === 'object' && 'ok' in r) return r;
      return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
    } catch (e) {
      return { ok: false, detail: `driver threw: ${e.message}` };
    }
  };

  for (const c of CHECKS) {
    const bidi = await runOne(page, c.src);
    const cdp = await runOne(cdpPage, c.src);
    check(c.name, bidi, cdp);
  }
} catch (error) {
  console.error(`[headers] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  const raceClose = (p) => Promise.race([p.catch(() => {}), sleep(5000)]);
  if (cdpBrowser) await raceClose(cdpBrowser.close());
  if (bidiBrowser) await raceClose(bidiBrowser.disconnect());
  if (server && server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
