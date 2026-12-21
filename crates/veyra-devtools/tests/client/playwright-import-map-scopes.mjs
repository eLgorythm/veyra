// Gate (T-05, CDP twin): import-map-scopes — Playwright-owned tab twin of
// puppeteer-import-map-scopes-bidi.mjs. Fixture + CHECKS copied verbatim from the BiDi gate
// (which runs both drivers internally via `veyra both`); this twin
// proves the surface through Playwright CDP alone.
// Build 20 tes re-run 7 (El 2026-12-10), T-05 in
// docs/TESTING_GAPS_PROPOSED_RERUN7.md.
// Usage: node playwright-import-map-scopes.mjs
import http from 'node:http';
import { spawn } from 'node:child_process';
import { chromium } from 'playwright-core';
const veyraBin = process.env.VEYRA_BIN || new URL('../../../../target/debug/veyra', import.meta.url).pathname;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));


const importMap = JSON.stringify({
  imports: {
    a: './top-a.js',
    b: './top-b.js',
    c: './top-c.js',
    x: './top-x.js',
    y: './top-y.js',
    'lib/': './top-lib/',
    'my-lib': './lib.js',
  },
  scopes: {
    '/scope2/': { a: './scope2-a.js', x: null, y: null },
    '/scope2/scope3/': {
      b: './scope3-b.js',
      'lib/': './scope3-lib/',
      'lib/deep/': './scope3-deep/',
      y: './scope3-y.js',
    },
    '/scope2/exact.mjs': { a: './exact-a.js' },
    'data:text/javascript,x': { 'only-in-bad-scope': './bad-scope.js' },
    '/badvalue/': 'not-an-object',
  },
});
const pageHtml = `<!DOCTYPE html><html><head><script type="importmap">${importMap}</script><title>Import Map Scopes Page</title></head><body></body></html>`;
const page2Html = `<!DOCTYPE html><html><head><script type="importmap">{"scopes": {"/scope2/": {"a": "./scope2-a.js"}}}</script><title>Scopes Only Page</title></head><body></body></html>`;
const page3Html = '<!DOCTYPE html><html><head><title>No Map Page</title></head><body></body></html>';
const workerJs = `
self.__bare = 'pending';
self.__rel = 'pending';
import('my-lib').then(m => { self.__bare = 'resolved:' + m.v; }).catch(e => { self.__bare = 'rejected:' + e.name + ':' + e.message; });
import('./lib2.js').then(m => { self.__rel = 'resolved:' + m.v; }).catch(e => { self.__rel = 'rejected:' + e.name + ':' + e.message; });
`;

