// M168 gate — conditional `X-HTTP-Method*` forbidden rule + cache-hit
// `redirected === false` (chain item 12).
//
// One `veyra both` process (debug binary, ephemeral ports,
// URLs read from stdout, never assumed), driven by Puppeteer
// BiDi + Playwright CDP on the SAME tab (`context.newCDPSession`
// page, M148): every check runs its snippet via BOTH drivers
// and passes only when both agree. Local HTTP fixtures
// in-script (M146/M165 pattern): main origin serves `/blank`
// (page), `/echo-headers` (returns received request headers as
// JSON, `no-store`), `/final` (200, `cache-control: max-age=60`,
// body `v1`), `/redir` (301 → `/final`, `no-store` on the 301
// so every fetch follows a real network redirect), `/reval`
// (200, `cache-control: max-age=0`, `ETag: "r1"`; 304 on
// `If-None-Match: "r1"`), `/reval-redir` (301 → `/reval`).
//
// Checks (17): Part A — XHR set-time via `/echo-headers`
// (1) `X-HTTP-Method-Override: TRACE` → ABSENT;
// (2) `...: trace` (lowercase) → ABSENT;
// (3) `...: CONNECT` → ABSENT; (4) `...: TRACK` → ABSENT;
// (5) `...: DELETE` → PRESENT;
// (6) `...: GET, TRACE` → ABSENT (one forbidden value poisons
// the whole header); (7) `...: FOO` → PRESENT;
// (8) `X-HTTP-Method: TRACE` → ABSENT (second name);
// (9) `X-Method-Override: TRACE` → ABSENT (third name);
// (10) `X-HTTP-Method-Override: "TRACE"` (quoted) → PRESENT —
// LIVE-TEXT CORRECTION of the plan: Fetch §2.2.2 "get, decode,
// and split" KEEPS the quotes (its example is `A: "1,2", 3` →
// « `"1,2"`, `"3"` »), so the parsed method is `"TRACE"`,
// not a forbidden method. The plan asserted ABSENT; the live
// spec text says PRESENT. (11) fetch() init
// `X-HTTP-Method-Override: TRACE` → ABSENT; (12) fetch() init
// `...: DELETE` → PRESENT; (13) control: XHR `Cookie: x` →
// ABSENT (old name-only behavior); (14) control: XHR
// `X-Custom: 1` → PRESENT. Part B — cache-hit `redirected`
// (15) `fetch('/final')` twice → 2nd from cache,
// `redirected === false`, body `v1`; (16) `fetch('/redir')` →
// `redirected === true`, body `v1`; (17) `fetch('/reval')`
// twice (2nd revalidates → 304) → `redirected === false`,
// body `v1`.
//
// Check 18 (plan §2: `fetch('/reval-redir')` twice → 304 via
// redirect → `redirected === true`) is DROPPED, not faked: the
// builder's probe against the M167 binary proved the engine
// NEVER revalidates a redirect target (revalidate headers are
// computed once for the original URL and cleared after the
// first send), so redirect-then-304 cannot occur. The
// `/reval-redir` route stays as the fixture for that documented
// follow-up (eval §5). Negctl vs the M167 binary: 9/17,
// failing {1,2,3,4,6,8,9,11} (the three names pass through
// unfiltered on M167; check 10 PASSES on M167 because the
// quoted value is sent by both trees).
//
// Summary JSON on stdout, per-check lines on stderr, exit 0/1,
// all checks run even if an earlier one fails (every evaluate
// total, try/catch — M157 gate-totality).
//
// Usage: node puppeteer-xhttp-method-bidi.mjs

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
  } else if (p === '/echo-headers') {
    res.writeHead(200, { 'content-type': 'application/json', ...noStore });
    res.end(JSON.stringify(req.headers));
  } else if (p === '/final') {
    res.writeHead(200, { 'content-type': 'text/plain', 'cache-control': 'max-age=60' });
    res.end('v1');
  } else if (p === '/redir') {
    res.writeHead(301, { location: '/final', ...noStore });
    res.end();
  } else if (p === '/reval') {
    if (req.headers['if-none-match'] === '"r1"') {
      res.writeHead(304, { 'cache-control': 'max-age=0', etag: '"r1"' });
      res.end();
    } else {
      res.writeHead(200, { 'content-type': 'text/plain', 'cache-control': 'max-age=0', etag: '"r1"' });
      res.end('v1');
    }
  } else if (p === '/reval-redir') {
    // Fixture for the documented check-18 follow-up (eval §5):
    // the engine never revalidates a redirect target, so no
    // gate check exercises this route yet.
    res.writeHead(301, { location: '/reval', ...noStore });
    res.end();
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

// Part A, XHR set-time: set the header, GET /echo-headers,
// assert the server saw it (PRESENT, exact value) or not
// (ABSENT). Node lowercases all header names in req.headers.
const xhrCheck = (num, name, value, expectPresent) => ({
  name: `${num} XHR ${name}: ${JSON.stringify(value)} -> ${expectPresent ? 'PRESENT' : 'ABSENT'}`,
  src: `(async () => {
    try {
      const h = await new Promise((resolve, reject) => {
        const x = new XMLHttpRequest();
        x.onload = () => { try { resolve(JSON.parse(x.responseText)); } catch (e) { reject(e); } };
        x.onerror = () => reject(new Error('xhr error status=' + x.status));
        x.open('GET', '/echo-headers');
        x.setRequestHeader(${JSON.stringify(name)}, ${JSON.stringify(value)});
        x.send();
      });
      const key = ${JSON.stringify(name.toLowerCase())};
      const seen = h[key];
      const ok = ${expectPresent ? `seen === ${JSON.stringify(value)}` : 'seen === undefined'};
      return { ok, detail: ok ? '' : 'echo ' + key + '=' + JSON.stringify(seen) };
    } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
  })()`,
});

// Part A, fetch() init headers: same assertion, via fetch.
const fetchCheck = (num, name, value, expectPresent) => ({
  name: `${num} fetch() init ${name}: ${JSON.stringify(value)} -> ${expectPresent ? 'PRESENT' : 'ABSENT'}`,
  src: `(async () => {
    try {
      const r = await fetch('/echo-headers', { headers: { ${JSON.stringify(name)}: ${JSON.stringify(value)} } });
      const h = await r.json();
      const key = ${JSON.stringify(name.toLowerCase())};
      const seen = h[key];
      const ok = ${expectPresent ? `seen === ${JSON.stringify(value)}` : 'seen === undefined'};
      return { ok, detail: ok ? '' : 'echo ' + key + '=' + JSON.stringify(seen) };
    } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
  })()`,
});

const CHECKS = [
  xhrCheck(1, 'X-HTTP-Method-Override', 'TRACE', false),
  xhrCheck(2, 'X-HTTP-Method-Override', 'trace', false),
  xhrCheck(3, 'X-HTTP-Method-Override', 'CONNECT', false),
  xhrCheck(4, 'X-HTTP-Method-Override', 'TRACK', false),
  xhrCheck(5, 'X-HTTP-Method-Override', 'DELETE', true),
  xhrCheck(6, 'X-HTTP-Method-Override', 'GET, TRACE', false),
  xhrCheck(7, 'X-HTTP-Method-Override', 'FOO', true),
  xhrCheck(8, 'X-HTTP-Method', 'TRACE', false),
  xhrCheck(9, 'X-Method-Override', 'TRACE', false),
  // Check 10: quoted "TRACE" is SENT — get/decode/split keeps
  // the quotes, so the parsed method is `"TRACE"`, not a
  // forbidden method (Fetch §2.2.2, live .bs text 2026-12-06).
  xhrCheck(10, 'X-HTTP-Method-Override', '"TRACE"', true),
  fetchCheck(11, 'X-HTTP-Method-Override', 'TRACE', false),
  fetchCheck(12, 'X-HTTP-Method-Override', 'DELETE', true),
  xhrCheck(13, 'Cookie', 'x', false),
  xhrCheck(14, 'X-Custom', '1', true),
  {
    name: '15 fetch(/final) twice -> 2nd from cache, redirected false, body v1',
    src: `(async () => {
      try {
        const r1 = await fetch('/final');
        const t1 = await r1.text();
        const r2 = await fetch('/final');
        const t2 = await r2.text();
        const ok = r1.redirected === false && t1 === 'v1' && r2.redirected === false && t2 === 'v1';
        return { ok, detail: ok ? '' : 'r1.redir=' + r1.redirected + ' t1=' + JSON.stringify(t1) + ' r2.redir=' + r2.redirected + ' t2=' + JSON.stringify(t2) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '16 fetch(/redir) -> redirected true, body v1',
    src: `(async () => {
      try {
        const r = await fetch('/redir');
        const t = await r.text();
        const ok = r.redirected === true && t === 'v1';
        return { ok, detail: ok ? '' : 'redir=' + r.redirected + ' t=' + JSON.stringify(t) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
  {
    name: '17 fetch(/reval) twice -> 2nd revalidates 304, redirected false, body v1',
    src: `(async () => {
      try {
        const r1 = await fetch('/reval');
        const t1 = await r1.text();
        const r2 = await fetch('/reval');
        const t2 = await r2.text();
        const ok = r1.redirected === false && t1 === 'v1' && r2.redirected === false && t2 === 'v1';
        return { ok, detail: ok ? '' : 'r1.redir=' + r1.redirected + ' t1=' + JSON.stringify(t1) + ' r2.redir=' + r2.redirected + ' t2=' + JSON.stringify(t2) };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`,
  },
];

const results = [];
const check = (name, bidi, cdp) => {
  const ok = bidi?.ok === true && cdp?.ok === true;
  const detail = ok ? '' : `bidi=${JSON.stringify(bidi)} cdp=${JSON.stringify(cdp)}`;
  results.push({ name, ok, detail });
  console.error(`[xhttp-method] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

// Spawn `veyra both` on ephemeral ports; read both endpoint
// URLs from stdout (never assume ports). (M122 combined-gate
// shape, copied from the M167 gate.)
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
  console.error(`[xhttp-method] ERROR ${error?.message ?? error}`);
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
