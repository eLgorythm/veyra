// M167 gate — `bodyUsed` tracking (chain item 11).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet via BOTH drivers
// and passes only when both agree. Local HTTP fixtures
// in-script (M146/M165 pattern): main origin serves `/blank`
// (page), `/text` (plain body), `/json` (JSON body),
// `/badjson` (invalid JSON); a second origin serves
// `/allow.json` for the opaque `no-cors` check.
//
// Checks (14): (1) fresh response `bodyUsed === false`;
// (2) `'bodyUsed' in r` + `typeof r.bodyUsed === 'boolean'`;
// (3) assigning `r.bodyUsed = true` does not stick; (4)
// `text()` resolves with the body AND `bodyUsed` is `true`
// after; (5) `text()` twice → second rejects `TypeError`
// (message contains "already used"); (6) `json()` after
// `text()` → rejects `TypeError`; (7) `json()` resolves on a
// JSON body AND `bodyUsed` is `true` after; (8) `json()` twice
// → second rejects `TypeError`; (9) `text()` after `json()` →
// rejects `TypeError`; (10) `json()` on invalid JSON → rejects
// `SyntaxError` (NOT `TypeError`) AND `bodyUsed` is `true`
// after (consume happens before parsing, Fetch §5.3); (11)
// `clone()` before consume works; clone's `bodyUsed` is
// `false`, original's still `false`, `text()` on the original
// still resolves; (12) `text()` on the clone resolves; the
// ORIGINAL's `bodyUsed` is still `false` (clone independence);
// (13) `clone()` after `text()` → throws `TypeError`
// synchronously (Fetch §5.5 `clone()` step 1 — closes the
// deviation the M152 eval §5.2 recorded); (14) opaque
// response (`fetch` cross-origin `no-cors`): `text()` resolves
// `""` AND `bodyUsed` stays `false` (null-body rule, Fetch
// §5.3 consume-body step 5); `clone()` on the opaque
// response works.
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-bodyused-bidi.mjs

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
  } else if (p === '/text') {
    res.writeHead(200, { 'content-type': 'text/plain', ...noStore });
    res.end('hello body');
  } else if (p === '/json') {
    res.writeHead(200, { 'content-type': 'application/json', ...noStore });
    res.end('{"a":1}');
  } else if (p === '/badjson') {
    res.writeHead(200, { 'content-type': 'text/plain', ...noStore });
    res.end('not json{');
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

// Second origin (different port) for the opaque check —
// deliberately NO `Access-Control-Allow-Origin` header.
const cross = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/allow.json') {
    res.writeHead(200, { 'content-type': 'application/json', ...noStore });
    res.end('{"ok":true}');
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => cross.listen(0, '127.0.0.1', resolve));
const X = `http://127.0.0.1:${cross.address().port}`;