const mod = (body) => body;
const routes = {
  '/page': ['text/html', pageHtml],
  '/page2': ['text/html', page2Html],
  '/page3': ['text/html', page3Html],
  '/w.js': ['text/javascript', workerJs],
  '/top-a.js': ['text/javascript', mod("export const v = 'top-a';\n")],
  '/top-b.js': ['text/javascript', mod("export const v = 'top-b';\n")],
  '/top-c.js': ['text/javascript', mod("export const v = 'top-c';\n")],
  '/top-x.js': ['text/javascript', mod("export const v = 'top-x';\n")],
  '/top-y.js': ['text/javascript', mod("export const v = 'top-y';\n")],
  '/top-lib/sub.js': ['text/javascript', mod("export const v = 'top-lib-sub';\n")],
  '/scope2-a.js': ['text/javascript', mod("export const v = 'scope2-a';\n")],
  '/scope3-b.js': ['text/javascript', mod("export const v = 'scope3-b';\n")],
  '/scope3-lib/sub.js': ['text/javascript', mod("export const v = 'scope3-lib-sub';\n")],
  '/scope3-deep/x.js': ['text/javascript', mod("export const v = 'scope3-deep-x';\n")],
  '/scope3-y.js': ['text/javascript', mod("export const v = 'scope3-y';\n")],
  '/exact-a.js': ['text/javascript', mod("export const v = 'exact-a';\n")],
  '/lib.js': ['text/javascript', mod("export const v = 'lib-ok';\n")],
  '/lib2.js': ['text/javascript', mod("export const v = 'lib2-ok';\n")],
  '/bad-scope.js': ['text/javascript', mod("export const v = 'bad-scope';\n")],
  '/bad-value.js': ['text/javascript', mod("export const v = 'bad-value';\n")],
  '/scope1/r.mjs': ['text/javascript', mod("import { v as a } from 'a';\nglobalThis.__r1 = { a };\n")],
  '/scope2/r.mjs': ['text/javascript', mod("import { v as a } from 'a';\nimport { v as b } from 'b';\nimport { v as c } from 'c';\nimport { v as libsub } from 'lib/sub.js';\nglobalThis.__r2 = { a, b, c, libsub };\n")],
  '/scope2/scope3/r.mjs': ['text/javascript', mod("import { v as a } from 'a';\nimport { v as b } from 'b';\nimport { v as c } from 'c';\nimport { v as libsub } from 'lib/sub.js';\nimport { v as libdeep } from 'lib/deep/x.js';\nglobalThis.__r3 = { a, b, c, libsub, libdeep };\n")],
  '/scope2/x.mjs': ['text/javascript', mod("import { v as x } from 'x';\nglobalThis.__rx = { x };\n")],
  '/scope2/exact.mjs': ['text/javascript', mod("import { v as a } from 'a';\nglobalThis.__rExact = { a };\n")],
  '/scope2/scope3/y.mjs': ['text/javascript', mod("import { v as y } from 'y';\nglobalThis.__rY = { y };\n")],
  '/scope2/resolve.mjs': ['text/javascript', mod("globalThis.__resolved = import.meta.resolve('a');\nglobalThis.__resolvedX = (() => { try { return import.meta.resolve('x'); } catch (e) { return e.name + ':' + e.message; } })();\n")],
  '/scope2/only-a.mjs': ['text/javascript', mod("import { v as a } from 'a';\nglobalThis.__rOnlyA = { a };\n")],
  '/scope2/only-b.mjs': ['text/javascript', mod("import { v as b } from 'b';\nglobalThis.__rOnlyB = { b };\n")],
};

