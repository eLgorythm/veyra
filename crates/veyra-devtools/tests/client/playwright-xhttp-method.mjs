// Gate (T-05, CDP twin): xhttp-method — Playwright-owned tab twin of
// puppeteer-xhttp-method-bidi.mjs. Fixture + CHECKS copied verbatim from the BiDi gate
// (which runs both drivers internally via `veyra both`); this twin
// proves the surface through Playwright CDP alone.
// Build 20 tes re-run 7 (El 2026-12-10), T-05 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node playwright-xhttp-method.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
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
const check = (name, r, discriminating) => {
  const ok = r?.ok === true;
  const detail = ok ? '' : JSON.stringify(r);
  results.push({ name, ok, detail, discriminating });
  console.error(`[xhttp-method] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
};

let code = 0;
let server = null;
let browser = null;
try {
  server = spawn(veyraBin, ['devtools', '--port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  let serverOut = ''; let serverErr = '';
  server.stdout.on('data', (d) => { serverOut += d; });
  server.stderr.on('data', (d) => { serverErr += d; });
  const cdpPort = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no port in 10s: ${serverErr}`)), 10_000);
    const probe = () => {
      const m = serverOut.match(/listening on 127\.0\.0\.1:(\d+)/);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); } else setTimeout(probe, 50);
    };
    probe();
  });
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`, { timeout: 10_000 });
  const page = await browser.newPage();
  page.setDefaultTimeout(30_000);
  await page.goto(`${origin}/blank`, { timeout: 30_000 });
  const runOne = async (pg, c) => {
    try {
      const r = await pg.evaluate(typeof c === 'string' ? c : c.src);
      if (!r || typeof r !== 'object' || !('ok' in r)) {
        return { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
      }
      return r;
    } catch (e) {
      return { ok: false, detail: `driver threw: ${e.message}` };
    }
  };
  for (const c of CHECKS) {
    check(c.name, await runOne(page, c));
  }
} catch (error) {
  console.error(`[xhttp-method] ERROR ${error?.message ?? error}`);
  code = 1;
} finally {
  if (browser) await Promise.race([browser.close().catch(() => {}), sleep(5000)]);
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