// Each check is a snippet string evaluated in the page; it
// returns { ok, detail } and never throws (total by
// construction). NOTE: `\\n` inside a snippet is a newline
// escape IN THE SNIPPET — write it doubled in this file.
const CHECKS = [
  {
    name: '1 fresh response bodyUsed is false',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        const ok = r.bodyUsed === false;
        return { ok, detail: ok ? '' : 'bodyUsed=' + r.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '2 bodyUsed in r + typeof boolean',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        const ok = ('bodyUsed' in r) && typeof r.bodyUsed === 'boolean';
        return { ok, detail: ok ? '' : 'in=' + ('bodyUsed' in r) + ' typeof=' + typeof r.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '3 assigning bodyUsed does not stick',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        try { r.bodyUsed = true; } catch (e) { /* strict mode may throw — still not stuck */ }
        const ok = r.bodyUsed === false;
        return { ok, detail: ok ? '' : 'bodyUsed=' + r.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '4 text() resolves + bodyUsed true after',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        const t = await r.text();
        const ok = t === 'hello body' && r.bodyUsed === true;
        return { ok, detail: ok ? '' : 't=' + JSON.stringify(t) + ' bodyUsed=' + r.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '5 second text() rejects TypeError already used',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        await r.text();
        try {
          await r.text();
          return { ok: false, detail: 'second text() resolved unexpectedly' };
        } catch (e) {
          const ok = e instanceof TypeError && String(e.message).includes('already used');
          return { ok, detail: ok ? '' : 'second text() rejected with ' + e.name + ': ' + e.message };
        }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '6 json() after text() rejects TypeError',
    src: `(async () => {
      try {
        const r = await fetch('/json');
        await r.text();
        try {
          await r.json();
          return { ok: false, detail: 'json() after text() resolved unexpectedly' };
        } catch (e) {
          const ok = e instanceof TypeError && String(e.message).includes('already used');
          return { ok, detail: ok ? '' : 'json() rejected with ' + e.name + ': ' + e.message };
        }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '7 json() resolves + bodyUsed true after',
    src: `(async () => {
      try {
        const r = await fetch('/json');
        const j = await r.json();
        const ok = j && j.a === 1 && r.bodyUsed === true;
        return { ok, detail: ok ? '' : 'j=' + JSON.stringify(j) + ' bodyUsed=' + r.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '8 second json() rejects TypeError already used',
    src: `(async () => {
      try {
        const r = await fetch('/json');
        await r.json();
        try {
          await r.json();
          return { ok: false, detail: 'second json() resolved unexpectedly' };
        } catch (e) {
          const ok = e instanceof TypeError && String(e.message).includes('already used');
          return { ok, detail: ok ? '' : 'second json() rejected with ' + e.name + ': ' + e.message };
        }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '9 text() after json() rejects TypeError',
    src: `(async () => {
      try {
        const r = await fetch('/json');
        await r.json();
        try {
          await r.text();
          return { ok: false, detail: 'text() after json() resolved unexpectedly' };
        } catch (e) {
          const ok = e instanceof TypeError && String(e.message).includes('already used');
          return { ok, detail: ok ? '' : 'text() rejected with ' + e.name + ': ' + e.message };
        }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '10 json() invalid JSON rejects SyntaxError + bodyUsed true',
    src: `(async () => {
      try {
        const r = await fetch('/badjson');
        try {
          await r.json();
          return { ok: false, detail: 'json() on invalid JSON resolved unexpectedly' };
        } catch (e) {
          const ok = e instanceof SyntaxError && !(e instanceof TypeError) && r.bodyUsed === true;
          return { ok, detail: ok ? '' : 'json() rejected with ' + e.name + ': ' + e.message + ' bodyUsed=' + r.bodyUsed };
        }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '11 clone() before consume works + original readable + clone unused',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        const c = r.clone();
        const t0 = await r.text();
        const ok = c.bodyUsed === false && r.bodyUsed === true && t0 === 'hello body' && c.status === r.status;
        return { ok, detail: ok ? '' : 'c.bodyUsed=' + c.bodyUsed + ' r.bodyUsed=' + r.bodyUsed + ' t0=' + JSON.stringify(t0) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '12 text() on clone resolves, original stays unused',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        const c = r.clone();
        const t1 = await c.text();
        const ok = t1 === 'hello body' && c.bodyUsed === true && r.bodyUsed === false;
        return { ok, detail: ok ? '' : 't1=' + JSON.stringify(t1) + ' c.bodyUsed=' + c.bodyUsed + ' r.bodyUsed=' + r.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '13 clone() after text() throws TypeError synchronously',
    src: `(async () => {
      try {
        const r = await fetch('/text');
        await r.text();
        try {
          r.clone();
          return { ok: false, detail: 'clone() after text() did not throw' };
        } catch (e) {
          const ok = e instanceof TypeError && String(e.message).includes('already used');
          return { ok, detail: ok ? '' : 'clone() threw ' + e.name + ': ' + e.message };
        }
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '14 opaque text() resolves empty + bodyUsed stays false + clone works',
    src: `(async () => {
      try {
        const r = await fetch(X_PLACEHOLDER + '/allow.json', { mode: 'no-cors' });
        const t = await r.text();
        const c = r.clone();
        const ok = r.type === 'opaque' && t === '' && r.bodyUsed === false
          && c.type === 'opaque' && c.bodyUsed === false;
        return { ok, detail: ok ? '' : 'type=' + r.type + ' t=' + JSON.stringify(t) + ' bodyUsed=' + r.bodyUsed + ' c.bodyUsed=' + c.bodyUsed };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
];

const results = [];
const check = (name, bidi, cdp) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail });
  console.error(`[bodyused] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M166 gate.)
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
    // The opaque check needs the cross-origin URL baked into
    // the snippet (it is not a page global).
    const src = c.src.replaceAll('X_PLACEHOLDER', JSON.stringify(X));
    const bidi = await runOne(page, src);
    const cdp = await runOne(cdpPage, src);
    check(c.name, bidi, cdp);
  }
} catch (error) {
  console.error(`[bodyused] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  const raceClose = (p) => Promise.race([p.catch(() => {}), sleep(5000)]);
  if (cdpBrowser) await raceClose(cdpBrowser.close());
  if (bidiBrowser) await raceClose(bidiBrowser.disconnect());
  if (server && server.exitCode === null) server.kill('SIGTERM');
  fixture.close();
  cross.close();
}

const failed = results.filter((r) => !r.ok);
console.log(JSON.stringify({
  ok: failed.length === 0 && code === 0,
  passed: results.filter((r) => r.ok).length,
  failed: failed.map((r) => r.name),
}));
if (failed.length > 0) code = 1;
process.exit(code);