const fixture = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  const hit = routes[url.pathname];
  if (hit) {
    res.writeHead(200, { 'content-type': hit[0], 'cache-control': 'no-store' });
    res.end(hit[1]);
  } else {
    res.writeHead(404, { 'content-type': 'text/html' });
    res.end('unknown route');
  }
});
await new Promise((resolve) => fixture.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${fixture.address().port}`;

const poll = async (fn, timeoutMs = 5000) => {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const value = await fn();
    if (value) return value;
    if (Date.now() > deadline) return value;
    await sleep(100);
  }
};

// A module check: dynamic-import the referrer module from the
// page and compare its `__r` (or capture the link rejection).
// Returns { ok, detail }, never throws (total by construction).
const importCheck = (url, expect, label, g = '__r') => `(async () => {
  try {
    const m = await import(${JSON.stringify(url)});
    const r = globalThis[${JSON.stringify(g)}];
    const bad = [];
    for (const [k, v] of Object.entries(${JSON.stringify(expect)})) {
      if (!r || r[k] !== v) bad.push(k + '=' + (r ? JSON.stringify(r[k]) : 'no __r') + ' want ' + JSON.stringify(v));
    }
    if (bad.length) return { ok: false, detail: ${JSON.stringify(label)} + ': ' + bad.join('; ') };
    return { ok: true, detail: '' };
  } catch (e) { return { ok: false, detail: ${JSON.stringify(label)} + ' threw ' + e.name + ': ' + e.message }; }
})()`;
const importRejectCheck = (url, needle, label) => `(async () => {
  try {
    await import(${JSON.stringify(url)});
    return { ok: false, detail: ${JSON.stringify(label)} + ': resolved instead of rejecting' };
  } catch (e) {
    const msg = e.name + ':' + e.message;
    const ok = e.name === 'TypeError' && msg.includes(${JSON.stringify(needle)});
    return { ok, detail: ok ? '' : ${JSON.stringify(label)} + ': ' + msg };
  }
})()`;

// CHECKS: each entry has a name, a `discriminating` flag (false
// for 17–18, which pass on the M172 binary for the same reason
// as on the new one), and a `run(page, cdpPage, origin)` that
// returns { ok, detail } per driver — here both drivers run the
// same page-side snippet and the result is combined below.
const CHECKS = [
  {
    name: '1 scope applies: /scope2/ referrer resolves a to scoped URL',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/r.mjs', { a: 'scope2-a' }, 'check 1', '__r2')),
  },
  {
    name: '2 most-specific scope wins: /scope2/scope3/ referrer resolves b to deeper scope',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/r.mjs', { b: 'scope3-b' }, 'check 2', '__r3')),
  },
  {
    name: '3 fallback to top-level: /scope2/scope3/ referrer resolves c to top-level URL',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/r.mjs', { c: 'top-c' }, 'check 3', '__r3')),
  },
  {
    name: '4 non-matching referrer: /scope1/ referrer resolves a to top-level URL (while /scope2/ resolves it scoped)',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope1/r.mjs');
        await import('/scope2/r.mjs');
        const a1 = globalThis.__r1 ? globalThis.__r1.a : undefined;
        const a2 = globalThis.__r2 ? globalThis.__r2.a : undefined;
        const ok = a1 === 'top-a' && a2 === 'scope2-a';
        return { ok, detail: ok ? '' : 'check 4: scope1 a=' + JSON.stringify(a1) + ' scope2 a=' + JSON.stringify(a2) };
      } catch (e) { return { ok: false, detail: 'check 4 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '5 exact scope prefix: referrer URL equal to a scope prefix matches the scope',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/exact.mjs', { a: 'exact-a' }, 'check 5', '__rExact')),
  },
  {
    name: '6 scope null blocks: x in /scope2/ scope throws TypeError',
    discriminating: true,
    run: (page) => page.evaluate(importRejectCheck('/scope2/x.mjs', 'blocked by import map', 'check 6')),
  },
  {
    name: '7 scope null does NOT fall back: x is not resolved from top-level imports',
    discriminating: true,
    run: (page) => page.evaluate(importRejectCheck('/scope2/x.mjs', 'blocked by import map', 'check 7')),
  },
  {
    name: '8 shorter null loses: less-specific null does not block a more-specific mapping',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/y.mjs', { y: 'scope3-y' }, 'check 8', '__rY')),
  },
  {
    name: '9 scopes-only map is valid: scoped specifier resolves, top-level lookup fails unmapped',
    discriminating: true,
    run: async (page) => page.evaluate(`(async () => {
      try {
        const m = await import('/scope2/only-a.mjs');
        if (!globalThis.__rOnlyA || globalThis.__rOnlyA.a !== 'scope2-a') {
          return { ok: false, detail: 'check 9: a=' + (globalThis.__rOnlyA ? JSON.stringify(globalThis.__rOnlyA.a) : 'no __rOnlyA') };
        }
        try {
          await import('/scope2/only-b.mjs');
          return { ok: false, detail: 'check 9: b resolved instead of rejecting' };
        } catch (e2) {
          const msg = e2.name + ':' + e2.message;
          const ok = e2.name === 'TypeError' && msg.includes('bare specifier not in import map');
          return { ok, detail: ok ? '' : 'check 9: b threw ' + msg };
        }
      } catch (e) { return { ok: false, detail: 'check 9 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '10 invalid scope key skipped: specifier only in a bad scope falls through to top-level (unmapped), and the map still works',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope2/r.mjs');
        if (!globalThis.__r2 || globalThis.__r2.a !== 'scope2-a') {
          return { ok: false, detail: 'check 10: map with bad scope key did not resolve a to scope2-a: ' + (globalThis.__r2 ? JSON.stringify(globalThis.__r2.a) : 'no __r2') };
        }
        try {
          await import('/scope2/only-bad-scope.mjs');
          return { ok: false, detail: 'check 10: bad-scope specifier resolved instead of rejecting' };
        } catch (e2) {
          const msg = e2.name + ':' + e2.message;
          const ok = e2.name === 'TypeError' && msg.includes('bare specifier not in import map');
          return { ok, detail: ok ? '' : 'check 10: ' + msg };
        }
      } catch (e) { return { ok: false, detail: 'check 10 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '11 non-object scope value skipped: specifier only in a bad-value scope falls through (unmapped), and the map still works',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope2/r.mjs');
        if (!globalThis.__r2 || globalThis.__r2.a !== 'scope2-a') {
          return { ok: false, detail: 'check 11: map with bad scope value did not resolve a to scope2-a: ' + (globalThis.__r2 ? JSON.stringify(globalThis.__r2.a) : 'no __r2') };
        }
        try {
          await import('/scope2/only-bad-value.mjs');
          return { ok: false, detail: 'check 11: bad-value specifier resolved instead of rejecting' };
        } catch (e2) {
          const msg = e2.name + ':' + e2.message;
          const ok = e2.name === 'TypeError' && msg.includes('bare specifier not in import map');
          return { ok, detail: ok ? '' : 'check 11: ' + msg };
        }
      } catch (e) { return { ok: false, detail: 'check 11 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '12 prefix keys inside a scope: lib/ and lib/deep/ (longest prefix) map inside the scope',
    discriminating: true,
    run: (page) => page.evaluate(importCheck('/scope2/scope3/r.mjs', { libsub: 'scope3-lib-sub', libdeep: 'scope3-deep-x' }, 'check 12', '__r3')),
  },
  {
    name: '13 import.meta.resolve respects scopes: resolves a from /scope2/ to scoped URL',
    discriminating: true,
    run: (page, origin) => page.evaluate(`(async () => {
      try {
        await import('/scope2/resolve.mjs');
        const want = ${JSON.stringify(origin)} + '/scope2-a.js';
        const ok = globalThis.__resolved === want;
        return { ok, detail: ok ? '' : 'check 13: resolved=' + JSON.stringify(globalThis.__resolved) + ' want ' + want };
      } catch (e) { return { ok: false, detail: 'check 13 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '14 import.meta.resolve null-in-scope throws TypeError',
    discriminating: true,
    run: (page) => page.evaluate(`(async () => {
      try {
        await import('/scope2/resolve.mjs');
        const msg = String(globalThis.__resolvedX);
        const ok = msg.startsWith('TypeError:') && msg.includes('blocked by import map');
        return { ok, detail: ok ? '' : 'check 14: resolvedX=' + JSON.stringify(msg) };
      } catch (e) { return { ok: false, detail: 'check 14 threw ' + e.name + ': ' + e.message }; }
    })()`),
  },
  {
    name: '15 scope does not leak across documents: document with no import map fails the bare specifier',
    discriminating: false,
    run: (page) => page.evaluate(importRejectCheck('/scope2/r.mjs', 'bare specifier not supported (no import maps)', 'check 15')),
  },
  {
    name: '16 worker bare specifier throws: import(my-lib) rejects with TypeError even though the document maps it',
    discriminating: true,
    run: null, // worker check, handled specially below
  },
  {
    name: '17 worker URL-like import still resolves: import(./lib2.js) loads normally',
    discriminating: false,
    run: null, // worker check, handled specially below
  },
  {
    name: '18 M120 boundary intact: window document fetch undefined, navigator present',
    discriminating: false,
    run: null, // worker check, handled specially below
  },
];

// Referrer modules for checks 10–11 (import a specifier that
// exists ONLY in the skipped scope).
routes['/scope2/only-bad-scope.mjs'] = ['text/javascript', mod("import { v } from 'only-in-bad-scope';\nglobalThis.__rBadScope = { v };\n")];
routes['/scope2/only-bad-value.mjs'] = ['text/javascript', mod("import { v } from 'only-in-bad-value';\nglobalThis.__rBadValue = { v };\n")];

const results = [];
const nondiscriminating = [];
const check = (name, r, discriminating) => {
  const ok = r?.ok === true;
  const detail = ok ? '' : JSON.stringify(r);
  results.push({ name, ok, detail, discriminating });
  console.error(`[import-map-scopes] ${ok ? 'PASS' : 'FAIL'} ${name}${ok ? '' : ': ' + detail}`);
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
  const runOne = async (c) => {
    let r;
    try {
      r = await c.run(page, origin);
      if (!r || typeof r !== 'object' || !('ok' in r)) r = { ok: false, detail: `bad shape: ${JSON.stringify(r)}` };
    } catch (e) {
      r = { ok: false, detail: `driver threw: ${e.message}` };
    }
    check(c.name, r, c.discriminating);
  };
  await page.goto(`${origin}/page`, { timeout: 30_000 });
  for (const c of CHECKS.slice(0, 8)) await runOne(c);
  for (const c of CHECKS.slice(9, 14)) await runOne(c);
  await page.goto(`${origin}/page2`, { timeout: 30_000 });
  await runOne(CHECKS[8]);
  await page.goto(`${origin}/page3`, { timeout: 30_000 });
  await runOne(CHECKS[14]);
  await page.goto(`${origin}/page`, { timeout: 30_000 });
  await page.evaluate((url) => { window.__w = new Worker(url); }, `${origin}/w.js`);
  let worker = null;
  for (let i = 0; i < 50 && !worker; i++) {
    const list = page.workers();
    if (list.length === 1) worker = list[0];
    else await sleep(200);
  }
  if (!worker) throw new Error(`worker did not appear: ${page.workers().length}`);
  const pollWorker = async (expr) => {
    for (let i = 0; i < 25; i++) {
      try {
        const v = await worker.evaluate(expr);
        if (v !== 'pending') return v;
      } catch (e) { return `driver threw: ${e.message}`; }
      await sleep(200);
    }
    return 'pending';
  };
  const runWorkerCheck = async (c, expr, want) => {
    const v = await pollWorker(expr);
    const ok = typeof v === 'string' && want(v);
    check(c.name, { ok, detail: ok ? '' : `got ${JSON.stringify(v)}` }, c.discriminating);
  };
  await runWorkerCheck(CHECKS[15], 'self.__bare',
    (v) => v.startsWith('rejected:TypeError:') && v.includes('bare specifier not supported (no import maps)'));
  await runWorkerCheck(CHECKS[16], 'self.__rel', (v) => v === 'resolved:lib2-ok');
  let boundary;
  try {
    boundary = await worker.evaluate(`(async () => {
      try {
        const ok = typeof window === 'undefined' && typeof document === 'undefined'
          && typeof fetch === 'undefined' && typeof navigator === 'object';
        return { ok, detail: ok ? '' : 'window=' + typeof window + ' document=' + typeof document + ' fetch=' + typeof fetch + ' navigator=' + typeof navigator };
      } catch (e) { return { ok: false, detail: 'threw ' + e.name + ': ' + e.message }; }
    })()`);
  } catch (e) { boundary = { ok: false, detail: `driver threw: ${e.message}` }; }
  check(CHECKS[17].name, boundary, CHECKS[17].discriminating);
} catch (error) {
  console.error(`[import-map-scopes] ERROR ${error?.message ?? error}`);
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
